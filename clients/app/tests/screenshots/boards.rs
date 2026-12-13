//! The Working and Done boards (`docs/design/app.md` §11), rendered
//! headlessly from scripted sessions with the clock held still (a step takes
//! the time the script lets pass), written to `target/screenshots/`, compared
//! with their references (`golden`) and asserted on their key elements; and the 2,000-step session the list has
//! to scroll at the frame rate.

use crate::Settle as _;
use std::path::{Path, PathBuf};

use super::theme::Part;
use super::trace::label_of;
use lulu_app::theme::Role;
use std::time::{Duration, Instant};

use agent::{AgentEvent, ToolLabel};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, size, AppContext as _, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::facts::Facts;
use lulu_app::sessions::SessionRow;
use lulu_app::views::SessionView;
use serde_json::json;

/// A step of a script: what the agent sends, or time passing.
pub(crate) enum Beat {
    Events(Vec<AgentEvent>),
    Wait(Duration),
}

pub(crate) fn wait(ms: u64) -> Beat {
    Beat::Wait(Duration::from_millis(ms))
}

pub(crate) fn text(data: &str) -> AgentEvent {
    AgentEvent::TextDelta {
        data: data.to_string(),
    }
}

pub(crate) fn thought(data: &str) -> AgentEvent {
    AgentEvent::ThinkingDelta {
        data: data.to_string(),
    }
}

fn start(id: &str, name: &str, verb: &str, target: agent::model::LabelTarget) -> AgentEvent {
    AgentEvent::ToolStart {
        name: name.to_string(),
        label: ToolLabel {
            verb: verb.to_string(),
            target,
        },
        args: json!({}),
        call_id: id.to_string(),
    }
}

pub(crate) fn read(id: &str, path: &str) -> AgentEvent {
    start(
        id,
        "read",
        "Read",
        agent::model::LabelTarget::Path(path.to_string()),
    )
}

pub(crate) fn edit(id: &str, path: &str) -> AgentEvent {
    start(
        id,
        "edit",
        "Edit",
        agent::model::LabelTarget::Path(path.to_string()),
    )
}

pub(crate) fn run(id: &str, command: &str) -> AgentEvent {
    let mut event = start(
        id,
        "bash",
        "Run",
        agent::model::LabelTarget::Text(command.to_string()),
    );
    // The pane opens a command on its line, in full.
    if let AgentEvent::ToolStart { args, .. } = &mut event {
        *args = json!({ "command": command });
    }
    event
}

pub(crate) fn read_end(id: &str, lines: u64) -> AgentEvent {
    AgentEvent::ToolEnd {
        call_id: id.to_string(),
        result: json!({"code": "ok", "data": {"lines": lines}}).to_string(),
        held: None,
    }
}

pub(crate) fn edit_end(id: &str, path: &str, before: &str, after: &str) -> AgentEvent {
    AgentEvent::ToolEnd {
        call_id: id.to_string(),
        result: json!({"code": "ok", "data": {"path": path, "before": before, "after": after}})
            .to_string(),
        held: None,
    }
}

/// A running command printed `chunk`.
pub(crate) fn printed(id: &str, chunk: &str) -> AgentEvent {
    AgentEvent::ToolProgress {
        call_id: id.to_string(),
        chunk: chunk.to_string(),
        spent: false,
    }
}

pub(crate) fn run_end(id: &str) -> AgentEvent {
    AgentEvent::ToolEnd {
        call_id: id.to_string(),
        result: json!({"code": "ok", "data": {"exit": 0, "output": "test result: ok"}}).to_string(),
        held: None,
    }
}

pub(crate) fn done(input: u32, output: u32) -> Vec<AgentEvent> {
    vec![
        AgentEvent::Done {
            input_tokens: input,
            output_tokens: output,
        },
        AgentEvent::TurnIdle,
    ]
}

pub(crate) const KEYS_BEFORE: &str = "pub fn keys_row_for(card: &ShellCard) -> Line {\n    // One verb per key, as every hint row (§6.3).\n    let _ = card;\n    let save = hint(\"enter\", \"save\");\n    let skip = hint(\"esc\", \"leave out\");\n    keys_row(&[save, skip])\n}\n";
pub(crate) const KEYS_AFTER: &str = "pub fn keys_row_for(card: &ShellCard) -> Line {\n    // One verb per key, as every hint row (§6.3).\n    let _ = card;\n    let save = hint(\"enter\", \"save\");\n    let skip = hint(\"esc\", \"skip\");\n    keys_row(&[save, skip])\n}\n";

/// A whole turn that is already over, as the first two of the boards.
pub(crate) fn earlier_turns() -> Vec<(&'static str, Vec<Beat>)> {
    vec![
        (
            "map the TUI's shell card code",
            vec![
                Beat::Events(vec![read("a1", "clients/cli/src/tui/shell.rs")]),
                wait(30),
                Beat::Events(vec![read_end("a1", 212)]),
                // A line of narration between reads: the work is more than
                // two rows, so it folds once the turn is not the last (§15).
                Beat::Events(vec![text("Now the state it keeps.\n\n")]),
                Beat::Events(vec![read("a2", "clients/cli/src/app/shell.rs")]),
                wait(40),
                Beat::Events(vec![read_end("a2", 96)]),
                Beat::Events(vec![read("a3", "clients/cli/src/tui/keys_row.rs")]),
                wait(30),
                Beat::Events(vec![read_end("a3", 41)]),
                wait(8_000),
                Beat::Events(vec![text(
                    "The card lives in tui/shell.rs with its state in app/shell.rs; the keys row is built in keys_row.",
                )]),
                Beat::Events(done(2_100, 180)),
            ],
        ),
        (
            "why does esc say leave out?",
            vec![
                Beat::Events(vec![read("b1", "clients/cli/src/tui/keys_row.rs")]),
                wait(25),
                Beat::Events(vec![read_end("b1", 41)]),
                Beat::Events(vec![text("Then the rule it follows.\n\n")]),
                Beat::Events(vec![read("b2", "docs/design/tui.md")]),
                wait(25),
                Beat::Events(vec![read_end("b2", 900)]),
                wait(5_350),
                Beat::Events(vec![text(
                    "The verb was chosen before the one-verb rule; the hint row, the keys sheet and the golden all read it from one place.",
                )]),
                Beat::Events(done(3_000, 210)),
            ],
        ),
    ]
}

pub(crate) const PROMPT: &str = "the shell card should say @clients/cli/src/tui/shell.rs esc skip, not esc leave out. one verb per key, like every hint row";

/// The third turn up to and including its two edits.
pub(crate) fn third_turn_to_the_run() -> Vec<Beat> {
    vec![
        Beat::Events(vec![thought("The card says leave out where the rule says skip. ")]),
        wait(3_000),
        Beat::Events(vec![read("c1", "clients/cli/src/tui/shell.rs")]),
        wait(10),
        Beat::Events(vec![read_end("c1", 212)]),
        Beat::Events(vec![read("c2", "clients/cli/src/tui/keys_row.rs")]),
        wait(10),
        Beat::Events(vec![read_end("c2", 41)]),
        Beat::Events(vec![read("c3", "docs/design/tui.md")]),
        wait(11),
        Beat::Events(vec![read_end("c3", 900)]),
        Beat::Events(vec![edit("c4", "clients/cli/src/tui/shell.rs")]),
        wait(12),
        Beat::Events(vec![edit_end(
            "c4",
            "clients/cli/src/tui/shell.rs",
            KEYS_BEFORE,
            KEYS_AFTER,
        )]),
        Beat::Events(vec![edit("c5", "clients/cli/src/tui/tests.rs")]),
        wait(9),
        Beat::Events(vec![edit_end(
            "c5",
            "clients/cli/src/tui/tests.rs",
            "assert_eq!(row, \"enter save · esc leave out\");\nassert_eq!(again, \"enter save · esc leave out\");\n",
            "assert_eq!(row, \"enter save · esc skip\");\nassert_eq!(again, \"enter save · esc skip\");\n",
        )]),
    ]
}

