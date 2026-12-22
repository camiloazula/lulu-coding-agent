//! The Working and Done boards (`docs/design/app.md` §11), rendered
//! headlessly from scripted sessions with the clock held still (a step takes
//! the time the script lets pass), written to `target/screenshots/`, compared
//! with their references (`golden`) and asserted on their key elements; and the 2,000-step session the list has
//! to scroll at the frame rate. The README's board (`boards/readme.rs`) is only
//! written, not compared.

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

#[path = "boards/changes_pane.rs"]
mod changes_pane;
#[path = "boards/done.rs"]
mod done;
#[path = "boards/panes.rs"]
mod panes;
#[path = "boards/readme.rs"]
mod readme;
#[path = "boards/working.rs"]
mod working;
pub(crate) use changes_pane::*;
pub(crate) use done::*;
pub(crate) use panes::*;
pub(crate) use readme::*;
pub(crate) use working::*;

/// A beat of a script: what the agent sends, or time passing.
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
    session_view: &Entity<SessionView>,
    beats: Vec<Beat>,
) {
    for beat in beats {
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| match beat {
                Beat::Events(events) => session_view.apply_events(events, cx),
                Beat::Wait(by) => session_view.advance_clock(by),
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
    session_view_out: &mut Option<Entity<SessionView>>,
) -> WindowHandle<Root> {
    open_sized(cx, width, 900., folder, session_view_out)
}

/// [`open`], `height` tall.
pub(crate) fn open_sized(
    cx: &mut HeadlessAppContext,
    width: f32,
    height: f32,
    folder: PathBuf,
    session_view_out: &mut Option<Entity<SessionView>>,
) -> WindowHandle<Root> {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    let facts = Facts::new(agent::Config::default(), Some(model));
    cx.open_window(size(px(width), px(height)), |window, cx| {
        let workspace = cx.new(|cx| {
            let mut session_view = SessionView::new(None, None, facts, folder, window, cx);
            session_view.hold_clock_still();
            session_view.set_sessions(sessions(), Some("s-0".to_string()));
            session_view
        });
        *session_view_out = Some(workspace.clone());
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
    let mut session_view = None;
    let handle = open(cx, width, folder, &mut session_view);
    let session_view = session_view.unwrap();
    for (prompt, beats) in earlier_turns() {
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| session_view.begin_turn(prompt, cx));
        });
        play(cx, handle, &session_view, beats);
    }
    if images.is_empty() {
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| session_view.begin_turn(PROMPT, cx));
        });
    } else {
        cx.update(|cx| {
            session_view.update(cx, |session_view, cx| {
                session_view.begin_turn_with_images(PROMPT_WITH_IMAGE, images, cx);
            });
        });
    }
    play(cx, handle, &session_view, rest);
    (handle, session_view)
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
            .filter(|index| window.try_find((name, *index)).is_some())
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
    session_view: &Entity<SessionView>,
    name: &'static str,
    count: usize,
) -> Vec<usize> {
    found_anywhere(cx, handle, session_view, count, |cx| {
        rows_of(cx, handle, name, count)
    })
}

/// What `find` finds in the window with the list scrolled to each of its
/// `count` rows in turn: the union of those, in order. The list is put back
/// afterwards, to follow its end if it did, else to the row it showed at its
/// top.
pub(crate) fn found_anywhere(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    count: usize,
    mut find: impl FnMut(&mut HeadlessAppContext) -> Vec<usize>,
) -> Vec<usize> {
    let list = cx.update(|cx| session_view.read(cx).transcript.list().clone());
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

/// The answer, the Done board's.
pub(crate) fn answer_beats() -> Vec<Beat> {
    vec![
        wait(300),
        Beat::Events(vec![run("c6", "cargo test -p lulu shell_card")]),
        wait(18_200),
        Beat::Events(vec![run_end("c6")]),
        Beat::Events(vec![
            text("The card's keys row now reads `enter save · esc skip`. The change is in one place, the keys row builder in `clients/cli/src/tui/mod.rs`, so the hint row, the keys sheet and the golden all follow it.\n\n"),
            // Inline code in a wrapped paragraph, the shape in which gpui-base
            // 0.6.1 drew the word before a span on a line of its own (fixed
            // upstream in gpui-kit). The headless boards drew this
            // paragraph correctly on 0.6.1 too, so this is a reference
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

fn render_twice(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    for _ in 0..2 {
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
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