pub(crate) fn sessions() -> Vec<SessionRow> {
    super::sessions::saved(&[
        ("s-0", "Shell card says esc skip", "now"),
        ("s-1", "Chips take syn_* colours", "yesterday"),
        ("s-2", "Long paste as a chip", "2d ago"),
    ])
}

/// A folder named as the board's workspace, holding the file the answer
/// names so that it becomes a link, and nothing else: whatever was in the
/// folder is gone. A board asks for it once, before it writes into it; what
/// builds a window over it takes the path on (see [`repo_dir`]).
pub(crate) fn repo() -> PathBuf {
    let dir = super::golden::emptied(&repo_dir());
    let file = dir.join("clients/cli/src/tui/mod.rs");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, "").unwrap();
    dir
}

/// Where [`repo`] builds the board's workspace, for what is handed a board's
/// folder after the board made it and must not empty it again.
pub(crate) fn repo_dir() -> PathBuf {
    super::golden::scratch().join("lulu-coding-agent")
}

/// Play `beats` into the session's view, one render between each so the
/// list has laid out what is there.
pub(crate) fn play(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    ws: &Entity<SessionView>,
    beats: Vec<Beat>,
) {
    for beat in beats {
        cx.update(|cx| {
            ws.update(cx, |ws, cx| match beat {
                Beat::Events(events) => ws.apply_events(events, cx),
                Beat::Wait(by) => ws.advance_clock(by),
            });
        });
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
}

/// Open the window on a still clock with the board's sidebar.
pub(crate) fn open(
    cx: &mut HeadlessAppContext,
    width: f32,
    folder: PathBuf,
    ws_out: &mut Option<Entity<SessionView>>,
) -> WindowHandle<Root> {
    open_sized(cx, width, 900., folder, ws_out)
}

/// [`open`], `height` tall.
pub(crate) fn open_sized(
    cx: &mut HeadlessAppContext,
    width: f32,
    height: f32,
    folder: PathBuf,
    ws_out: &mut Option<Entity<SessionView>>,
) -> WindowHandle<Root> {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    let facts = Facts::new(agent::Config::default(), Some(model));
    cx.open_window(size(px(width), px(height)), |window, cx| {
        let workspace = cx.new(|cx| {
            let mut ws = SessionView::new(None, None, facts, folder, window, cx);
            ws.hold_clock_still();
            ws.set_sessions(sessions(), Some("s-0".to_string()));
            ws
        });
        *ws_out = Some(workspace.clone());
        let shell = lulu_app::views::Shell::over(workspace, window, cx);
        cx.new(|cx| Root::new(shell, window, cx))
    })
    .unwrap()
}

pub(crate) fn capture(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    out: &Path,
    name: &str,
) {
    let image = cx
        .capture_screenshot(handle.into())
        .expect("Metal rendering");
    super::golden::record(&image, out, name);
}

/// The session boards' window: the sidebar docked at its 260 px and the
/// transcript 1028 px beside it.
pub(crate) const BOARD_WIDTH: f32 = 1288.;

/// Play the first two turns and the third's `rest`, in front of the board's
/// sidebar.
pub(crate) fn session(
    cx: &mut HeadlessAppContext,
    rest: Vec<Beat>,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    session_at(cx, BOARD_WIDTH, repo(), rest, &[])
}

/// [`session`] over a workspace folder the board made itself with [`repo`].
pub(crate) fn session_in(
    cx: &mut HeadlessAppContext,
    folder: PathBuf,
    rest: Vec<Beat>,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    session_at(cx, BOARD_WIDTH, folder, rest, &[])
}

/// The words of the third turn when a PNG was dropped on it.
const PROMPT_WITH_IMAGE: &str = "the shell card should say @clients/cli/src/tui/shell.rs esc skip, not esc leave out. one verb per key, like every hint row [Image #1]";

/// A screenshot of the card, as a dropped PNG: a dark panel of text rows,
/// 360 × 224 px, so the thumbnail is cut down to fit its box.
pub(crate) fn card_png() -> agent::model::Part {
    let bytes = super::composer::png(360, 224, |x, y| {
        let row = y / 16;
        let bar = 12 + (row * 37) % 150;
        if y % 16 >= 5 && y % 16 < 9 && x >= 12 && x < 12 + bar + 40 {
            [218, 220, 230]
        } else if !(3..221).contains(&y) || !(3..357).contains(&x) {
            [236, 142, 76]
        } else {
            [31, 35, 46]
        }
    });
    agent::model::Part::Image {
        media_type: "image/png".to_string(),
        data: base64::Engine::encode(&base64::engine::general_purpose::STANDARD, bytes).into(),
    }
}

/// [`session`] where the third message carries the dropped PNG of
/// [`card_png`].
pub(crate) fn session_with_image(
    cx: &mut HeadlessAppContext,
    rest: Vec<Beat>,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    session_at(cx, BOARD_WIDTH, repo(), rest, &[card_png()])
}

/// [`session`] in a window `width` px wide (the pane sits beside the
/// transcript from 1280 px).
pub(crate) fn session_at(
    cx: &mut HeadlessAppContext,
    width: f32,
    folder: PathBuf,
    rest: Vec<Beat>,
    images: &[agent::model::Part],
) -> (WindowHandle<Root>, Entity<SessionView>) {
    let mut ws = None;
    let handle = open(cx, width, folder, &mut ws);
    let ws = ws.unwrap();
    for (prompt, beats) in earlier_turns() {
        cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn(prompt, cx)));
        play(cx, handle, &ws, beats);
    }
    if images.is_empty() {
        cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn(PROMPT, cx)));
    } else {
        cx.update(|cx| {
            ws.update(cx, |ws, cx| {
                ws.begin_turn_with_images(PROMPT_WITH_IMAGE, images, cx);
            });
        });
    }
    play(cx, handle, &ws, rest);
    (handle, ws)
}

pub(crate) fn has(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> bool {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| window.try_find(id).is_some())
        .unwrap()
}

/// The `value` (meta words) of the element `id`.
pub(crate) fn value_of(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> String {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| {
        window
            .try_find(id)
            .and_then(|found| found.value().map(ToString::to_string))
            .unwrap_or_default()
    })
    .unwrap()
}

/// Which row index (the second part of the `(name, ix)` id) a row of kind
/// `name` has: the n-th one found.
pub(crate) fn rows_of(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    name: &'static str,
    count: usize,
) -> Vec<usize> {
    cx.update_window(handle.into(), |_, window, _| {
        (0..count)
            .filter(|ix| window.try_find((name, *ix)).is_some())
            .collect()
    })
    .unwrap()
}

/// Like [`rows_of`], but over the whole transcript, not only the rows in
/// view: see [`found_anywhere`].
/// Turns that keep their message and answer are tall, so an earlier turn's
/// rows can sit above the window.
pub(crate) fn rows_anywhere(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    ws: &Entity<SessionView>,
    name: &'static str,
    count: usize,
) -> Vec<usize> {
    found_anywhere(cx, handle, ws, count, |cx| rows_of(cx, handle, name, count))
}

/// What `find` finds in the window with the list scrolled to each of its
/// `count` rows in turn: the union of those, in order. The list is put back
/// afterwards, to follow its end if it did, else to the row it showed at its
/// top.
pub(crate) fn found_anywhere(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    ws: &Entity<SessionView>,
    count: usize,
    mut find: impl FnMut(&mut HeadlessAppContext) -> Vec<usize>,
) -> Vec<usize> {
    let list = cx.update(|cx| ws.read(cx).transcript.list().clone());
    let (following, (top, _)) = cx.update(|cx| {
        let list = list.read(cx);
        (list.is_following_tail(), list.spot())
    });
    let mut found = std::collections::BTreeSet::new();
    for at in 0..count {
        cx.update(|cx| list.update(cx, |list, cx| list.scroll_to_item(at, cx)));
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        found.extend(find(cx));
    }
    cx.update(|cx| {
        list.update(cx, |list, cx| {
            if following {
                list.scroll_to_end(cx);
            } else {
                list.scroll_to_item(top, cx);
            }
        });
    });
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    found.into_iter().collect()
}

/// The Working board: two turns with their work folded, the third open with its thought, its
/// three reads folded, two edits and a `Run` still going, the live line
/// and a queued message.
pub(crate) fn working(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut beats = third_turn_to_the_run();
    beats.push(Beat::Events(vec![
        run("c6", "cargo test -p lulu shell_card"),
        AgentEvent::UsageUpdate {
            input_tokens: 6_100,
            output_tokens: 3_100,
        },
    ]));
    beats.push(wait(14_000));
    // A draw after the wait, which no event came with.
    let (handle, ws) = session(&mut cx, beats);
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.queue_message("then update @docs/design/tui.md §9.18".to_string(), cx);
        });
    });
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();

    let count = cx.update(|cx| ws.read(cx).transcript.row_count());
    let works = rows_of(&mut cx, handle, "work", count);
    assert_eq!(works.len(), 2, "two turns with folded work: {works:?}");
    assert_eq!(
        value_of(&mut cx, handle, ("work", works[0])),
        "3 steps · 8.1s",
        "a folded work says its steps and its time"
    );
    assert_eq!(
        value_of(&mut cx, handle, ("work", works[1])),
        "2 steps · 5.4s"
    );
    assert_eq!(
        rows_of(&mut cx, handle, "answer", count).len(),
        2,
        "the earlier turns keep their answers in full"
    );
    let steps = rows_of(&mut cx, handle, "step", count);
    assert_eq!(steps.len(), 3, "two edits and the run: {steps:?}");
    assert_eq!(
        value_of(&mut cx, handle, ("step", steps[2])),
        "running 14s · output in the pane"
    );
    assert_eq!(
        value_of(&mut cx, handle, ("step", steps[0])),
        "+1 −1 · 12ms"
    );
    assert_eq!(
        rows_of(&mut cx, handle, "fold", count).len(),
        1,
        "three reads fold"
    );
    assert_eq!(rows_of(&mut cx, handle, "thought", count).len(), 1);
    assert!(has(&mut cx, handle, "liveline"), "the live line");
    // The line's critter, in the place of the ring: a scene's box 53.4 by
    // 40.9 px round a mark 44 px wide, whose middle is the middle of the
    // line's height; the steps keep their ring.
    let (line, mark) = cx
        .update_window(handle.into(), |_, window, _| {
            (
                window.find("liveline").bounds(),
                window.find("live-mark").bounds(),
            )
        })
        .unwrap();
    let (width, height) = lulu_app::scene::stage_px();
    assert!((mark.size.width.as_f32() - width).abs() < 0.5, "{mark:?}");
    assert!((mark.size.height.as_f32() - height).abs() < 0.5, "{mark:?}");
    assert!(
        (mark.size.width.as_f32() * 560. / lulu_app::scene::STAGE[2] - 44.).abs() < 0.5,
        "the critter is 44 px wide: {mark:?}"
    );
    assert!(
        (mark.origin.y.as_f32() + lulu_app::scene::middle() - line.center().y.as_f32()).abs() < 0.5,
        "centred on the line: {mark:?} in {line:?}"
    );
    assert!(
        !has(&mut cx, handle, "stop"),
        "no Stop on the line: the composer's send button is the one"
    );
    assert!(has(&mut cx, handle, "send"), "the composer's Stop");
    assert!(
        has(&mut cx, handle, ("queued", 0usize)),
        "the queued message"
    );
    assert!(has(&mut cx, handle, ("edit-queued", 0usize)));
    assert!(has(&mut cx, handle, ("remove-queued", 0usize)));
    assert_eq!(
        rows_of(&mut cx, handle, "footer", count).len(),
        2,
        "the earlier turns' footers, none for the one that runs"
    );
    // Each icon is painted in its role: done `ok`, the running ring `accent`,
    // the thought's sparkles and the queued row's arrow `hint` (§5), in either
    // theme.
    let thoughts = rows_of(&mut cx, handle, "thought", count);
    super::theme::drawn_in_roles(
        &mut cx,
        handle,
        &[
            (("step", steps[0]).into(), Part::Left(22.), Role::Ok),
            (("step", steps[2]).into(), Part::Left(22.), Role::Accent),
            (("thought", thoughts[0]).into(), Part::Left(22.), Role::Hint),
            (("queued", 0usize).into(), Part::Left(22.), Role::Hint),
        ],
    );
    let began = Instant::now();
    for _ in 0..5 {
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
    eprintln!("a frame of the Working board: {:?}", began.elapsed() / 5);
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-working", dark),
    );
    clicks(&mut cx, handle, &ws, count, &works, out, dark);
}

/// What a click does on the Working board: a folded work opens into its rows
/// and shuts again from its own row, the three reads open into three,
/// an edit shows its diff, a queued message edits or goes.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
fn clicks(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    ws: &Entity<SessionView>,
    count: usize,
    works: &[usize],
    out: &Path,
    dark: bool,
) {
    let click = |cx: &mut HeadlessAppContext, id: gpui_kit::ElementId| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.click(id, cx);
            window.render_frame(cx);
            window.render_frame(cx);
        })
        .unwrap();
    };
    let rows = |cx: &mut HeadlessAppContext| cx.update(|cx| ws.read(cx).transcript.row_count());
    let before = rows(cx);
    click(cx, ("work", works[0]).into());
    assert_eq!(
        rows(cx),
        before + 4,
        "its four rows came in, in place: a read, a line, two reads"
    );
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find(("work", works[0]))
            .and_then(|found| found.expanded()))
            .unwrap(),
        Some(true),
        "the work row says it is open"
    );
    assert!(
        has(cx, handle, ("user", 0usize)),
        "its message stays where it was"
    );
    // The reader was at the end and is held there: the rows the work opened
    // pushed the running step below the window, so the way back is offered
    // (§9.4). Its button fades in over 200 ms of the window's clock, which a
    // board holds still, so the picture does not show it.
    assert!(
        cx.update(|cx| ws.read(cx).transcript.list().read(cx).is_scrolled_up()),
        "the reader is held above the end, and the way back is offered"
    );
    // The rows of the work stand behind a 1 px rule, between the message and
    // the answer, in place of a band.
    capture(
        cx,
        handle,
        out,
        &super::golden::named("app-working-unfolded", dark),
    );
    click(cx, ("work", works[0]).into());
    assert_eq!(rows(cx), before, "a click on its row shuts it again");

    let fold = rows_of(cx, handle, "fold", count)[0];
    click(cx, ("fold", fold).into());
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find(("fold", fold))
            .and_then(|found| found.expanded()))
            .unwrap(),
        Some(true),
        "the reads are open"
    );
    assert_eq!(rows(cx), before + 3, "three reads, each a row");
    click(cx, ("fold", fold).into());
    assert_eq!(rows(cx), before);

    let edit = rows_of(cx, handle, "step", count + 3)[0];
    assert!(!has(cx, handle, ("diff", edit)));
    click(cx, ("diff-toggle", edit).into());
    assert!(
        has(cx, handle, ("diff", edit)),
        "the chevron shows the diff"
    );
    click(cx, ("diff-toggle", edit).into());
    assert!(!has(cx, handle, ("diff", edit)));
    assert!(
        !cx.update(|cx| ws.read(cx).pane_open()),
        "the chevron does not open the pane"
    );

    click(cx, ("remove-queued", 0usize).into());
    assert!(
        !has(cx, handle, ("queued", 0usize)),
        "the queued message is gone"
    );
    assert_eq!(cx.update(|cx| ws.read(cx).queued_messages().len()), 0);
}

/// The answer, the Done board's.
pub(crate) fn answer_beats() -> Vec<Beat> {
    vec![
        wait(300),
        Beat::Events(vec![run("c6", "cargo test -p lulu shell_card")]),
        wait(18_200),
        Beat::Events(vec![run_end("c6")]),
        Beat::Events(vec![
            text("The card's keys row now reads `enter save · esc skip`. The change is in one place, the keys row builder in `clients/cli/src/tui/mod.rs`, so the hint row, the keys sheet and the golden all follow it.\n\n"),
            // Inline code in a wrapped paragraph, the shape in which #451 saw
            // gpui-base 0.6.1 draw the word before a span on a line of its own
            // (fixed by longbridge/gpui-kit#3046). The headless boards drew this
            // paragraph correctly on 0.6.1 too (#495), so this is a reference
            // for how it looks, not a proof of the fix.
            text("Events come back over a `futures` channel and nothing touches an `Entity` here, which keeps the window free of the runtime and the runtime free of the window, so a long line wraps.\n\n"),
            text("- The wording test in `tui/tests.rs` pins the new verb and would fail on a hand-written row.\n"),
            text("- The esc ladder is untouched: rung 4 still leaves the runs out before the aside card closes.\n\n"),
            text("Both tests pass. The golden `states.txt` changed by two cells, which is the card's keys row and nothing else."),
        ]),
        wait(3_250),
        Beat::Events(done(6_100, 412)),
    ]
}

/// The Done board: the finished turn, its footer saying `2 files changed`.
pub(crate) fn done_board(mut cx: HeadlessAppContext, out: &Path, dark: bool, diff_inline: bool) {
    let board = if diff_inline {
        "app-done-diff"
    } else {
        "app-done"
    };
    let (handle, ws) = done_scene(&mut cx, out, dark, diff_inline, board);
    if !diff_inline {
        the_last_turns_work_opens_and_shuts(&mut cx, handle, &ws);
        the_image_opens_in_the_pane(&mut cx, handle, &ws, out, dark);
    }
}

/// The finished turn is the last, and its work is folded to its one row like
/// an earlier turn's (§9.4, §15): a click opens its steps in place, a second
/// shuts them, and the reader is back at the end afterwards.
fn the_last_turns_work_opens_and_shuts(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    ws: &Entity<SessionView>,
) {
    let rows = |cx: &mut HeadlessAppContext| cx.update(|cx| ws.read(cx).transcript.row_count());
    let count = rows(cx);
    let works = rows_of(cx, handle, "work", count);
    let work = *works
        .last()
        .expect("the finished turn's work row is in view");
    let before = rows(cx);
    click_on(cx, handle, ("work", work));
    assert_eq!(
        rows(cx),
        before + 5,
        "its five rows came in, in place: the thought, the three reads folded, two edits and the run"
    );
    let open = rows(cx);
    assert_eq!(
        rows_of(cx, handle, "step", open).len(),
        3,
        "two edits and the run, the steps the turn ran"
    );
    click_on(cx, handle, ("work", work));
    assert_eq!(rows(cx), before, "a second click shuts them");
    let list = cx.update(|cx| ws.read(cx).transcript.list().clone());
    cx.update(|cx| list.update(cx, lulu_app::views::ScrollerState::scroll_to_end));
    render_twice(cx, handle);
}

/// The Done board at the largest text size (`app-done-large`): the same scene,
/// with the size in force before the window opens. It checks no pane; the
/// default board does.
pub(crate) fn done_board_large(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    cx.update(|cx| {
        let look = lulu_app::theme::look(cx)
            .clone()
            .with_size(lulu_app::theme::TextSize::MAX);
        lulu_app::theme::apply(look, None, cx);
    });
    done_scene(&mut cx, out, dark, false, "app-done-large");
}

/// The finished turn in its window, drawn and checked, and captured as `board`.
fn done_scene(
    cx: &mut HeadlessAppContext,
    out: &Path,
    dark: bool,
    diff_inline: bool,
    board: &str,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut beats = third_turn_to_the_run();
    beats.extend(answer_beats());
    // The board with no diff open is the one whose last message carries a
    // dropped PNG (§9.4).
    let (handle, ws) = if diff_inline {
        session(cx, beats)
    } else {
        session_with_image(cx, beats)
    };
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.set_files_changed(2);
            if diff_inline {
                // The last turn's work is folded once it is done: open it to
                // show its first edit's diff.
                ws.transcript.unfold_turn(2);
                ws.transcript.show_diff(2, "c4");
            }
            cx.notify();
        });
    });
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    // The thumbnail is decoded off the window's thread: let it finish, then
    // draw what it made.
    cx.settle();
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    let count = cx.update(|cx| ws.read(cx).transcript.row_count());
    // The turn is the last and it is done: its work is folded to one row, as
    // an earlier turn's is, unless the board opened it for its diff.
    assert_eq!(
        rows_of(cx, handle, "step", count).len(),
        if diff_inline { 3 } else { 0 },
        "folded: no step in view; opened: two edits and the run"
    );
    assert_eq!(
        rows_of(cx, handle, "pictures", count).len(),
        usize::from(!diff_inline),
        "the dropped PNG is a row of thumbnails under the message"
    );
    assert!(!has(cx, handle, "liveline"), "the turn is over");
    assert!(has(cx, handle, "files-changed"), "2 files changed");
    assert_eq!(
        rows_of(cx, handle, "diff", count).len(),
        usize::from(diff_inline)
    );
    settle_scrollbars(cx, handle);
    capture(cx, handle, out, &super::golden::named(board, dark));
    // The earlier turns keep their message and answer, so they reach above
    // the window: read their rows over the whole list. The work row of every
    // turn, with what it says and whether it is open.
    let mut works = Vec::new();
    let found = found_anywhere(cx, handle, &ws, count, |cx| {
        let rows = rows_of(cx, handle, "work", count);
        for at in &rows {
            let open = cx
                .update_window(handle.into(), |_, window, _| {
                    window
                        .try_find(("work", *at))
                        .and_then(|found| found.expanded())
                })
                .unwrap();
            works.push((*at, value_of(cx, handle, ("work", *at)), open));
        }
        rows
    });
    assert_eq!(
        found.len(),
        3,
        "the work row of each of the three turns: the two earlier turns' folded, and the finished last turn's"
    );
    let (_, meta, open) = works
        .iter()
        .max_by_key(|(at, _, _)| *at)
        .expect("the last turn's work row");
    assert!(
        meta.starts_with("6 steps") && meta.ends_with("24.8s"),
        "the last turn's work row says its steps and its time: {meta}"
    );
    assert_eq!(
        *open,
        Some(diff_inline),
        "the last turn's work is shut, but on the board that opened it for its diff"
    );
    assert_eq!(
        rows_anywhere(cx, handle, &ws, "answer", count).len(),
        3,
        "the answers of the two earlier turns, and this one"
    );
    assert_eq!(
        rows_anywhere(cx, handle, &ws, "footer", count).len(),
        3,
        "a footer for every turn"
    );
    (handle, ws)
}

/// The thumbnail on the Done board shows the image decoded and cut to its
/// box, and a click opens it whole in the pane, in place of a step; `esc`
/// closes the pane, as it does on a step, and the pane reopens on the steps.
fn the_image_opens_in_the_pane(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    ws: &Entity<SessionView>,
    out: &Path,
    dark: bool,
) {
    let thumbnail = gpui_kit::SharedString::from("image-2-0");
    assert_eq!(
        value_of(cx, handle, thumbnail.clone()),
        "360×224",
        "decoded, with the image's own size"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(thumbnail.clone(), cx);
        window.render_frame(cx);
    })
    .unwrap();
    cx.settle();
    render_twice(cx, handle);
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert!(ws.pane_open());
        assert!(ws.pane_picture().is_some(), "the pane shows the image");
        assert_eq!(ws.pane_step(), None, "no step is marked open");
    });
    assert_eq!(
        value_of(cx, handle, "pane-picture"),
        "360×224",
        "the pane's copy is decoded too"
    );
    assert_eq!(
        value_of(cx, handle, "pane-head"),
        "PNG · 360×224 · 237 KB",
        "its format, size and weight"
    );
    capture(
        cx,
        handle,
        out,
        &super::golden::named("app-image-pane", dark),
    );
    press(cx, handle, "escape");
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert!(!ws.pane_open(), "esc closes the pane");
        assert!(ws.pane_picture().is_none());
    });
    // `⇧⌘O` opens it again, on the steps: the image was looked at once.
    cx.update(lulu_app::keymap::bind);
    press(cx, handle, "cmd-shift-o");
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert!(ws.pane_open(), "the pane opens again");
        assert!(ws.pane_picture().is_none(), "on the steps, not the image");
    });
}

/// A saved session whose message carried an image shows its thumbnail after
/// `/resume`, from the image part the transcript holds.
pub(crate) fn an_image_shows_after_resume(mut cx: HeadlessAppContext) {
    let mut ws = None;
    let handle = open(&mut cx, 1100., repo(), &mut ws);
    let ws = ws.unwrap();
    let saved = [
        agent::model::Message::user_with_images("what is in [Image #1]?", vec![card_png()]),
        agent::model::Message::assistant_text("A dark panel of text rows."),
    ];
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.resume_saved(
                "s-0".to_string(),
                &saved,
                &agent::turn::trace::Recorded::default(),
                cx,
            );
        });
    });
    cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
        .unwrap();
    cx.settle();
    render_twice(&mut cx, handle);
    // Row 0 is the saved-session notice; the message is row 1.
    assert!(
        has(&mut cx, handle, ("pictures", 1usize)),
        "a row of thumbnails"
    );
    assert_eq!(
        value_of(&mut cx, handle, gpui_kit::SharedString::from("image-0-0")),
        "360×224",
        "the saved image part is decoded"
    );
}

/// Two thousand steps in one turn: the list holds them as rows, draws the
/// few in view, and a frame costs about the same at the top, the middle and
/// the end. What it measures is written to stderr.
pub(crate) fn two_thousand_steps(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut ws = None;
    let handle = open(&mut cx, 1100., repo(), &mut ws);
    let ws = ws.unwrap();
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("run the whole suite", cx)));
    let build = Instant::now();
    for chunk in 0..40 {
        let mut events = Vec::new();
        for n in 0..50 {
            let id = format!("s{chunk}-{n}");
            let at = chunk * 50 + n;
            match at % 4 {
                0 => {
                    events.push(edit(&id, &format!("src/module_{}.rs", at / 4)));
                    events.push(edit_end(
                        &id,
                        &format!("src/module_{}.rs", at / 4),
                        &"let a = 1;\n".repeat(120),
                        &"let a = 2;\n".repeat(120),
                    ));
                }
                1 => {
                    events.push(run(&id, &format!("cargo test module_{at}")));
                    events.push(run_end(&id));
                }
                _ => {
                    events.push(read(&id, &format!("src/module_{}.rs", at / 4)));
                    events.push(read_end(&id, 120));
                    // A read between two others would fold; keep them apart.
                }
            }
        }
        cx.update(|cx| ws.update(cx, |ws, cx| ws.apply_events(events, cx)));
    }
    eprintln!("2000 steps applied in {:?}", build.elapsed());
    let frame = |cx: &mut HeadlessAppContext| {
        let began = Instant::now();
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        began.elapsed()
    };
    let _ = frame(&mut cx);
    // What one more streamed word of the answer costs at the end of 2000
    // steps, all of it: the event applied, the reducer's turns read, the
    // frame and the plan made (`sync`, which runs in the frame) and the list
    // drawn.
    let mut event_worst = Duration::ZERO;
    let mut event_total = Duration::ZERO;
    for word in 0..10 {
        let began = Instant::now();
        cx.update(|cx| {
            ws.update(cx, |ws, cx| {
                ws.apply_events(vec![text(&format!("word{word} "))], cx);
            });
        });
        let _ = frame(&mut cx);
        let spent = began.elapsed();
        event_worst = event_worst.max(spent);
        event_total += spent;
    }
    eprintln!(
        "one streamed event, applied and drawn: mean {:?}, worst {event_worst:?}",
        event_total / 10
    );
    let list = cx.update(|cx| ws.read(cx).transcript.list().clone());
    let rows = cx.update(|cx| ws.read(cx).transcript.row_count());
    eprintln!("{rows} rows");
    assert!(rows >= 1_500, "the steps are rows: {rows}");
    let mut worst = Duration::ZERO;
    let mut total = Duration::ZERO;
    let mut frames = 0u32;
    for position in [0usize, rows / 4, rows / 2, 3 * rows / 4, rows - 1] {
        cx.update(|cx| {
            list.update(cx, |list, cx| {
                list.scroll_to_item(position, cx);
            });
        });
        // A few frames at each place: the first measures rows that were not
        // in view.
        for _ in 0..4 {
            let spent = frame(&mut cx);
            worst = worst.max(spent);
            total += spent;
            frames += 1;
        }
    }
    eprintln!(
        "{frames} frames at five places in 2000 steps: mean {:?}, worst {worst:?}",
        total / frames
    );
    assert!(
        worst < Duration::from_millis(100),
        "a frame in a long session stays well inside a second: {worst:?}"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-2000-steps", dark),
    );
    // The same streamed word with the pane open on the last step, its
    // facts read from the running turn's trace.
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.expand(window, cx));
    })
    .unwrap();
    let _ = frame(&mut cx);
    let mut pane_worst = Duration::ZERO;
    let mut pane_total = Duration::ZERO;
    for word in 0..10 {
        let began = Instant::now();
        cx.update(|cx| {
            ws.update(cx, |ws, cx| {
                ws.apply_events(vec![text(&format!("more{word} "))], cx);
            });
        });
        let _ = frame(&mut cx);
        let spent = began.elapsed();
        pane_worst = pane_worst.max(spent);
        pane_total += spent;
    }
    eprintln!(
        "one streamed event with the pane on the last step: mean {:?}, worst {pane_worst:?}",
        pane_total / 10
    );
}

/// Click the element `id` and draw twice.
fn click_on(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(id, cx);
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// Press `key` and draw twice.
fn press(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, key: &str) {
    cx.update_window(handle.into(), |_, window, cx| {
        window.press(key, cx);
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
}

/// A list that scrolled to its end as the session played shows its scrollbar,
/// fading in on the wall clock (gpui-component's `SCROLLBAR_ENTER`, 300 ms),
/// not the board's held one, which also holds it from fading out: a board
/// captured soon after caught it part of the way in, further on a slower
/// machine. Wait the fade-in out and draw again, so the board always shows
/// it whole.
pub(crate) fn settle_scrollbars(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    std::thread::sleep(Duration::from_millis(2_600));
    render_twice(cx, handle);
}

fn render_twice(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    for _ in 0..2 {
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
}

/// The text of the pane's lines, in order.
fn pane_lines(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) -> Vec<String> {
    cx.update_window(handle.into(), |_, window, _| {
        (0..200usize)
            .map_while(|ix| window.try_find(("pane-row", ix)))
            .map(|row| row.label().unwrap_or_default().to_string())
            .collect()
    })
    .unwrap()
}

/// The third turn, up to a `wait` on a background job: the thought, a `Run`
/// that sent `just verify` to the background and came back with its job, and
/// a `Wait` that has blocked for 14 s and has heard two stretches of the job's
/// output. The run gives the `Wait` its label as the call starts: it names
/// the job's command.
fn job_wait_turn() -> Vec<Beat> {
    let mut start = run("c1", "just verify");
    if let AgentEvent::ToolStart { args, .. } = &mut start {
        *args = json!({ "command": "just verify", "background": true });
    }
    vec![
        Beat::Events(vec![thought("The edits are in; the gate decides. ")]),
        wait(2_000),
        Beat::Events(vec![start]),
        wait(2_000),
        Beat::Events(vec![AgentEvent::ToolEnd {
            call_id: "c1".to_string(),
            result: json!({
                "code": "ok",
                "summary": "still running as job 1 after 2s, no new output",
                "data": { "job": 1, "output": "" },
            })
            .to_string(),
            held: None,
        }]),
        wait(1_000),
        Beat::Events(vec![
            AgentEvent::ToolStart {
                name: "wait".to_string(),
                label: ToolLabel {
                    verb: "Wait".to_string(),
                    target: agent::model::LabelTarget::Text("for just verify".to_string()),
                },
                args: json!({}),
                call_id: "c2".to_string(),
            },
            AgentEvent::UsageUpdate {
                input_tokens: 6_100,
                output_tokens: 3_100,
            },
        ]),
        wait(9_000),
        Beat::Events(vec![printed(
            "c2",
            "cargo fmt --all --check\n    Checking lulu v0.1.0 (clients/cli)\n    Finished `dev` profile in 6.41s\n",
        )]),
        wait(5_000),
        Beat::Events(vec![printed(
            "c2",
            "cargo clippy --workspace --all-targets\n    Checking lulu-app v0.1.0 (clients/app)\n",
        )]),
    ]
}

/// The job board (§9.6): a `Run` that sent its command to the background
/// wears the `background` tag, and the `Wait` after it names the command,
/// `Wait for just verify`, in the face a `Run`'s command has, with the pane
/// the lines come to.
pub(crate) fn job_wait(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = session(&mut cx, job_wait_turn());
    render_twice(&mut cx, handle);
    let count = cx.update(|cx| ws.read(cx).transcript.row_count());
    let steps = rows_of(&mut cx, handle, "step", count);
    assert_eq!(steps.len(), 2, "the run and the wait: {steps:?}");
    assert_eq!(
        label_of(&mut cx, handle, ("step", steps[0])),
        "Run just verify"
    );
    assert_eq!(
        label_of(&mut cx, handle, ("step", steps[1])),
        "Wait for just verify",
        "the wait names the job it waits for"
    );
    assert!(
        has(&mut cx, handle, ("background-tag", steps[0])),
        "the run that started the job is tagged"
    );
    assert!(
        !has(&mut cx, handle, ("background-tag", steps[1])),
        "the wait is not"
    );
    assert_eq!(
        value_of(&mut cx, handle, ("step", steps[1])),
        "running 14s · output in the pane",
        "a wait sends its output to the pane, as a run does"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-job-wait", dark),
    );
}

/// The job board's pane (§14): 1440 px wide, on the running `Wait`: the
/// job's command at the top of the content, the lines the job has printed
/// since the model last saw its output under it, and a row that opens the
/// `Run` that started the job; that `Run`'s pane in turn links back to the
/// wait.
pub(crate) fn job_wait_pane(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = session_at(&mut cx, 1440., repo(), job_wait_turn(), &[]);
    render_twice(&mut cx, handle);
    let count = cx.update(|cx| ws.read(cx).transcript.row_count());
    let steps = rows_of(&mut cx, handle, "step", count);
    click_on(&mut cx, handle, ("step", steps[1]));
    assert!(cx.update(|cx| ws.read(cx).pane_open()));
    assert!(
        value_of(&mut cx, handle, "pane-head").ends_with("· turn 3"),
        "the wait is the last step of the third turn"
    );
    let printing = pane_lines(&mut cx, handle);
    assert_eq!(
        printing.first().map(String::as_str),
        Some("$ just verify"),
        "the command of the job the wait is about: {printing:?}"
    );
    assert!(
        printing
            .iter()
            .any(|line| line.contains("Checking lulu-app")),
        "the job's lines stream into the wait's pane: {printing:?}"
    );
    assert!(
        !printing.iter().any(|line| line.contains("No output yet")),
        "{printing:?}"
    );
    assert!(has(&mut cx, handle, "pane-job"), "the link to the run");
    assert_eq!(
        label_of(&mut cx, handle, ("pane-call", 0usize)),
        "Run: just verify",
        "it names the run that started the job"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-job-wait-pane", dark),
    );

    // The link opens the run, which links back to the wait.
    click_on(&mut cx, handle, ("pane-call", 0usize));
    let started = pane_lines(&mut cx, handle);
    assert_eq!(started.first().map(String::as_str), Some("$ just verify"));
    assert_eq!(
        label_of(&mut cx, handle, ("pane-call", 0usize)),
        "Wait: for just verify",
        "the run lists the waits on its job"
    );
}

/// The Working board's pane (§14): 1440 px wide,
/// so the pane sits beside the transcript, on the running `Run`: its command
/// and the lines it has printed so far, which the result replaces once the
/// command ends.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn working_pane(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut beats = third_turn_to_the_run();
    beats.push(Beat::Events(vec![
        run("c6", "cargo test -p lulu shell_card"),
        AgentEvent::UsageUpdate {
            input_tokens: 6_100,
            output_tokens: 3_100,
        },
    ]));
    // What the command has printed by the 14th second.
    beats.push(wait(9_000));
    beats.push(Beat::Events(vec![printed(
        "c6",
        "   Compiling lulu v0.1.0 (clients/cli)\n    Finished `test` profile [unoptimized + debuginfo] in 8.62s\n     Running unittests src/main.rs\n",
    )]));
    beats.push(wait(5_000));
    beats.push(Beat::Events(vec![printed(
        "c6",
        "\nrunning 3 tests\ntest tui::shell::tests::shell_card_keys_row ... ok\ntest tui::shell::tests::shell_card_title ... ok\n",
    )]));
    let (handle, ws) = session_at(&mut cx, 1440., repo(), beats, &[]);
    render_twice(&mut cx, handle);
    assert!(!has(&mut cx, handle, "pane"), "closed until asked");

    // A click on the running Run opens it in the pane.
    let count = cx.update(|cx| ws.read(cx).transcript.row_count());
    let steps = rows_of(&mut cx, handle, "step", count);
    click_on(&mut cx, handle, ("step", steps[2]));
    assert!(cx.update(|cx| ws.read(cx).pane_open()));
    assert!(has(&mut cx, handle, "pane"));
    assert!(
        has(&mut cx, handle, "transcript"),
        "beside the transcript at 1440 px"
    );
    assert_eq!(
        value_of(&mut cx, handle, "pane-head"),
        "17 of 17 · turn 3",
        "the step row and its place among the steps"
    );
    assert_eq!(value_of(&mut cx, handle, "tab-steps"), "17");
    assert_eq!(value_of(&mut cx, handle, "tab-changes"), "0");
    // The command's line and what it has printed, under it: the lines are
    // there while it runs.
    let printing = pane_lines(&mut cx, handle);
    assert_eq!(
        printing.first().map(String::as_str),
        Some("$ cargo test -p lulu shell_card")
    );
    assert!(
        printing.iter().any(|line| line.contains("running 3 tests")),
        "{printing:?}"
    );
    assert!(
        printing
            .iter()
            .any(|line| line.contains("shell_card_title ... ok")),
        "{printing:?}"
    );
    assert!(
        !printing.iter().any(|line| line.contains("test result")),
        "not what it has not printed: {printing:?}"
    );
    assert!(!has(&mut cx, handle, "pane-not-streamed"));
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find(("step", steps[2]))
            .and_then(|found| found.expanded()))
            .unwrap(),
        Some(true),
        "the row open in the pane is marked in the transcript"
    );
    render_twice(&mut cx, handle);
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-working-pane", dark),
    );

    // ← steps back to the edit before it, whose content is its whole diff.
    press(&mut cx, handle, "left");
    assert_eq!(value_of(&mut cx, handle, "pane-head"), "16 of 17 · turn 3");
    assert!(
        has(&mut cx, handle, "pane-diff"),
        "an edit shows its whole diff"
    );
    press(&mut cx, handle, "right");
    assert_eq!(value_of(&mut cx, handle, "pane-head"), "17 of 17 · turn 3");
    press(&mut cx, handle, "right");
    assert_eq!(
        value_of(&mut cx, handle, "pane-head"),
        "17 of 17 · turn 3",
        "no step after the last"
    );

    // The toolbar does the same with buttons you can see: no key is named.
    assert!(has(&mut cx, handle, "pane-toolbar"), "the Steps toolbar");
    assert!(!has(&mut cx, handle, "pane-keys"), "no row of keys");
    click_on(&mut cx, handle, "pane-previous");
    assert_eq!(value_of(&mut cx, handle, "pane-head"), "16 of 17 · turn 3");
    click_on(&mut cx, handle, "pane-next");
    assert_eq!(value_of(&mut cx, handle, "pane-head"), "17 of 17 · turn 3");
    click_on(&mut cx, handle, "pane-next");
    assert_eq!(
        value_of(&mut cx, handle, "pane-head"),
        "17 of 17 · turn 3",
        "Next step does nothing on the last"
    );
    assert!(
        has(&mut cx, handle, "pane-find"),
        "the search field is always there, with no button to open it"
    );
    assert!(!has(&mut cx, handle, "pane-search"));
    assert!(
        !has(&mut cx, handle, "pane-place"),
        "no place while it is empty"
    );

    // The run ends: its result takes the place of the lines, to read and to
    // search.
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.apply_events(vec![run_end("c6")], cx);
        });
    });
    render_twice(&mut cx, handle);
    let lines = pane_lines(&mut cx, handle);
    assert!(
        lines.iter().any(|line| line.contains("test result: ok")),
        "{lines:?}"
    );
    assert!(
        !lines.iter().any(|line| line.contains("running 3 tests")),
        "the result replaced what it had printed: {lines:?}"
    );
    press(&mut cx, handle, "/");
    assert!(
        has(&mut cx, handle, "pane-find"),
        "/ puts the keyboard in the search"
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("TEST", cx);
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(
        has(&mut cx, handle, "pane-place"),
        "its place among the matches"
    );
    press(&mut cx, handle, "escape");
    assert_eq!(
        value_of(&mut cx, handle, "pane-find"),
        "",
        "esc clears the search first"
    );
    assert!(!has(&mut cx, handle, "pane-place"));
    assert!(cx.update(|cx| ws.read(cx).pane_open()), "and not the pane");

    // y copies the content as plain text.
    press(&mut cx, handle, "y");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert!(copied.is_some_and(|text| text.contains("test result: ok")));
    assert!(has(&mut cx, handle, "pane-notice"), "and says so");
    cx.update(|cx| cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(String::new())));
    click_on(&mut cx, handle, "pane-copy");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert!(
        copied.is_some_and(|text| text.contains("test result: ok")),
        "Copy this step copies it too"
    );

    // Under 1280 px the pane takes the transcript's place.
    press(&mut cx, handle, "escape");
    assert!(!cx.update(|cx| ws.read(cx).pane_open()), "esc closes it");
    assert!(!has(&mut cx, handle, "pane"));
}

pub(crate) fn changed(
    path: &str,
    added: usize,
    removed: usize,
) -> agent::capabilities_core::ChangedFile {
    agent::capabilities_core::ChangedFile {
        path: path.to_string(),
        kind: agent::capabilities_core::ChangeKind::Modified,
        added,
        removed,
        writes: 1,
    }
}

/// The Done board's pane (§14): the footer's `2
/// files changed` opens the Changes tab on the first file, its diff against
/// the base under the rows, and Open in editor, Revert file and Commit 2
/// files…. Revert asks first; Commit opens its dialog with the files checked.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
pub(crate) fn done_pane(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut beats = third_turn_to_the_run();
    beats.extend(answer_beats());
    let (handle, ws) = session_at(&mut cx, 1440., repo(), beats, &[]);
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.set_changes(
                vec![
                    changed("clients/cli/src/tui/shell.rs", 1, 1),
                    changed("clients/cli/src/tui/tests.rs", 2, 2),
                ],
                cx,
            );
            ws.set_sides(
                &agent::capabilities_core::FileSides {
                    path: "clients/cli/src/tui/shell.rs".to_string(),
                    base: Some(KEYS_BEFORE.as_bytes().to_vec()),
                    current: Some(KEYS_AFTER.as_bytes().to_vec()),
                    outside: agent::capabilities_core::Outside::default(),
                },
                cx,
            );
        });
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(!has(&mut cx, handle, "pane"));

    click_on(&mut cx, handle, "files-changed");
    assert!(
        cx.update(|cx| ws.read(cx).pane_open()),
        "the footer's link opens the pane"
    );
    assert_eq!(
        cx.update(|cx| ws.read(cx).pane_tab()),
        lulu_app::views::Tab::Changes
    );
    assert_eq!(value_of(&mut cx, handle, "tab-changes"), "2");
    assert_eq!(value_of(&mut cx, handle, ("change", 0usize)), "M +1 −1");
    assert_eq!(value_of(&mut cx, handle, ("change", 1usize)), "M +2 −2");
    assert!(
        has(&mut cx, handle, ("pane-diff", 0usize)),
        "the first file opens with its diff"
    );
    assert!(
        !has(&mut cx, handle, ("pane-diff", 1usize)),
        "the others are shut"
    );
    // What is done to every file is on the toolbar; what is done to one, in
    // its row's `…` menu, shut until asked.
    assert!(has(&mut cx, handle, "pane-toolbar"), "the Changes toolbar");
    for button in ["revert-all", "commit"] {
        assert!(has(&mut cx, handle, button), "{button}");
    }
    assert!(has(&mut cx, handle, ("change-menu", 1usize)));
    assert!(!has(&mut cx, handle, "revert-file"), "no menu yet");
    render_twice(&mut cx, handle);
    capture(
        &mut cx,
        handle,
        out,
        if dark {
            "app-done-pane-dark"
        } else {
            "app-done-pane-light"
        },
    );

    // A press on a row opens its diff too: two at once; again, it shuts.
    click_on(&mut cx, handle, ("change", 1usize));
    assert!(has(&mut cx, handle, ("change", 1usize)));
    assert!(cx.update(|cx| ws.read(cx).file_expanded("clients/cli/src/tui/tests.rs")));
    assert!(cx.update(|cx| ws.read(cx).file_expanded("clients/cli/src/tui/shell.rs")));
    click_on(&mut cx, handle, ("change", 1usize));
    assert!(!cx.update(|cx| ws.read(cx).file_expanded("clients/cli/src/tui/tests.rs")));

    // ↓ chooses the next file for the keys and the menu.
    press(&mut cx, handle, "down");
    assert_eq!(
        cx.update(|cx| ws.read(cx).chosen_file().map(ToString::to_string)),
        Some("clients/cli/src/tui/tests.rs".to_string())
    );
    press(&mut cx, handle, "up");

    // The filter, drawn as the sessions' search, narrows the files: `/` puts
    // the keyboard in it, `esc` clears it and gives every file back.
    assert!(has(&mut cx, handle, "changes-filter"), "always there");
    assert!(
        !has(&mut cx, handle, "changes-place"),
        "nothing counted yet"
    );
    press(&mut cx, handle, "/");
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("TESTS", cx);
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(value_of(&mut cx, handle, "changes-place"), "1 of 2");
    assert!(
        !has(&mut cx, handle, ("change", 0usize)),
        "shell.rs left out"
    );
    assert!(has(&mut cx, handle, ("change", 1usize)), "tests.rs kept");
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("x", cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(
        has(&mut cx, handle, "changes-none"),
        "it says when none match"
    );
    press(&mut cx, handle, "escape");
    assert_eq!(value_of(&mut cx, handle, "changes-filter"), "");
    assert!(
        has(&mut cx, handle, ("change", 0usize)),
        "every file is back"
    );
    assert!(
        cx.update(|cx| ws.read(cx).pane_open()),
        "and the pane stays"
    );

    // The `…` menu holds Open in editor, Revert file… and Copy path.
    click_on(&mut cx, handle, ("change-menu", 0usize));
    for item in ["open-in-editor", "revert-file", "copy-path"] {
        assert!(has(&mut cx, handle, item), "{item}");
    }
    // Revert asks before it does anything.
    click_on(&mut cx, handle, "revert-file");
    assert!(has(&mut cx, handle, "revert-confirm"), "it asks");
    assert!(!has(&mut cx, handle, "revert-file"), "the menu shut");
    assert!(
        !has(&mut cx, handle, "revert-discards"),
        "only the session's own changes are put back: nothing to warn of"
    );
    click_on(&mut cx, handle, "revert-cancel");
    assert!(
        !has(&mut cx, handle, "revert-ask"),
        "cancelled: nothing happened"
    );
    // A change made in an editor between the session's read and its first
    // write goes with the revert: the question says so before it asks.
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.set_sides(
                &agent::capabilities_core::FileSides {
                    path: "clients/cli/src/tui/shell.rs".to_string(),
                    base: Some(KEYS_BEFORE.as_bytes().to_vec()),
                    current: Some(KEYS_AFTER.as_bytes().to_vec()),
                    outside: agent::capabilities_core::Outside {
                        before_first_write: true,
                        since_last_write: false,
                    },
                },
                cx,
            );
        });
        window.render_frame(cx);
    })
    .unwrap();
    click_on(&mut cx, handle, ("change-menu", 0usize));
    click_on(&mut cx, handle, "revert-file");
    assert!(has(&mut cx, handle, "revert-discards"), "it says what goes");
    assert!(has(&mut cx, handle, "revert-confirm"));
    click_on(&mut cx, handle, "revert-cancel");
    // Revert all asks too, and names what each file would also lose.
    click_on(&mut cx, handle, "revert-all");
    assert!(has(&mut cx, handle, "revert-confirm"), "it asks");
    assert!(has(&mut cx, handle, "revert-discards"), "it says what goes");
    click_on(&mut cx, handle, "revert-cancel");

    // Commit opens its dialog, every file checked.
    click_on(&mut cx, handle, "commit");
    assert!(has(&mut cx, handle, "commit-dialog"));
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find(("commit-file", 1usize))
            .and_then(|found| found.expanded()))
            .unwrap(),
        Some(true)
    );
    click_on(&mut cx, handle, ("commit-file", 1usize));
    assert_eq!(
        cx.update_window(handle.into(), |_, window, _| window
            .try_find(("commit-file", 1usize))
            .and_then(|found| found.expanded()))
            .unwrap(),
        Some(false),
        "a file can be left out"
    );
    // Without a message nothing is committed, and it says why.
    click_on(&mut cx, handle, "commit-go");
    assert!(has(&mut cx, handle, "commit-error"));
    capture(
        &mut cx,
        handle,
        out,
        if dark {
            "app-commit-dialog-dark"
        } else {
            "app-commit-dialog-light"
        },
    );
    press(&mut cx, handle, "escape");
    assert!(
        !has(&mut cx, handle, "commit-dialog"),
        "esc cancels the dialog"
    );
    assert!(
        cx.update(|cx| ws.read(cx).pane_open()),
        "and leaves the pane"
    );

    // ⇧⌘O closes the pane, and opens it again where it was.
    cx.update(lulu_app::keymap::bind);
    press(&mut cx, handle, "cmd-shift-o");
    assert!(!cx.update(|cx| ws.read(cx).pane_open()));
    press(&mut cx, handle, "cmd-shift-o");
    assert_eq!(
        cx.update(|cx| ws.read(cx).pane_tab()),
        lulu_app::views::Tab::Changes
    );
}

/// Expanded, the pane replaces the transcript.
pub(crate) fn narrow_pane(mut cx: HeadlessAppContext) {
    let mut beats = third_turn_to_the_run();
    beats.extend(answer_beats());
    let (handle, ws) = session_at(&mut cx, 1100., repo(), beats, &[]);
    render_twice(&mut cx, handle);
    assert!(has(&mut cx, handle, "transcript"));
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.expand(window, cx);
            ws.set_pane_expanded(true, window, cx);
        });
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(has(&mut cx, handle, "pane"));
    assert!(
        !has(&mut cx, handle, "transcript"),
        "the pane took its place"
    );
    assert!(
        !has(&mut cx, handle, "composer"),
        "expanded, it takes the composer's place too"
    );
}
