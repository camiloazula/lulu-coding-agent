//! The Trace view's boards (`docs/design/app.md` §11, §16): the plane drawn
//! from scripted turns on a held clock, dark and light, and its flows: the
//! switch and its key, a click on a node at full width and in a narrow
//! window, the ground's click and drag, and what a frame of a long turn
//! costs.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent::sent::{RequestSent, Source};
use agent::turn::trace::{NodeId, NodeKind, Stop, TraceNode};
use agent::{AgentEvent, ToolLabel};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::views::trace::geometry::Zoom;
use lulu_app::views::trace::Target;
use lulu_app::views::{StepKey, View, Workspace};
use serde_json::json;

use super::boards::{
    capture, done, edit, edit_end, open, open_sized, play, read, read_end, repo, run, text,
    thought, wait, Beat,
};
use crate::Settle as _;

const MODEL: &str = "nemotron-3.5-lightning";

/// How tall the Far board is: the running line is as tall as its critter (46
/// px, where the ring's was 22), and the plane, which follows the running
/// turn, needs the room to keep the saved turn in view.
const FAR_HEIGHT: f32 = 940.;

/// The system prompt the boards' session is sent, on `model`.
fn system_prompt(model: &str) -> String {
    format!(
        "You are lulu, a local coding agent.\n\
         You work in the user's folder and ask before you change the machine.\n\
         Model: {model}\n\
         Paths prefixed with @ are files the user attached.\n\
         \n\
         # Workflow\n\
         1. Inspect: read the files the task names before you change them.\n\
         2. Modify: make the smallest change that does the task.\n\
         3. Test: run the project's tests when you changed code.\n\
         4. Report: say what you changed and what you checked.\n\
         \n\
         # Rules\n\
         - Read and run things yourself; never ask the user to paste code.\n\
         - Send the same call again only when something changed.\n\
         - [redacted:…] stands for a value hidden from you."
    )
}

/// The tools the boards' session offers: name and description.
const TOOLS: [(&str, &str); 5] = [
    (
        "read",
        "Read a UTF-8 text file: `N: text` lines, or a directory listing.",
    ),
    (
        "edit",
        "Change a file by replacing text the last read returned.",
    ),
    (
        "bash",
        "Run a command in the working directory: builds, tests, scripts.",
    ),
    (
        "text_search",
        "Search the files for a pattern; each hit is `path:line: text`.",
    ),
    ("web_search", "Search the web and return the first results."),
];

/// What a request of the boards' session is sent: the system prompt on
/// `model`, the tools `tools` offers, the workspace block of `date`, the
/// skills index and the tool-search note, and the memory's recall at its
/// end.
pub(crate) fn sent_on(model: &str, tools: &[(&str, &str)], date: &str) -> Arc<RequestSent> {
    let capability = |name: &str| Source::Capability(name.to_string());
    let mut sent = RequestSent::of_system(&system_prompt(model))
        .with_block(
            capability("workspace-context"),
            &format!(
                "# Workspace context\n- Today's date: {date}\n- Working directory: ~/Development/lulu\n- Git branch: main\n- The project's guide is CLAUDE.md: read it before you change code."
            ),
            false,
        )
        .with_block(
            capability("skills"),
            "# Skills\n- release: take a project to its first release\n- review: review a change",
            false,
        )
        .with_block(
            capability("tool-search"),
            "More tools can be loaded with `search_tools`: 11 are not loaded.",
            false,
        )
        .with_block(
            capability("memory"),
            "# Outputs saved to files\n- ~/.lulu/spill/a1.txt: cargo test output, 212 lines",
            true,
        );
    sent.reasoning = Some(agent::model::Reasoning::Effort("medium".to_string()));
    sent.max_tokens = Some(8_192);
    for (name, description) in tools {
        sent = sent.with_tool(name, description);
    }
    Arc::new(sent)
}

/// What every request of the boards' session is sent, unless a board says
/// otherwise.
pub(crate) fn sent() -> Arc<RequestSent> {
    sent_on("deepseek-flash (cloud)", &TOOLS, "2026-11-06")
}

pub(crate) fn request(n: u32) -> AgentEvent {
    request_sent(n, sent())
}

/// Request `n`, sent `sent`.
pub(crate) fn request_sent(n: u32, sent: Arc<RequestSent>) -> AgentEvent {
    AgentEvent::RequestStart {
        n,
        model: MODEL.to_string(),
        sent,
    }
}

/// Request `n` answered, having read `input` tokens (`cached` of them from
/// the cache) and written `output`.
pub(crate) fn answered(
    n: u32,
    input: u32,
    output: u32,
    cached: u32,
    first_token_ms: u64,
) -> AgentEvent {
    AgentEvent::RequestEnd {
        n,
        ending: agent::RequestEnding::Answered,
        usage: agent::model::Usage {
            input_tokens: input,
            output_tokens: output,
            cache_read_tokens: cached,
            cache_creation_tokens: 0,
        },
        cache_reported: true,
        first_token_ms: Some(first_token_ms),
        stop: Some(agent::model::StopReason::EndTurn),
    }
}

/// Request `n` answered with calls: its reply stopped on them.
pub(crate) fn called(
    n: u32,
    input: u32,
    output: u32,
    cached: u32,
    first_token_ms: u64,
) -> AgentEvent {
    match answered(n, input, output, cached, first_token_ms) {
        AgentEvent::RequestEnd {
            n,
            ending,
            usage,
            cache_reported,
            first_token_ms,
            ..
        } => AgentEvent::RequestEnd {
            n,
            ending,
            usage,
            cache_reported,
            first_token_ms,
            stop: Some(agent::model::StopReason::ToolUse),
        },
        other => other,
    }
}

fn search(id: &str, pattern: &str) -> AgentEvent {
    AgentEvent::ToolStart {
        name: "text_search".to_string(),
        label: ToolLabel {
            verb: "Search".to_string(),
            target: agent::model::LabelTarget::Text(format!("\"{pattern}\"")),
        },
        args: json!({ "pattern": pattern }),
        call_id: id.to_string(),
    }
}

fn search_end(id: &str, count: u64) -> AgentEvent {
    AgentEvent::ToolEnd {
        call_id: id.to_string(),
        result: json!({"code": "ok", "data": {"count": count}}).to_string(),
    }
}

/// The permission capability asks about the run `id` of `command`.
pub(crate) fn asks_to_run(approval_id: u64, id: &str, command: &str) -> AgentEvent {
    let args = json!({ "command": command });
    AgentEvent::ApprovalRequest {
        approval_id,
        tool_name: "bash".to_string(),
        label: agent::capabilities_core::tool_label("bash", &args),
        args,
        call_id: id.to_string(),
        session_rule: None,
        findings: Vec::new(),
    }
}

pub(crate) fn run_failed(id: &str) -> AgentEvent {
    AgentEvent::ToolEnd {
        call_id: id.to_string(),
        result: json!({
            "code": "error",
            "data": {"exit": 101},
            "error": "exit 101\ntest result: FAILED. 29 passed; 1 failed"
        })
        .to_string(),
    }
}

pub(crate) fn render(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    for _ in 0..3 {
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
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

pub(crate) fn label_of(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> String {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| {
        window
            .try_find(id)
            .and_then(|found| found.label().map(ToString::to_string))
            .unwrap_or_default()
    })
    .unwrap()
}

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

pub(crate) fn selected(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> Option<bool> {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| {
        window.try_find(id).and_then(|found| found.selected())
    })
    .unwrap()
}

pub(crate) fn bounds_of(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> gpui_kit::Bounds<gpui_kit::Pixels> {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| window.find(id).bounds())
        .unwrap()
}

/// The element id of the card of `id`.
fn card(id: NodeId) -> (&'static str, usize) {
    ("trace-node", usize::try_from(id.0).unwrap())
}

/// The id of the only node of the last turn `pick` says.
fn node_of(
    cx: &mut HeadlessAppContext,
    ws: &Entity<Workspace>,
    pick: impl Fn(&TraceNode) -> bool,
) -> NodeId {
    cx.update(|cx| {
        let trace = ws.read(cx).conversation.trace();
        let turn = trace.turns.last().expect("a turn");
        let found: Vec<&TraceNode> = turn.nodes.iter().filter(|node| pick(node)).collect();
        assert_eq!(found.len(), 1, "{:#?}", turn.nodes);
        found[0].id
    })
}

/// The pane's key of the first call `id` of turn `turn` (from 0).
fn call_key(turn: usize, id: &str) -> StepKey {
    StepKey::Call(agent::turn::trace::CallRef::new(turn, id))
}

fn call(id: &'static str) -> impl Fn(&TraceNode) -> bool {
    move |node| matches!(&node.kind, NodeKind::Tool(facts) if facts.call.id == id)
}

/// A window `width` wide on a held clock with the board's sidebar, `prompt`
/// begun and `beats` played, then the Trace view put on.
fn trace_of(
    cx: &mut HeadlessAppContext,
    width: f32,
    prompt: &str,
    beats: Vec<Beat>,
) -> (WindowHandle<Root>, Entity<Workspace>) {
    trace_sized(cx, width, 900., prompt, beats)
}

/// [`trace_of`], `height` tall.
fn trace_sized(
    cx: &mut HeadlessAppContext,
    width: f32,
    height: f32,
    prompt: &str,
    beats: Vec<Beat>,
) -> (WindowHandle<Root>, Entity<Workspace>) {
    let mut ws = None;
    let handle = open_sized(cx, width, height, repo(), &mut ws);
    let ws = ws.unwrap();
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn(prompt, cx)));
    play(cx, handle, &ws, beats);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    render(cx, handle);
    (handle, ws)
}

/// A short turn: a request that thought and answered.
pub(crate) fn short_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(600),
        Beat::Events(vec![thought("The reducer folds events into blocks.")]),
        wait(1_200),
        Beat::Events(vec![text(
            "The turn reducer folds the agent's events into the blocks every frontend draws.",
        )]),
        wait(900),
        Beat::Events(vec![answered(1, 9_800, 142, 7_000, 600)]),
        Beat::Events(done(9_800, 142)),
    ]
}

/// Done: a saved turn under the quiet row that says what it keeps, then a
/// short turn this launch ran, the plane opened on it.
pub(crate) fn done_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    // A board as tall as the session: the saved turn's quiet row, its
    // frame and the turn after it (whose first request has its Prompt node)
    // all show.
    let mut ws = None;
    let handle = open_sized(&mut cx, 1440., 1180., repo(), &mut ws);
    let ws = ws.unwrap();
    let saved = [
        agent::model::Message::user("what does the bridge do?"),
        agent::model::Message::assistant_text(
            "It runs the agent on a runtime of its own and hands calls over as futures.",
        ),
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
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("explain the turn reducer", cx)));
    play(&mut cx, handle, &ws, short_turn());
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    render(&mut cx, handle);

    assert!(has(&mut cx, handle, "trace-plane"));
    assert!(
        !has(&mut cx, handle, "transcript"),
        "the plane takes its place"
    );
    assert!(
        has(&mut cx, handle, "composer"),
        "the composer stays under it"
    );
    assert!(
        has(&mut cx, handle, "trace-saved"),
        "the saved turn says so"
    );
    // In view, not only drawn: the quiet row and the first frame's title
    // below the controls, the last frame's foot above the composer.
    let (composer, controls) = (
        bounds_of(&mut cx, handle, "composer"),
        bounds_of(&mut cx, handle, "trace-zoom"),
    );
    let saved_row = bounds_of(&mut cx, handle, "trace-saved");
    assert!(
        saved_row.top() >= controls.bottom(),
        "{saved_row:?} {controls:?}"
    );
    let first = bounds_of(&mut cx, handle, ("trace-frame", 0usize));
    assert!(
        first.top() >= saved_row.bottom(),
        "the first frame's title shows"
    );
    let last = bounds_of(&mut cx, handle, ("trace-frame", 1usize));
    assert!(last.bottom() <= composer.top(), "{last:?} {composer:?}");
    assert_eq!(selected(&mut cx, handle, "view-trace"), Some(true));
    assert_eq!(selected(&mut cx, handle, "view-chat"), Some(false));
    assert_eq!(label_of(&mut cx, handle, ("trace-frame", 0usize)), "Turn 1");
    assert_eq!(
        label_of(&mut cx, handle, ("trace-frame", 1usize)),
        "Turn 2 · 2.7s · 9.8k → 142"
    );
    let model = node_of(&mut cx, &ws, |node| {
        matches!(node.kind, NodeKind::Request(_))
    });
    assert_eq!(
        label_of(&mut cx, handle, card(model)),
        "Model: The turn reducer folds the agent's events into the blocks every frontend draws."
    );
    assert_eq!(
        value_of(&mut cx, handle, card(model)),
        "2.7s · thought 1.2s",
        "its thought marked on its card"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-done", dark),
    );
}

/// A request whose reply made three calls side by side, the third waiting
/// on you before it ran, and the request that read their results.
fn fan_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(400),
        Beat::Events(vec![thought(
            "Three places at once: the card, the words, the docs.",
        )]),
        wait(1_500),
        Beat::Events(vec![called(1, 12_400, 96, 9_000, 420)]),
        Beat::Events(vec![
            read("a", "clients/cli/src/tui/shell.rs"),
            search("b", "leave out"),
            run("c", "rg -n 'leave out' docs"),
        ]),
        wait(30),
        Beat::Events(vec![read_end("a", 212)]),
        wait(10),
        Beat::Events(vec![search_end("b", 4)]),
        // The run is asked about once the others are back: a call that ends
        // takes the window's question away (`Conversation::apply`).
        Beat::Events(vec![asks_to_run(7, "c", "rg -n 'leave out' docs")]),
        wait(3_100),
    ]
}

/// The rest of [`fan_turn`] once the run is allowed.
fn fan_turn_after() -> Vec<Beat> {
    vec![
        wait(40),
        Beat::Events(vec![super::boards::run_end("c")]),
        Beat::Events(vec![request(2)]),
        wait(900),
        Beat::Events(vec![text(
            "It is in tui/shell.rs, line 41, and in the keys sheet of tui.md.",
        )]),
        wait(500),
        Beat::Events(vec![answered(2, 13_100, 148, 12_000, 380)]),
        Beat::Events(done(25_500, 244)),
    ]
}

/// Play [`fan_turn`], allow the run, play the rest: in a window `width`
/// wide, on the Trace view.
fn fan_session(cx: &mut HeadlessAppContext, width: f32) -> (WindowHandle<Root>, Entity<Workspace>) {
    fan_sized(cx, width, 900.)
}

/// [`fan_session`], `height` tall: as tall as its turn, so its top and its
/// end both show.
fn fan_sized(
    cx: &mut HeadlessAppContext,
    width: f32,
    height: f32,
) -> (WindowHandle<Root>, Entity<Workspace>) {
    let (handle, ws) = trace_sized(
        cx,
        width,
        height,
        "find where the shell card says leave out",
        fan_turn(),
    );
    // The question card is under the plane, as under the transcript, and is
    // answered there.
    assert!(has(cx, handle, "question"), "the card under the plane");
    assert!(has(cx, handle, "trace-plane"));
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("choice", 0usize), cx);
    })
    .unwrap();
    render(cx, handle);
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert!(ws.conversation.question.is_none(), "answered from the card");
        assert_eq!(ws.view(), View::Trace, "and still on the trace");
    });
    play(cx, handle, &ws, fan_turn_after());
    render(cx, handle);
    (handle, ws)
}

/// Fan: three calls side by side under their request, the wait on the edge
/// into the run it held, and the run chosen in a narrow window (where a
/// click only chooses).
pub(crate) fn fan_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = fan_session(&mut cx, 1100.);
    let (a, b, c) = (
        node_of(&mut cx, &ws, call("a")),
        node_of(&mut cx, &ws, call("b")),
        node_of(&mut cx, &ws, call("c")),
    );
    let (left, middle, right) = (
        bounds_of(&mut cx, handle, card(a)),
        bounds_of(&mut cx, handle, card(b)),
        bounds_of(&mut cx, handle, card(c)),
    );
    assert_eq!(left.top(), middle.top(), "one row");
    assert_eq!(middle.top(), right.top());
    assert!(
        left.right() < middle.left() && middle.right() < right.left(),
        "side by side"
    );
    let plane = bounds_of(&mut cx, handle, "trace-plane");
    let spine = plane.center().x.as_f32();
    assert!(
        (middle.center().x.as_f32() - spine).abs() < 1.,
        "the middle call on the spine"
    );
    let wait_id = node_of(&mut cx, &ws, |node| {
        matches!(node.kind, NodeKind::Waiting { .. })
    });
    let wait_key = ("trace-wait", usize::try_from(wait_id.0).unwrap());
    assert_eq!(
        value_of(&mut cx, handle, wait_key),
        "3.1s",
        "how long it waited"
    );
    let chip = bounds_of(&mut cx, handle, wait_key);
    assert!(
        chip.center().y < right.top() && chip.center().x.as_f32() > spine,
        "on the edge into the run, between the rows"
    );
    assert_eq!(label_of(&mut cx, handle, card(b)), "Search: \"leave out\"");
    let first = node_of(
        &mut cx,
        &ws,
        |node| matches!(&node.kind, NodeKind::Request(facts) if facts.n == 1),
    );
    assert_eq!(
        label_of(&mut cx, handle, card(first)),
        "Model: Called 3 tools",
        "a request that wrote nothing says what it did"
    );
    cx.update_window(handle.into(), |_, window, cx| window.click(card(c), cx))
        .unwrap();
    render(&mut cx, handle);
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert_eq!(ws.trace_state().chosen(), Some(c));
        assert!(!ws.pane_open(), "a narrow window: the click only chooses");
    });
    assert_eq!(selected(&mut cx, handle, card(c)), Some(true));
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-fan", dark),
    );
}

/// A crowded turn: six reads folded into one card, long titles, a slow hook
/// aside its row, and a run that failed.
fn crowded_turn() -> Vec<Beat> {
    let mut beats = vec![
        Beat::Events(vec![request(1)]),
        wait(700),
        Beat::Events(vec![text(
            "I will read every file that says the words, then change the card, the sheet and the docs together so they agree.",
        )]),
        wait(1_100),
        Beat::Events(vec![called(1, 18_200, 310, 12_000, 700)]),
    ];
    let files = [
        "clients/cli/src/tui/shell.rs",
        "clients/cli/src/tui/keys_row.rs",
        "clients/cli/src/app/shell.rs",
        "docs/design/tui.md",
        "clients/cli/src/tui/tests.rs",
        "sdk/agent/src/present.rs",
    ];
    let mut reads = Vec::new();
    for (at, path) in files.iter().enumerate() {
        reads.push(read(&format!("r{at}"), path));
    }
    beats.push(Beat::Events(reads));
    beats.push(Beat::Events(vec![AgentEvent::HookRunning {
        label: Some("redact-paths · before the call".to_string()),
    }]));
    beats.push(wait(450));
    beats.push(Beat::Events(vec![AgentEvent::HookRunning { label: None }]));
    for at in 0..files.len() {
        beats.push(wait(8));
        beats.push(Beat::Events(vec![read_end(
            &format!("r{at}"),
            40 + 20 * at as u64,
        )]));
    }
    beats.extend([
        Beat::Events(vec![request(2)]),
        wait(2_300),
        Beat::Events(vec![called(2, 24_100, 820, 18_000, 900)]),
        Beat::Events(vec![
            edit(
                "e1",
                "clients/cli/src/tui/the_shell_card_and_the_words_its_hint_row_says.rs",
            ),
            edit(
                "e2",
                "docs/design/tui-keys-and-the-words-every-hint-row-says.md",
            ),
            run(
                "e3",
                "cargo test -p lulu shell_card -- --nocapture --test-threads=1",
            ),
        ]),
        wait(12),
        Beat::Events(vec![edit_end(
            "e1",
            "clients/cli/src/tui/the_shell_card_and_the_words_its_hint_row_says.rs",
            super::boards::KEYS_BEFORE,
            super::boards::KEYS_AFTER,
        )]),
        wait(9),
        Beat::Events(vec![edit_end(
            "e2",
            "docs/design/tui-keys-and-the-words-every-hint-row-says.md",
            "esc leave out\n",
            "esc skip\n",
        )]),
        wait(6_400),
        Beat::Events(vec![run_failed("e3")]),
        Beat::Events(vec![request(3)]),
        wait(1_900),
        Beat::Events(vec![text(
            "One test still says leave out: it reads the old words from a fixture.",
        )]),
        Beat::Events(vec![answered(3, 26_000, 210, 24_000, 640)]),
        Beat::Events(done(68_300, 1_340)),
    ]);
    beats
}

/// Crowded: the fold, the long titles cut with `…`, the hook aside its row
/// and the failed run with its cross and its `err` edge.
pub(crate) fn crowded_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = trace_of(
        &mut cx,
        1440.,
        "tidy the shell card's words everywhere they are said",
        crowded_turn(),
    );
    let fold = node_of(&mut cx, &ws, |node| {
        matches!(node.kind, NodeKind::Fold { .. })
    });
    assert_eq!(label_of(&mut cx, handle, card(fold)), "Read: 6 files");
    for at in 0..6 {
        let read = node_of(
            &mut cx,
            &ws,
            |node| matches!(&node.kind, NodeKind::Tool(facts) if facts.call.id == format!("r{at}")),
        );
        assert!(
            !has(&mut cx, handle, card(read)),
            "a folded read is in its fold"
        );
    }
    let failed = node_of(&mut cx, &ws, call("e3"));
    assert_eq!(value_of(&mut cx, handle, card(failed)), "failed");
    let hook = node_of(&mut cx, &ws, |node| matches!(node.kind, NodeKind::Hook));
    assert!(has(
        &mut cx,
        handle,
        ("trace-aside", usize::try_from(hook.0).unwrap())
    ));
    // The long title is cut inside its card.
    let first = node_of(
        &mut cx,
        &ws,
        |node| matches!(&node.kind, NodeKind::Request(facts) if facts.n == 1),
    );
    let model = bounds_of(&mut cx, handle, card(first));
    assert!((model.size.width.as_f32() - 222.).abs() < 0.5, "{model:?}");
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-crowded", dark),
    );
}

/// A turn that runs: a read done and a command still going, the edge into
/// it dashed, the live area with Stop under the plane.
pub(crate) fn running_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(800),
        Beat::Events(vec![text("The tests first, and the card while they run.")]),
        wait(600),
        Beat::Events(vec![called(1, 8_200, 120, 6_000, 500)]),
        Beat::Events(vec![
            read("a", "clients/cli/src/tui/shell.rs"),
            run("b", "cargo test -p lulu shell_card"),
            super::boards::printed("b", "running 30 tests\n"),
            AgentEvent::UsageUpdate {
                input_tokens: 8_200,
                output_tokens: 120,
            },
        ]),
        wait(20),
        Beat::Events(vec![read_end("a", 212)]),
        wait(14_000),
    ]
}

/// Running: the plane following the turn, the running run with the ring at
/// its right end and the `accent` edge into it, and under the plane the live
/// line with Stop, as under the transcript.
pub(crate) fn running_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = trace_of(&mut cx, 1440., "run the shell card tests", running_turn());
    assert!(has(&mut cx, handle, "liveline"), "the live line stays");
    assert!(!has(&mut cx, handle, "stop"), "with no Stop of its own");
    let (done, running) = (
        node_of(&mut cx, &ws, call("a")),
        node_of(&mut cx, &ws, call("b")),
    );
    assert_eq!(value_of(&mut cx, handle, card(running)), "running");
    assert_eq!(value_of(&mut cx, handle, card(done)), "20ms");
    assert_eq!(
        label_of(&mut cx, handle, ("trace-frame", 0usize)),
        "Turn 1 · running · 8.2k → 120"
    );
    let model = node_of(&mut cx, &ws, |node| {
        matches!(node.kind, NodeKind::Request(_))
    });
    assert_eq!(
        label_of(&mut cx, handle, card(model)),
        "Model: The tests first, and the card while they run."
    );
    cx.update(|cx| {
        let state = ws.read(cx).trace_state();
        assert!(state.is_following());
        assert_eq!(state.chosen(), None);
        let plane = state.plane().unwrap();
        let live: Vec<_> = plane.edges.iter().filter(|edge| edge.live).collect();
        assert_eq!(live.len(), 1, "one live edge");
        assert_eq!(live[0].to, running, "into the run");
    });
    // The whole turn is in view, its frame under the plane's top.
    let (frame, plane) = (
        bounds_of(&mut cx, handle, ("trace-frame", 0usize)),
        bounds_of(&mut cx, handle, "trace-plane"),
    );
    assert!(frame.top() > plane.top() && frame.bottom() < plane.bottom());
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-running", dark),
    );
}

/// The switch: the Done board's window on the chat, the pointer on Trace
/// with its tooltip, its name alone.
pub(crate) fn switch_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut ws = None;
    let handle = open(&mut cx, 1440., repo(), &mut ws);
    let ws = ws.unwrap();
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("explain the turn reducer", cx)));
    play(&mut cx, handle, &ws, short_turn());
    render(&mut cx, handle);
    assert_eq!(selected(&mut cx, handle, "view-chat"), Some(true));
    assert_eq!(label_of(&mut cx, handle, "view-chat"), "Chat");
    assert_eq!(label_of(&mut cx, handle, "view-trace"), "Trace");
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover("view-trace", cx);
    })
    .unwrap();
    for _ in 0..4 {
        cx.advance_clock(Duration::from_millis(250));
        cx.settle();
        render(&mut cx, handle);
    }
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-switch", dark),
    );
}

/// The value the zoom control says: the step's name.
fn step_of(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) -> String {
    value_of(cx, handle, "trace-zoom-step")
}

/// A press on the plane's ground, at its bottom left (its top left is the
/// search field's), which gives it the keyboard (and clears any choice).
pub(crate) fn press_ground(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    let plane = bounds_of(cx, handle, "trace-plane");
    let ground = gpui_kit::point(plane.left() + px(12.), plane.bottom() - px(12.));
    cx.update_window(handle.into(), |_, window, cx| {
        window.drag(ground, ground, cx);
    })
    .unwrap();
    render(cx, handle);
}

pub(crate) fn press_key(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, key: &str) {
    cx.update_window(handle.into(), |_, window, cx| window.press(key, cx))
        .unwrap();
    render(cx, handle);
}

pub(crate) fn click(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, cx| window.click(id, cx))
        .unwrap();
    render(cx, handle);
}

/// A turn with each shape Mid is for: a fan of three calls, the third
/// waiting on you and then failing, six reads folded, and the answer.
fn shapes_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(500),
        Beat::Events(vec![called(1, 11_000, 90, 8_000, 400)]),
        Beat::Events(vec![
            read("a", "clients/cli/src/tui/shell.rs"),
            search("b", "leave out"),
            run("c", "cargo test -p lulu shell_card"),
        ]),
        wait(20),
        Beat::Events(vec![read_end("a", 212)]),
        wait(10),
        Beat::Events(vec![search_end("b", 4)]),
        Beat::Events(vec![asks_to_run(7, "c", "cargo test -p lulu shell_card")]),
        wait(2_400),
    ]
}

/// The rest of [`shapes_turn`] once the run is allowed.
fn shapes_turn_after() -> Vec<Beat> {
    let mut reads = Vec::new();
    let mut ends = Vec::new();
    for at in 0..6 {
        let id = format!("r{at}");
        reads.push(read(&id, &format!("clients/cli/src/tui/part_{at}.rs")));
        ends.push(read_end(&id, 40));
    }
    vec![
        wait(3_200),
        Beat::Events(vec![run_failed("c")]),
        Beat::Events(vec![request(2)]),
        wait(1_100),
        Beat::Events(vec![called(2, 13_000, 120, 11_000, 300)]),
        Beat::Events(reads),
        wait(60),
        Beat::Events(ends),
        Beat::Events(vec![request(3)]),
        wait(800),
        Beat::Events(vec![text("One test reads the old words from a fixture.")]),
        Beat::Events(vec![answered(3, 15_000, 160, 13_000, 350)]),
        Beat::Events(done(39_000, 370)),
    ]
}

/// Play [`shapes_turn`] in a window `width` wide, allow the run from the
/// question card under the plane, play the rest.
fn shapes_session(
    cx: &mut HeadlessAppContext,
    width: f32,
) -> (WindowHandle<Root>, Entity<Workspace>) {
    let (handle, ws) = trace_of(cx, width, "make every card say skip", shapes_turn());
    cx.update_window(handle.into(), |_, window, cx| {
        window.click(("choice", 0usize), cx);
    })
    .unwrap();
    render(cx, handle);
    play(cx, handle, &ws, shapes_turn_after());
    render(cx, handle);
    (handle, ws)
}

/// Mid: the zoom control's `−` takes the plane a step out, and Fit puts the
/// turn in the middle; every node a chip of its tile and its word, the fan
/// side by side, the wait a glyph on its edge, the fold one chip, the failed
/// run's `err` edge.
pub(crate) fn mid_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = shapes_session(&mut cx, 1440.);
    assert_eq!(step_of(&mut cx, handle), "Near");
    click(&mut cx, handle, "trace-zoom-out");
    assert_eq!(step_of(&mut cx, handle), "Mid");
    click(&mut cx, handle, "trace-fit");
    assert_eq!(
        step_of(&mut cx, handle),
        "Mid",
        "the turn does not fit at Near"
    );
    // The pointer off the control, on the ground.
    press_ground(&mut cx, handle);
    let run = node_of(&mut cx, &ws, call("c"));
    let chip = bounds_of(&mut cx, handle, card(run));
    assert!((chip.size.height.as_f32() - 28.).abs() < 0.5, "{chip:?}");
    assert_eq!(value_of(&mut cx, handle, card(run)), "failed");
    let fold = node_of(&mut cx, &ws, |node| {
        matches!(node.kind, NodeKind::Fold { .. })
    });
    assert!(has(&mut cx, handle, card(fold)));
    let wait_id = node_of(&mut cx, &ws, |node| {
        matches!(node.kind, NodeKind::Waiting { .. })
    });
    let wait_key = ("trace-wait", usize::try_from(wait_id.0).unwrap());
    let glyph = bounds_of(&mut cx, handle, wait_key);
    assert!(
        glyph.size.width.as_f32() <= 24.,
        "the glyph alone: {glyph:?}"
    );
    // The whole turn is in view.
    let (frame, plane) = (
        bounds_of(&mut cx, handle, ("trace-frame", 0usize)),
        bounds_of(&mut cx, handle, "trace-plane"),
    );
    assert!(frame.top() > plane.top() && frame.bottom() < plane.bottom());
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-mid", dark),
    );
}

/// A turn that read, searched and ran, the run failing, with no question.
pub(crate) fn calls_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(300),
        Beat::Events(vec![thought("The card first, then the tests.")]),
        wait(1_400),
        Beat::Events(vec![text("Reading the card and running its tests.")]),
        wait(600),
        Beat::Events(vec![called(1, 9_000, 80, 6_000, 300)]),
        Beat::Events(vec![
            read("a", "clients/cli/src/tui/shell.rs"),
            run("b", "cargo test -p lulu shell_card"),
        ]),
        wait(40),
        Beat::Events(vec![read_end("a", 212)]),
        wait(4_200),
        Beat::Events(vec![run_failed("b")]),
        Beat::Events(vec![request(2)]),
        wait(900),
        Beat::Events(vec![text("A test reads the old words.")]),
        wait(400),
        Beat::Events(vec![answered(2, 10_000, 60, 8_000, 250)]),
        Beat::Events(done(19_000, 140)),
    ]
}

/// A window on a saved turn and then the turns of `played`, each begun
/// with its prompt, on the Trace view.
fn sessions_of(
    cx: &mut HeadlessAppContext,
    played: Vec<(&str, Vec<Beat>)>,
) -> (WindowHandle<Root>, Entity<Workspace>) {
    sessions_sized(cx, 900., played)
}

/// [`sessions_of`] in a window `height` tall.
fn sessions_sized(
    cx: &mut HeadlessAppContext,
    height: f32,
    played: Vec<(&str, Vec<Beat>)>,
) -> (WindowHandle<Root>, Entity<Workspace>) {
    let mut ws = None;
    let handle = open_sized(cx, 1440., height, repo(), &mut ws);
    let ws = ws.unwrap();
    let saved = [
        agent::model::Message::user("what does the bridge do?"),
        agent::model::Message::assistant_text(
            "It runs the agent on a runtime of its own and hands calls over as futures.",
        ),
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
    for (prompt, beats) in played {
        cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn(prompt, cx)));
        play(cx, handle, &ws, beats);
    }
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    render(cx, handle);
    (handle, ws)
}

/// Far: the keys `-` twice take the plane to Far, where the session is a
/// column of blocks: the saved turn's mark and one bar under the quiet row,
/// a turn's model bars in two tones, a failed run's bar in `err`, the
/// running turn's run in `accent`; a click on a block chooses its turn.
pub(crate) fn far_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = sessions_sized(
        &mut cx,
        FAR_HEIGHT,
        vec![
            ("explain the turn reducer", short_turn()),
            ("run the shell card tests", calls_turn()),
            ("and again, with the fixture", running_turn()),
        ],
    );
    press_ground(&mut cx, handle);
    press_key(&mut cx, handle, "-");
    press_key(&mut cx, handle, "-");
    assert_eq!(step_of(&mut cx, handle), "Far");
    assert!(has(&mut cx, handle, "trace-saved"), "the quiet row stays");
    click(&mut cx, handle, ("trace-frame", 2usize));
    // The click opened the turn's facts in the pane; `esc` closes it and
    // the turn stays chosen.
    cx.update(|cx| {
        assert_eq!(ws.read(cx).pane_step(), Some(StepKey::Turn(2)));
    });
    press_key(&mut cx, handle, "escape");
    cx.update(|cx| assert!(!ws.read(cx).pane_open()));
    assert_eq!(
        selected(&mut cx, handle, ("trace-frame", 2usize)),
        Some(true)
    );
    cx.update(|cx| assert_eq!(ws.read(cx).trace_state().marked_turn(), Some(2)));
    let plane = cx.update(|cx| ws.read(cx).trace_state().plane().unwrap());
    assert!(plane.nodes.is_empty(), "no node at Far");
    let (first, last, view) = (
        bounds_of(&mut cx, handle, ("trace-frame", 0usize)),
        bounds_of(&mut cx, handle, ("trace-frame", 3usize)),
        bounds_of(&mut cx, handle, "trace-plane"),
    );
    assert!(
        first.top() > view.top() && last.bottom() < view.bottom(),
        "the session"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-far", dark),
    );
}

/// Follow: a turn runs and the reader has moved the plane up, away from its
/// newest: the `Follow` chip at the plane's foot.
pub(crate) fn follow_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = sessions_of(
        &mut cx,
        vec![
            ("explain the turn reducer", short_turn()),
            ("run the shell card tests", calls_turn()),
            ("run them again", running_turn()),
        ],
    );
    assert!(!has(&mut cx, handle, "trace-follow"), "it follows");
    cx.update(|cx| ws.update(cx, |ws, cx| ws.pan_trace(0., 1_400., cx)));
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "trace-follow"));
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-follow", dark),
    );
}

/// The Trace view's boards, in `dark` or light.
pub(crate) fn boards(context: fn() -> HeadlessAppContext, out: &Path, dark: bool) {
    done_board(context(), out, dark);
    fan_board(context(), out, dark);
    crowded_board(context(), out, dark);
    running_board(context(), out, dark);
    switch_board(context(), out, dark);
    mid_board(context(), out, dark);
    far_board(context(), out, dark);
    follow_board(context(), out, dark);
    mid_board_large(context(), out, dark);
    call_board(context(), out, dark);
    request_board(context(), out, dark);
    end_board(context(), out, dark);
    caption_boards(context(), out, dark);
    caption_mid_board(context(), out, dark);
    walk_board(context(), out, dark);
    thought_board(context(), out, dark);
    facts_narrow_board(context(), out, dark);
    prompt_board(context(), out, dark);
    prompt_diff_board(context(), out, dark);
    prompt_tools_board(context(), out, dark);
    nudge_board(context(), out, dark);
    settings_board(context(), out, dark);
    tools_added_board(context(), out, dark);
    shed_board(context(), out, dark);
    recorded_trace_board(context(), out, dark);
    recorded_chat_board(context(), out, dark);
}

/// The zoom's every way in: the control's `−` and `+` (inert at their
/// ends), the keys `=` `-` `0` on the plane (and not `⌘=`, which is the
/// text's size), `⌘` with the wheel and a pinch about the pointer, Fit; at
/// Far a click chooses a turn, a double click and `enter` fit it; a press on
/// the turn rail goes to a turn; the `Follow` chip follows again.
pub(crate) fn the_zoom_steps_fits_and_follows(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, ws) = shapes_session(&mut cx, 1440.);
    let zoom = |cx: &mut HeadlessAppContext| cx.update(|cx| ws.read(cx).trace_state().zoom());
    // The control, inert at its ends.
    click(&mut cx, handle, "trace-zoom-in");
    assert_eq!(zoom(&mut cx), Zoom::Near, "inert at Near");
    click(&mut cx, handle, "trace-zoom-out");
    click(&mut cx, handle, "trace-zoom-out");
    assert_eq!(zoom(&mut cx), Zoom::Far);
    click(&mut cx, handle, "trace-zoom-out");
    assert_eq!(zoom(&mut cx), Zoom::Far, "inert at Far");
    click(&mut cx, handle, "trace-zoom-in");
    assert_eq!(zoom(&mut cx), Zoom::Mid);
    // The keys, once the plane has the keyboard.
    press_ground(&mut cx, handle);
    press_key(&mut cx, handle, "=");
    assert_eq!(zoom(&mut cx), Zoom::Near);
    press_key(&mut cx, handle, "-");
    assert_eq!(zoom(&mut cx), Zoom::Mid);
    let size = cx.update(|cx| lulu_app::theme::tokens(cx).size);
    press_key(&mut cx, handle, "cmd-=");
    assert_eq!(zoom(&mut cx), Zoom::Mid, "⌘= is the text's size");
    assert_ne!(cx.update(|cx| lulu_app::theme::tokens(cx).size), size);
    press_key(&mut cx, handle, "cmd-0");
    assert_eq!(cx.update(|cx| lulu_app::theme::tokens(cx).size), size);
    press_key(&mut cx, handle, "0");
    assert_eq!(
        zoom(&mut cx),
        Zoom::Mid,
        "Fit: the turn does not fit at Near"
    );
    // ⌘ with the wheel: a step for each threshold crossed.
    let plane = bounds_of(&mut cx, handle, "trace-plane");
    let at = plane.center();
    // A throw of the wheel begins with its first event (`began`).
    let wheel = |cx: &mut HeadlessAppContext, dy: f32, began: bool| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_event(
                gpui_kit::PlatformInput::ScrollWheel(gpui_kit::ScrollWheelEvent {
                    position: at,
                    delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(dy))),
                    modifiers: gpui_kit::Modifiers {
                        platform: true,
                        ..Default::default()
                    },
                    touch_phase: if began {
                        gpui_kit::TouchPhase::Started
                    } else {
                        gpui_kit::TouchPhase::Moved
                    },
                }),
                cx,
            );
        })
        .unwrap();
        render(cx, handle);
    };
    wheel(&mut cx, 30., true);
    assert_eq!(zoom(&mut cx), Zoom::Mid, "not yet a step");
    wheel(&mut cx, 40., false);
    assert_eq!(zoom(&mut cx), Zoom::Near, "a step nearer");
    wheel(&mut cx, -90., false);
    assert_eq!(
        zoom(&mut cx),
        Zoom::Near,
        "the rest of the throw is no step"
    );
    wheel(&mut cx, -70., true);
    assert_eq!(zoom(&mut cx), Zoom::Mid, "a new throw steps");
    // A pinch, the pointer on the plane (a pinch after a key is the
    // pointer's again once it moves).
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover("trace-plane", cx);
    })
    .unwrap();
    let pinch = |cx: &mut HeadlessAppContext, delta: f32| {
        cx.update_window(handle.into(), |_, window, cx| {
            window.dispatch_event(
                gpui_kit::PlatformInput::Pinch(gpui_kit::PinchEvent {
                    position: at,
                    delta,
                    modifiers: gpui_kit::Modifiers::default(),
                    phase: gpui_kit::TouchPhase::Moved,
                }),
                cx,
            );
        })
        .unwrap();
        render(cx, handle);
    };
    pinch(&mut cx, -0.25);
    assert_eq!(zoom(&mut cx), Zoom::Far, "a pinch in, farther");
    pinch(&mut cx, 0.25);
    assert_eq!(zoom(&mut cx), Zoom::Mid);
    // Far: a click chooses the turn, a double click fits it; enter too.
    click(&mut cx, handle, "trace-zoom-out");
    click(&mut cx, handle, ("trace-frame", 0usize));
    assert_eq!(
        selected(&mut cx, handle, ("trace-frame", 0usize)),
        Some(true)
    );
    cx.update_window(handle.into(), |_, window, cx| {
        window.double_click(("trace-frame", 0usize), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(zoom(&mut cx), Zoom::Mid, "fitted");
    click(&mut cx, handle, "trace-zoom-out");
    click(&mut cx, handle, ("trace-frame", 0usize));
    press_key(&mut cx, handle, "enter");
    assert_eq!(zoom(&mut cx), Zoom::Mid, "enter fits the turn chosen");

    // A long session: the timeline goes to the first turn, and a running
    // turn's Follow chip brings the newest back.
    let mut cx2 = cx;
    let (handle, ws) = sessions_of(
        &mut cx2,
        vec![
            ("explain the turn reducer", short_turn()),
            ("run the shell card tests", calls_turn()),
            ("tidy the shell card's words", crowded_turn()),
            ("run them again", running_turn()),
        ],
    );
    click(&mut cx2, handle, ("timeline-turn", 0usize));
    let (frame, plane) = (
        bounds_of(&mut cx2, handle, ("trace-frame", 0usize)),
        bounds_of(&mut cx2, handle, "trace-plane"),
    );
    assert!(
        frame.top() >= plane.top() && frame.top() < plane.bottom(),
        "the top"
    );
    cx2.update(|cx| assert!(!ws.read(cx).trace_state().is_following()));
    assert!(has(&mut cx2, handle, "trace-follow"));
    click(&mut cx2, handle, "trace-follow");
    cx2.update(|cx| assert!(ws.read(cx).trace_state().is_following()));
    assert!(!has(&mut cx2, handle, "trace-follow"), "it follows");
    let last = bounds_of(&mut cx2, handle, ("trace-frame", 4usize));
    let plane = bounds_of(&mut cx2, handle, "trace-plane");
    assert!(
        last.bottom() <= plane.bottom() + px(1.),
        "the newest in view"
    );
}

/// The switch puts the trace on and the chat back, as `⇧⌘T` does; under the
/// width where the strip is tight its parts are icons alone.
pub(crate) fn the_switch_and_its_key_change_the_view(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, ws) = {
        let mut ws = None;
        let handle = open(&mut cx, 1440., repo(), &mut ws);
        (handle, ws.unwrap())
    };
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("explain the turn reducer", cx)));
    play(&mut cx, handle, &ws, short_turn());
    render(&mut cx, handle);
    assert_eq!(
        cx.update(|cx| ws.read(cx).view()),
        View::Chat,
        "it starts on the chat"
    );
    let wide = bounds_of(&mut cx, handle, "view-trace").size.width.as_f32();
    cx.update_window(handle.into(), |_, window, cx| {
        window.click("view-trace", cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(cx.update(|cx| ws.read(cx).view()), View::Trace);
    assert!(has(&mut cx, handle, "trace-plane"));
    cx.update_window(handle.into(), |_, window, cx| {
        window.press("cmd-shift-t", cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        cx.update(|cx| ws.read(cx).view()),
        View::Chat,
        "the key toggles"
    );
    assert!(has(&mut cx, handle, "transcript"));
    cx.update_window(handle.into(), |_, window, cx| {
        window.press("cmd-shift-t", cx);
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(cx.update(|cx| ws.read(cx).view()), View::Trace);
    // A cleared conversation is back on the chat.
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.apply_events(vec![AgentEvent::SessionCleared], cx);
        });
    });
    assert_eq!(cx.update(|cx| ws.read(cx).view()), View::Chat);

    // A narrow window: the same icon buttons, as wide as at full width.
    let mut narrow = None;
    let small = open(&mut cx, 700., repo(), &mut narrow);
    render(&mut cx, small);
    let tight = bounds_of(&mut cx, small, "view-trace").size.width.as_f32();
    assert!(
        tight < 30. && (wide - tight).abs() < 0.5,
        "icons alone, at every width: {tight} against {wide}"
    );
    assert_eq!(
        label_of(&mut cx, small, "view-trace"),
        "Trace",
        "it still names itself"
    );
}

/// At full width a click on a node chooses it and opens its step in the
/// pane beside; in a narrow window it only chooses, and a double click
/// opens. A click on the ground clears the choice, and a drag pans the plane
/// and stops it following.
pub(crate) fn a_click_chooses_and_opens_and_the_ground_pans(mut cx: HeadlessAppContext) {
    let (handle, ws) = fan_sized(&mut cx, 1440., 1080.);
    let run = node_of(&mut cx, &ws, call("c"));
    cx.update_window(handle.into(), |_, window, cx| window.click(card(run), cx))
        .unwrap();
    render(&mut cx, handle);
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert_eq!(ws.trace_state().chosen(), Some(run));
        assert!(ws.pane_open(), "the pane opens on its step");
        assert_eq!(ws.pane_step(), Some(call_key(0, "c")));
        assert_eq!(ws.view(), View::Trace, "beside the plane");
    });
    // The second click of a double click at full width is nothing: the
    // plane narrowed under it, and the run chosen stayed where it was.
    let at = bounds_of(&mut cx, handle, card(run)).center();
    cx.update_window(handle.into(), |_, window, cx| {
        window.double_click(card(run), cx);
    })
    .unwrap();
    render(&mut cx, handle);
    let after = bounds_of(&mut cx, handle, card(run)).center();
    assert!(
        (after.x - at.x).abs() < px(1.) && (after.y - at.y).abs() < px(1.),
        "the chosen card did not move: {at:?} to {after:?}"
    );
    cx.update(|cx| assert_eq!(ws.read(cx).trace_state().chosen(), Some(run)));
    // The request has no step: chosen, and the pane shows its page.
    let model = node_of(
        &mut cx,
        &ws,
        |node| matches!(&node.kind, NodeKind::Request(facts) if facts.n == 2),
    );
    cx.update_window(handle.into(), |_, window, cx| window.click(card(model), cx))
        .unwrap();
    render(&mut cx, handle);
    cx.update(|cx| assert_eq!(ws.read(cx).trace_state().chosen(), Some(model)));
    cx.update(|cx| {
        assert_eq!(
            ws.read(cx).pane_step(),
            Some(StepKey::Node { turn: 0, id: model })
        );
    });
    // `esc` on the plane closes the pane, which gives the plane its width
    // back.
    press_key(&mut cx, handle, "escape");
    cx.update(|cx| assert!(!ws.read(cx).pane_open()));

    // The ground: a click clears the choice; a drag moves the plane.
    let plane = bounds_of(&mut cx, handle, "trace-plane");
    let ground = gpui_kit::point(plane.left() + px(12.), plane.bottom() - px(12.));
    let before = cx.update(|cx| ws.read(cx).trace_state().pan()).unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.drag(ground, ground, cx);
    })
    .unwrap();
    render(&mut cx, handle);
    cx.update(|cx| assert_eq!(ws.read(cx).trace_state().chosen(), None, "cleared"));
    cx.update_window(handle.into(), |_, window, cx| {
        window.drag(
            ground,
            gpui_kit::point(ground.x + px(40.), ground.y - px(60.)),
            cx,
        );
    })
    .unwrap();
    render(&mut cx, handle);
    cx.update(|cx| {
        let state = ws.read(cx).trace_state();
        let after = state.pan().unwrap();
        assert!(
            (after.x - before.x - 40.).abs() < 1. && (after.y - before.y + 60.).abs() < 1.,
            "{before:?} to {after:?}"
        );
        assert!(!state.is_following(), "the reader moved it");
    });
    // A press on a card that moves pans the plane too, and chooses nothing.
    let model_at = bounds_of(&mut cx, handle, card(model)).center();
    let pan = cx.update(|cx| ws.read(cx).trace_state().pan()).unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.drag(
            model_at,
            gpui_kit::point(model_at.x, model_at.y - px(50.)),
            cx,
        );
    })
    .unwrap();
    render(&mut cx, handle);
    cx.update(|cx| {
        let state = ws.read(cx).trace_state();
        let moved = state.pan().unwrap();
        assert!((moved.y - pan.y + 50.).abs() < 1., "{pan:?} to {moved:?}");
        assert_eq!(state.chosen(), None, "a pan, not a click");
    });
    // The wheel pans, a real wheel event; one that moves nothing (the end of
    // a trackpad's gesture) is no pan.
    let pan = cx.update(|cx| ws.read(cx).trace_state().pan()).unwrap();
    cx.update_window(handle.into(), |_, window, cx| {
        window.scroll(
            "trace-plane",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-30.))),
            cx,
        );
    })
    .unwrap();
    render(&mut cx, handle);
    let wheeled = cx.update(|cx| ws.read(cx).trace_state().pan()).unwrap();
    assert!(
        (wheeled.y - pan.y + 30.).abs() < 1.,
        "{pan:?} to {wheeled:?}"
    );
    cx.update(|cx| ws.update(cx, |ws, _| ws.follow_trace_again()));
    cx.update_window(handle.into(), |_, window, cx| {
        window.scroll(
            "trace-plane",
            gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(0.))),
            cx,
        );
    })
    .unwrap();
    render(&mut cx, handle);
    cx.update(|cx| {
        assert!(
            ws.read(cx).trace_state().is_following(),
            "a wheel event that moves nothing leaves it following"
        );
    });
    // The plane never leaves the view.
    cx.update(|cx| ws.update(cx, |ws, cx| ws.pan_trace(0., -100_000., cx)));
    render(&mut cx, handle);
    let frame = bounds_of(&mut cx, handle, ("trace-frame", 0usize));
    let plane = bounds_of(&mut cx, handle, "trace-plane");
    assert!(
        frame.bottom() > plane.top() + px(40.),
        "the session stays in view"
    );

    // In a narrow window a click chooses; a double click opens.
    let mut cx2 = cx;
    let (narrow, ws2) = fan_sized(&mut cx2, 1100., 1000.);
    let run = node_of(&mut cx2, &ws2, call("c"));
    cx2.update_window(narrow.into(), |_, window, cx| window.click(card(run), cx))
        .unwrap();
    render(&mut cx2, narrow);
    cx2.update(|cx| assert!(!ws2.read(cx).pane_open()));
    cx2.update_window(narrow.into(), |_, window, cx| {
        window.double_click(card(run), cx);
    })
    .unwrap();
    render(&mut cx2, narrow);
    cx2.update(|cx| {
        let ws = ws2.read(cx);
        assert!(ws.pane_open(), "a double click opens it");
        assert_eq!(ws.pane_step(), Some(call_key(0, "c")));
    });
}

/// A turn of three hundred nodes on the plane: what a frame of it costs as
/// the reader pans it, with only the cards on screen built.
/// What it measures is written to stderr.
pub(crate) fn three_hundred_nodes(mut cx: HeadlessAppContext) {
    let mut ws = None;
    let handle = open(&mut cx, 1440., repo(), &mut ws);
    let ws = ws.unwrap();
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("run them one by one", cx)));
    let mut events = Vec::new();
    for n in 1..=149u32 {
        let id = format!("s{n}");
        events.push(request(n));
        events.push(answered(n, 1_000 + n, 20, 0, 100));
        events.push(read(&id, &format!("src/module_{n}.rs")));
        events.push(read_end(&id, 120));
    }
    events.push(request(150));
    events.push(text("Read them all."));
    events.push(answered(150, 2_000, 30, 0, 100));
    events.extend(done(160_000, 3_000));
    cx.update(|cx| ws.update(cx, |ws, cx| ws.apply_events(events, cx)));
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    let nodes = cx.update(|cx| {
        ws.read(cx)
            .conversation
            .trace()
            .turns
            .iter()
            .map(|turn| {
                turn.nodes
                    .iter()
                    .filter(|node| node.inside.is_none())
                    .count()
            })
            .sum::<usize>()
    });
    assert!(nodes >= 300, "{nodes} nodes");
    let frame = |cx: &mut HeadlessAppContext| {
        let began = Instant::now();
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        began.elapsed()
    };
    let first = frame(&mut cx);
    let mut worst = Duration::ZERO;
    let mut total = Duration::ZERO;
    for step in 0..10 {
        cx.update(|cx| {
            ws.update(cx, |ws, cx| {
                ws.pan_trace(0., if step < 5 { 400. } else { -400. }, cx);
            });
        });
        let spent = frame(&mut cx);
        worst = worst.max(spent);
        total += spent;
    }
    eprintln!(
        "{nodes} nodes on the Trace plane: first frame {first:?}, a pan's frame mean {:?}, worst {worst:?}",
        total / 10
    );
    assert_only_the_view_is_built(&mut cx, handle, &ws);
    assert!(
        total / 10 < FRAME_LIMIT,
        "a frame of {nodes} nodes takes {:?}",
        total / 10
    );
}

/// The most a frame of the plane may take on average in these measures. A
/// debug build draws one of forty turns in under 2 ms with only what is on
/// screen built (36 ms when every node was), the gate's instrumented build
/// in a few times that: past this, the plane builds or reads far more than
/// the view shows.
const FRAME_LIMIT: Duration = Duration::from_millis(25);

/// The cards built are the ones on screen, a few dozen of the plane's, and
/// every one of them is there.
fn assert_only_the_view_is_built(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    ws: &Entity<Workspace>,
) {
    type Key = (&'static str, usize);
    let (all, shown) = cx.update(|cx| {
        let state = ws.read(cx).trace_state();
        let plane = state.plane().unwrap();
        let shown = state.shown().unwrap();
        let id = |id: NodeId| usize::try_from(id.0).unwrap();
        // Each element the plane would build, by its id, and whether it is
        // one of the shown.
        let mut all: Vec<(Key, bool)> = Vec::new();
        for (at, frame) in plane.frames.iter().enumerate() {
            all.push((("trace-frame", frame.turn), shown.frames.contains(&at)));
        }
        for (at, node) in plane.nodes.iter().enumerate() {
            all.push((("trace-node", id(node.id)), shown.nodes.contains(&at)));
        }
        for (at, chip) in plane.waits.iter().enumerate() {
            all.push((("trace-wait", id(chip.ids[0])), shown.waits.contains(&at)));
        }
        for (at, chip) in plane.asides.iter().enumerate() {
            all.push((("trace-aside", id(chip.ids[0])), shown.asides.contains(&at)));
        }
        (all, shown)
    });
    let mut built = 0;
    for (key, on_screen) in &all {
        let there = has(cx, handle, *key);
        assert_eq!(there, *on_screen, "{key:?}: built only when shown");
        built += usize::from(there);
    }
    eprintln!(
        "{built} of {} elements built: {} frames, {} cards, {} waits, {} asides",
        all.len(),
        shown.frames.len(),
        shown.nodes.len(),
        shown.waits.len(),
        shown.asides.len()
    );
    assert!(
        built > 0 && built <= 80,
        "{built} of {} elements built",
        all.len()
    );
}

/// Forty turns of thirty nodes in a window 1440 px wide, all ended, each with a slow
/// hook aside its first row.
fn forty_turns(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<Workspace>) {
    let mut ws = None;
    let handle = open(cx, 1440., repo(), &mut ws);
    let ws = ws.unwrap();
    for turn in 0..40u32 {
        cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn(&format!("turn {turn}"), cx)));
        let mut events = vec![
            AgentEvent::HookRunning {
                label: Some(format!("hook {turn}")),
            },
            AgentEvent::HookRunning { label: None },
        ];
        for n in 1..=14u32 {
            let id = format!("t{turn}-{n}");
            events.push(request(n));
            events.push(answered(n, 1_000 + n, 20, 0, 100));
            events.push(read(&id, &format!("src/module_{n}.rs")));
            events.push(read_end(&id, 120));
        }
        events.push(request(15));
        events.push(text("Read them."));
        events.push(answered(15, 2_000, 30, 0, 100));
        events.extend(done(16_000, 300));
        cx.update(|cx| ws.update(cx, |ws, cx| ws.apply_events(events, cx)));
    }
    (handle, ws)
}

/// Forty turns of thirty nodes, all ended, the session idle: what a frame of
/// the plane costs as the reader pans it. What it measures is written to
/// stderr.
pub(crate) fn forty_turns_idle(mut cx: HeadlessAppContext) {
    let (handle, ws) = forty_turns(&mut cx);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    let frame = |cx: &mut HeadlessAppContext| {
        let began = Instant::now();
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        began.elapsed()
    };
    let first = frame(&mut cx);
    let mut worst = Duration::ZERO;
    let mut total = Duration::ZERO;
    for step in 0..10 {
        cx.update(|cx| {
            ws.update(cx, |ws, cx| {
                ws.pan_trace(0., if step < 5 { 400. } else { -400. }, cx);
            });
        });
        let spent = frame(&mut cx);
        worst = worst.max(spent);
        total += spent;
    }
    eprintln!(
        "40 turns idle on the Trace plane: first frame {first:?}, a pan's frame mean {:?}, worst {worst:?}",
        total / 10
    );
    assert_only_the_view_is_built(&mut cx, handle, &ws);
    assert!(
        total / 10 < FRAME_LIMIT,
        "a pan's frame of 40 turns takes {:?}",
        total / 10
    );
}

/// Forty turns of thirty nodes that ended, and a forty-first that runs: what
/// a tick of the window costs on the plane while the turn runs (the turns
/// that ended are read and laid out once, the running one at each tick).
/// What it measures is written to stderr.
pub(crate) fn a_running_turn_after_forty(mut cx: HeadlessAppContext) {
    let build = Instant::now();
    let (handle, ws) = forty_turns(&mut cx);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("and one more", cx)));
    let mut events = vec![request(1), answered(1, 1_000, 20, 0, 100)];
    events.push(read("live-a", "src/lib.rs"));
    events.push(read_end("live-a", 10));
    events.push(request(2));
    cx.update(|cx| ws.update(cx, |ws, cx| ws.apply_events(events, cx)));
    eprintln!("41 turns applied in {:?}", build.elapsed());
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    let nodes = cx.update(|cx| {
        ws.read(cx)
            .conversation
            .trace()
            .turns
            .iter()
            .map(|turn| {
                turn.nodes
                    .iter()
                    .filter(|node| node.inside.is_none())
                    .count()
            })
            .sum::<usize>()
    });
    assert!(nodes >= 1_200, "{nodes} nodes");
    let frame = |cx: &mut HeadlessAppContext| {
        let began = Instant::now();
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
        began.elapsed()
    };
    let first = frame(&mut cx);
    let mut worst = Duration::ZERO;
    let mut total = Duration::ZERO;
    for _ in 0..10 {
        // A tick of the window while the turn runs: its clock moves on.
        cx.update(|cx| ws.update(cx, |ws, _| ws.advance_clock(Duration::from_millis(80))));
        let spent = frame(&mut cx);
        worst = worst.max(spent);
        total += spent;
    }
    cx.update(|cx| assert!(ws.read(cx).conversation.running()));
    // What the plane reads at each tick (the running turn) against what it
    // would read without keeping the turns that ended (all of them).
    let (whole, one) = cx.update(|cx| {
        let conversation = &ws.read(cx).conversation;
        let began = Instant::now();
        let _ = conversation.trace();
        let whole = began.elapsed();
        let began = Instant::now();
        let _ = conversation.trace_turn(40);
        (whole, began.elapsed())
    });
    eprintln!("reading the whole trace: {whole:?}; the running turn alone: {one:?}");
    eprintln!(
        "{nodes} nodes in 41 turns, the last running: first frame {first:?}, a tick's frame mean {:?}, worst {worst:?}",
        total / 10
    );
    assert_only_the_view_is_built(&mut cx, handle, &ws);
    assert!(
        total / 10 < FRAME_LIMIT,
        "a tick of {nodes} nodes takes {:?}",
        total / 10
    );
}

/// Mid at the largest text size (`app-trace-mid-large`): the Mid board's
/// turn with the size in force before the window opens, every chip's word
/// whole.
pub(crate) fn mid_board_large(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    cx.update(|cx| {
        let look = lulu_app::theme::look(cx)
            .clone()
            .with_size(lulu_app::theme::TextSize::MAX);
        lulu_app::theme::apply(look, None, cx);
    });
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = shapes_session(&mut cx, 1440.);
    click(&mut cx, handle, "trace-zoom-out");
    click(&mut cx, handle, "trace-fit");
    press_ground(&mut cx, handle);
    assert_eq!(step_of(&mut cx, handle), "Mid");
    let run = node_of(&mut cx, &ws, call("c"));
    let chip = bounds_of(&mut cx, handle, card(run));
    assert!((chip.size.height.as_f32() - 34.).abs() < 0.5, "{chip:?}");
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-mid-large", dark),
    );
}

/// The text in the composer.
pub(crate) fn draft(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> String {
    cx.update(|cx| ws.read(cx).composer_text(cx))
}

/// A session of three turns that ended, half a message typed in the
/// composer (which has the keyboard), on the Trace view.
fn typed_session(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<Workspace>) {
    let mut ws = None;
    let handle = open(cx, 1440., repo(), &mut ws);
    let ws = ws.unwrap();
    for (prompt, beats) in [
        ("explain the turn reducer", short_turn()),
        ("run the shell card tests", calls_turn()),
        ("explain it again", short_turn()),
    ] {
        cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn(prompt, cx)));
        play(cx, handle, &ws, beats);
    }
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("half a mess", cx);
    })
    .unwrap();
    assert_eq!(
        draft(cx, &ws),
        "half a mess",
        "the composer has the keyboard"
    );
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    render(cx, handle);
    (handle, ws)
}

/// A press on anything of the plane (a control, a block at Far, a card)
/// gives the plane the keyboard, so its keys are the plane's and never land
/// in the composer: `enter` fits the turn chosen and sends nothing, `0` fits
/// and types nothing.
pub(crate) fn a_press_on_the_plane_takes_the_keys_from_the_composer(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let zoom = |cx: &mut HeadlessAppContext, ws: &Entity<Workspace>| {
        cx.update(|cx| ws.read(cx).trace_state().zoom())
    };
    let turns = |cx: &mut HeadlessAppContext, ws: &Entity<Workspace>| {
        cx.update(|cx| ws.read(cx).conversation.turn_count())
    };
    // The control, then a block at Far, then `enter`.
    let (handle, ws) = typed_session(&mut cx);
    click(&mut cx, handle, "trace-zoom-out");
    click(&mut cx, handle, "trace-zoom-out");
    assert_eq!(zoom(&mut cx, &ws), Zoom::Far);
    click(&mut cx, handle, ("trace-frame", 1usize));
    press_key(&mut cx, handle, "enter");
    assert_ne!(zoom(&mut cx, &ws), Zoom::Far, "enter fitted the turn");
    assert_eq!(draft(&mut cx, &ws), "half a mess", "nothing sent");
    assert_eq!(turns(&mut cx, &ws), 3, "no turn begun");

    // A card in a fresh window (no press on the plane yet), then `-` and
    // `0`.
    let (handle2, ws2) = typed_session(&mut cx);
    // A card with no step (a request): a click chooses it and opens its
    // page in the pane, the keyboard left on the plane.
    let card_id = cx.update(|cx| {
        let state = ws2.read(cx).trace_state();
        let (plane, shown) = (state.plane().unwrap(), state.shown().unwrap());
        let (pan, turns) = (state.pan().unwrap(), state.turns());
        shown
            .nodes
            .iter()
            .map(|at| &plane.nodes[*at])
            .find(|placed| {
                placed.rect.y + pan.y > 120. && turns[placed.turn].nodes[placed.node].step.is_none()
            })
            .expect("a card in view")
            .id
    });
    click(&mut cx, handle2, card(card_id));
    press_key(&mut cx, handle2, "-");
    assert_eq!(zoom(&mut cx, &ws2), Zoom::Mid, "the plane heard `-`");
    press_key(&mut cx, handle2, "0");
    assert_eq!(draft(&mut cx, &ws2), "half a mess", "nothing typed");

    // A control alone, then `=`.
    let (handle, ws) = typed_session(&mut cx);
    click(&mut cx, handle, "trace-zoom-out");
    press_key(&mut cx, handle, "=");
    assert_eq!(zoom(&mut cx, &ws), Zoom::Near, "the plane heard `=`");
    assert_eq!(draft(&mut cx, &ws), "half a mess");
}

// ── Reading a node ────────────────────────────────────────────────────

/// The step the pane shows, if it is on the Steps tab.
fn pane_step(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> Option<StepKey> {
    cx.update(|cx| ws.read(cx).pane_step())
}

fn chosen(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> Option<NodeId> {
    cx.update(|cx| ws.read(cx).trace_state().chosen())
}

fn caption_on(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> Option<Target> {
    cx.update(|cx| ws.read(cx).trace_state().caption())
}

fn request_node(n: u32) -> impl Fn(&TraceNode) -> bool {
    move |node| matches!(&node.kind, NodeKind::Request(facts) if facts.n == n)
}

fn prompt_node(node: &TraceNode) -> bool {
    matches!(node.kind, NodeKind::Prompt(_))
}

fn end_node(node: &TraceNode) -> bool {
    matches!(node.kind, NodeKind::End(_))
}

/// The pointer on `id`, resting there past the caption's wait.
fn rest_on(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, cx| window.hover(id, cx))
        .unwrap();
    for _ in 0..2 {
        cx.advance_clock(Duration::from_millis(200));
        cx.settle();
        render(cx, handle);
    }
}

/// Reading a node: a click on each kind opens what it opens (a call its
/// step with its facts, a request its page and its calls, the end the
/// turn's facts), the plane keeping the keyboard; `←→` from a page go to
/// the steps around it; the arrows walk the turn with the caption on the
/// node; `enter` opens it; `esc` closes the pane, clears the choice, then
/// goes back to the chat; the search finds nodes and goes from hit to hit,
/// its field taking every key; the caption shows after a rest and goes;
/// in a narrow window a click only chooses and shows the caption.
pub(crate) fn reading_a_node(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    // As tall as the turn, so every card it presses is in view.
    let (handle, ws) = fan_sized(&mut cx, 1440., 1080.);
    let zoom = |cx: &mut HeadlessAppContext, ws: &Entity<Workspace>| {
        cx.update(|cx| ws.read(cx).trace_state().zoom())
    };

    // A call: its step, with its facts over it; the plane keeps the keys.
    let run = node_of(&mut cx, &ws, call("c"));
    click(&mut cx, handle, card(run));
    assert_eq!(pane_step(&mut cx, &ws), Some(call_key(0, "c")));
    let facts = value_of(&mut cx, handle, "pane-facts");
    assert!(facts.contains("Waited on you: 3.1s, allowed"), "{facts}");
    assert!(facts.contains("Request: Request 1"), "{facts}");
    assert!(
        facts.contains("Started: 12:00:"),
        "the held clock's day: {facts}"
    );
    press_key(&mut cx, handle, "left");
    assert_eq!(
        chosen(&mut cx, &ws),
        Some(node_of(&mut cx, &ws, call("b"))),
        "the plane kept the keyboard"
    );

    // A request that wrote nothing: its page lists its calls, a row each,
    // and a row opens its call.
    let first = node_of(&mut cx, &ws, request_node(1));
    click(&mut cx, handle, card(first));
    assert_eq!(
        pane_step(&mut cx, &ws),
        Some(StepKey::Node { turn: 0, id: first })
    );
    assert!(has(&mut cx, handle, "pane-page"));
    let facts = value_of(&mut cx, handle, "pane-facts");
    assert!(facts.contains("Model: nemotron-3.5-lightning"), "{facts}");
    assert!(facts.contains("Cache read: 72%"), "{facts}");
    assert!(facts.contains("First token: 420ms"), "{facts}");
    assert!(!has(&mut cx, handle, "pane-find"), "no text: no search");
    // Its thought is its Thinking tab, searched as a text is; back on Reply
    // for the requests after it.
    click(&mut cx, handle, ("pane-view", 1usize));
    assert_eq!(value_of(&mut cx, handle, "pane-views"), "Thinking");
    assert!(has(&mut cx, handle, "pane-find"), "a thought: its search");
    click(&mut cx, handle, ("pane-view", 0usize));
    assert_eq!(value_of(&mut cx, handle, "pane-views"), "Reply");
    // `→` goes to its first call: the thought is no stop of its own.
    click(&mut cx, handle, "pane-next");
    assert_eq!(pane_step(&mut cx, &ws), Some(call_key(0, "a")));
    click(&mut cx, handle, "pane-previous");
    assert_eq!(one_selection(&mut cx, &ws).node, first);
    assert_eq!(
        label_of(&mut cx, handle, ("pane-call", 2usize)),
        "Run: rg -n 'leave out' docs"
    );
    click(&mut cx, handle, ("pane-call", 2usize));
    assert_eq!(pane_step(&mut cx, &ws), Some(call_key(0, "c")));

    // A request that answered: its reply, searched as a step is; `←` goes
    // to the step before it, the run.
    let second = node_of(&mut cx, &ws, request_node(2));
    click(&mut cx, handle, card(second));
    assert!(has(&mut cx, handle, "pane-find"), "a text: its search");
    assert!(has(&mut cx, handle, ("pane-row", 0usize)));
    click(&mut cx, handle, "pane-previous");
    assert_eq!(pane_step(&mut cx, &ws), Some(call_key(0, "c")));

    // The end: the turn's facts and where its time went.
    let end = node_of(&mut cx, &ws, end_node);
    click(&mut cx, handle, card(end));
    assert_eq!(pane_step(&mut cx, &ws), Some(StepKey::Turn(0)));
    let facts = value_of(&mut cx, handle, "pane-facts");
    assert!(
        facts.contains("Requests: 2") && facts.contains("Calls: 3"),
        "{facts}"
    );
    assert!(has(&mut cx, handle, "pane-shares"));

    // The keys: from your message down the spine, into the fan's middle,
    // along it, on down; the caption is on the node the keys are on.
    let you = node_of(&mut cx, &ws, |node| matches!(node.kind, NodeKind::You));
    click(&mut cx, handle, card(you));
    let (a, b) = (
        node_of(&mut cx, &ws, call("a")),
        node_of(&mut cx, &ws, call("b")),
    );
    let sent = node_of(&mut cx, &ws, prompt_node);
    for (key, to) in [
        ("down", sent),
        ("down", first),
        ("down", b),
        ("right", run),
        ("left", b),
        ("left", a),
        ("down", second),
        ("down", end),
        ("up", second),
    ] {
        press_key(&mut cx, handle, key);
        assert_eq!(chosen(&mut cx, &ws), Some(to), "{key}");
        assert_eq!(caption_on(&mut cx, &ws), Some(Target::Node(to)), "{key}");
    }
    assert!(has(&mut cx, handle, "trace-caption"));
    press_key(&mut cx, handle, "enter");
    assert_eq!(
        pane_step(&mut cx, &ws),
        Some(StepKey::Node {
            turn: 0,
            id: second
        })
    );
    assert_eq!(caption_on(&mut cx, &ws), None, "opening puts it away");

    // esc: the pane, then the choice, then the chat.
    press_key(&mut cx, handle, "escape");
    cx.update(|cx| assert!(!ws.read(cx).pane_open(), "the pane closed"));
    assert_eq!(chosen(&mut cx, &ws), Some(second), "the choice stays");
    press_key(&mut cx, handle, "escape");
    assert_eq!(chosen(&mut cx, &ws), None, "the choice cleared");
    cx.update(|cx| assert_eq!(ws.read(cx).view(), View::Trace));
    press_key(&mut cx, handle, "escape");
    cx.update(|cx| assert_eq!(ws.read(cx).view(), View::Chat, "back to the chat"));
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    render(&mut cx, handle);

    // The search: hits by title and type, one after the other.
    press_ground(&mut cx, handle);
    press_key(&mut cx, handle, "/");
    press_key(&mut cx, handle, "=");
    assert_eq!(zoom(&mut cx, &ws), Zoom::Near, "the field takes the key");
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.search_trace_for("leave out", window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    // Your message says it, the search says it in its title, the run in
    // its command.
    for (place, hit) in [
        ("1 of 3", you),
        ("2 of 3", b),
        ("3 of 3", run),
        ("1 of 3", you),
    ] {
        assert_eq!(value_of(&mut cx, handle, "trace-find-place"), place);
        assert_eq!(chosen(&mut cx, &ws), Some(hit), "{place}");
        cx.update_window(handle.into(), |_, window, cx| {
            ws.update(cx, |ws, cx| ws.next_trace_hit(window, cx));
        })
        .unwrap();
        render(&mut cx, handle);
    }
    press_key(&mut cx, handle, "escape");
    assert_eq!(value_of(&mut cx, handle, "trace-find"), "", "cleared");
    press_key(&mut cx, handle, "-");
    assert_eq!(zoom(&mut cx, &ws), Zoom::Mid, "the plane has the keys back");
    press_key(&mut cx, handle, "=");

    // The caption: after a rest on a card, and gone once the pointer
    // leaves or the plane pans.
    press_ground(&mut cx, handle);
    rest_on(&mut cx, handle, card(a));
    assert_eq!(caption_on(&mut cx, &ws), Some(Target::Node(a)));
    assert_eq!(
        label_of(&mut cx, handle, "trace-caption"),
        "Read: clients/cli/src/tui/shell.rs"
    );
    let caption = bounds_of(&mut cx, handle, "trace-caption");
    let read = bounds_of(&mut cx, handle, card(a));
    assert!(
        caption.left() >= read.right()
            || caption.right() <= read.left()
            || caption.top() >= read.bottom(),
        "beside or under its card: {caption:?} {read:?}"
    );
    cx.update(|cx| ws.update(cx, |ws, cx| ws.pan_trace(0., 10., cx)));
    render(&mut cx, handle);
    assert_eq!(caption_on(&mut cx, &ws), None, "a pan puts it away");

    // A narrow window: a click chooses and shows the caption; a double
    // click opens the pane in the plane's place, with the keyboard; its
    // esc gives the keys back to the plane.
    let mut cx2 = cx;
    let (narrow, ws2) = fan_sized(&mut cx2, 1100., 1000.);
    let run = node_of(&mut cx2, &ws2, call("c"));
    click(&mut cx2, narrow, card(run));
    cx2.update(|cx| assert!(!ws2.read(cx).pane_open()));
    assert_eq!(caption_on(&mut cx2, &ws2), Some(Target::Node(run)));
    cx2.update_window(narrow.into(), |_, window, cx| {
        window.double_click(card(run), cx);
    })
    .unwrap();
    render(&mut cx2, narrow);
    cx2.update(|cx| assert!(ws2.read(cx).pane_open()));
    press_key(&mut cx2, narrow, "escape");
    cx2.update(|cx| assert!(!ws2.read(cx).pane_open(), "esc in the pane closed it"));
    press_key(&mut cx2, narrow, "-");
    cx2.update(|cx| {
        assert_eq!(
            ws2.read(cx).trace_state().zoom(),
            Zoom::Mid,
            "the keyboard went back to the plane"
        );
    });
}

/// A call chosen at full width, the pane open beside the plane on its
/// step with its facts over it.
pub(crate) fn call_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = fan_session(&mut cx, 1440.);
    let run = node_of(&mut cx, &ws, call("c"));
    click(&mut cx, handle, card(run));
    assert!(has(&mut cx, handle, "pane-facts"));
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-call", dark),
    );
}

/// The first frame's title is clear of the controls over the plane: the
/// placement keeps a turn's top in view while its newest card fits.
fn first_title_clear(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    let controls = bounds_of(cx, handle, "trace-zoom");
    let first = bounds_of(cx, handle, ("trace-frame", 0usize));
    assert!(first.top() >= controls.bottom(), "{first:?} {controls:?}");
}

/// A request chosen: its page, its facts and the calls its reply made.
pub(crate) fn request_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = fan_sized(&mut cx, 1440., 1080.);
    let first = node_of(&mut cx, &ws, request_node(1));
    click(&mut cx, handle, card(first));
    assert!(has(&mut cx, handle, ("pane-call", 2usize)));
    first_title_clear(&mut cx, handle);
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-request", dark),
    );
}

/// The end chosen: the turn's facts and where its time went.
pub(crate) fn end_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = fan_session(&mut cx, 1440.);
    let end = node_of(&mut cx, &ws, end_node);
    click(&mut cx, handle, card(end));
    assert!(has(&mut cx, handle, "pane-shares"));
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-end", dark),
    );
}

/// The caption after a rest on a request, and on a call, at Near.
pub(crate) fn caption_boards(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = fan_session(&mut cx, 1440.);
    let first = node_of(&mut cx, &ws, request_node(1));
    rest_on(&mut cx, handle, card(first));
    assert_eq!(caption_on(&mut cx, &ws), Some(Target::Node(first)));
    let facts = value_of(&mut cx, handle, "trace-caption");
    assert_eq!(
        facts,
        "Took: 1.9s · Tokens: 12k → 96 · Cache read: 72% · Thought: 1.5s"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-caption-request", dark),
    );
    let run = node_of(&mut cx, &ws, call("c"));
    rest_on(&mut cx, handle, card(run));
    assert_eq!(caption_on(&mut cx, &ws), Some(Target::Node(run)));
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-caption-call", dark),
    );
}

/// The caption on a chip at Mid.
pub(crate) fn caption_mid_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = shapes_session(&mut cx, 1440.);
    click(&mut cx, handle, "trace-zoom-out");
    click(&mut cx, handle, "trace-fit");
    press_ground(&mut cx, handle);
    let fold = node_of(&mut cx, &ws, |node| {
        matches!(node.kind, NodeKind::Fold { .. })
    });
    rest_on(&mut cx, handle, card(fold));
    assert_eq!(caption_on(&mut cx, &ws), Some(Target::Node(fold)));
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-caption-mid", dark),
    );
}

/// Asides, the caption's wait, search at Far, a page whose node is gone and
/// the pane's keys in a narrow window:
/// - a hook aside its row is chosen by a click (its page opens), shows its
///   caption, and the arrows go onto it and off it along its row;
/// - a pointer that leaves a node before the caption's wait is over shows
///   none;
/// - at Far a search hit marks its turn, brings that block into view and
///   shows the turn's caption;
/// - a page whose node is gone says so, with nothing to search or copy;
/// - in a narrow window a double click gives the pane the keyboard.
pub(crate) fn asides_far_search_and_gone(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, ws) = trace_of(
        &mut cx,
        1440.,
        "make the card, the sheet and the docs agree",
        crowded_turn(),
    );
    let hook = node_of(&mut cx, &ws, |node| matches!(node.kind, NodeKind::Hook));
    let fold = node_of(&mut cx, &ws, |node| {
        matches!(node.kind, NodeKind::Fold { .. })
    });
    let aside = ("trace-aside", usize::try_from(hook.0).unwrap());
    click(&mut cx, handle, aside);
    assert_eq!(chosen(&mut cx, &ws), Some(hook));
    assert_eq!(
        pane_step(&mut cx, &ws),
        Some(StepKey::Node { turn: 0, id: hook })
    );
    assert_eq!(selected(&mut cx, handle, aside), Some(true));
    // Still chosen after the trace is read again.
    cx.update(|cx| ws.update(cx, |ws, cx| ws.pan_trace(0., 1., cx)));
    render(&mut cx, handle);
    assert_eq!(chosen(&mut cx, &ws), Some(hook), "an aside stays chosen");
    press_key(&mut cx, handle, "left");
    assert_eq!(chosen(&mut cx, &ws), Some(fold), "off it, along its row");
    press_key(&mut cx, handle, "right");
    assert_eq!(chosen(&mut cx, &ws), Some(hook), "onto it");
    assert_eq!(caption_on(&mut cx, &ws), Some(Target::Node(hook)));
    assert!(
        has(&mut cx, handle, "trace-caption"),
        "an aside's caption draws"
    );
    press_key(&mut cx, handle, "escape");
    press_key(&mut cx, handle, "escape");
    assert_eq!(chosen(&mut cx, &ws), None);

    // A pointer that leaves before the wait is over: no caption.
    let first = node_of(&mut cx, &ws, request_node(1));
    cx.update_window(handle.into(), |_, window, cx| window.hover(card(first), cx))
        .unwrap();
    cx.advance_clock(Duration::from_millis(200));
    cx.settle();
    render(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        window.hover("trace-zoom-step", cx);
    })
    .unwrap();
    cx.advance_clock(Duration::from_millis(400));
    cx.settle();
    render(&mut cx, handle);
    assert_eq!(
        caption_on(&mut cx, &ws),
        None,
        "left before the wait was over"
    );

    // Search at Far: the hit's turn marked, in view, with the turn's caption.
    press_ground(&mut cx, handle);
    press_key(&mut cx, handle, "-");
    press_key(&mut cx, handle, "-");
    cx.update(|cx| assert_eq!(ws.read(cx).trace_state().zoom(), Zoom::Far));
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.search_trace_for("redact-paths", window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(chosen(&mut cx, &ws), Some(hook));
    cx.update(|cx| assert_eq!(ws.read(cx).trace_state().marked_turn(), Some(0)));
    assert_eq!(caption_on(&mut cx, &ws), Some(Target::Turn(0)));
    assert!(has(&mut cx, handle, "trace-caption"));
    let (block, plane) = (
        bounds_of(&mut cx, handle, ("trace-frame", 0usize)),
        bounds_of(&mut cx, handle, "trace-plane"),
    );
    assert!(block.top() >= plane.top() && block.bottom() <= plane.bottom());

    // A page whose node is gone: its empty state, nothing to search or copy.
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_step(call_key(0, "r0"), window, cx);
            ws.open_step(
                StepKey::Node {
                    turn: 0,
                    id: NodeId(u64::MAX),
                },
                window,
                cx,
            );
        });
    })
    .unwrap();
    render(&mut cx, handle);
    assert!(has(&mut cx, handle, "pane-empty"));
    assert!(!has(&mut cx, handle, "pane-find"), "nothing to search");
    press_key(&mut cx, handle, "y");
    assert!(!has(&mut cx, handle, "pane-notice"), "nothing copied");

    // A narrow window: a double click gives the pane the keyboard (`y`
    // copies the step and says so).
    let mut cx2 = cx;
    let (narrow, ws2) = fan_sized(&mut cx2, 1100., 1000.);
    let run = node_of(&mut cx2, &ws2, call("c"));
    cx2.update_window(narrow.into(), |_, window, cx| {
        window.double_click(card(run), cx);
    })
    .unwrap();
    render(&mut cx2, narrow);
    cx2.update(|cx| assert!(ws2.read(cx).pane_open()));
    press_key(&mut cx2, narrow, "y");
    assert!(
        has(&mut cx2, narrow, "pane-notice"),
        "the pane has the keys"
    );
}

// ── One walk, one selection ───────────────────────────────────────────

/// The stop the pane holds (shown or not), as the trace's walk has it.
fn pane_stop(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> Stop {
    cx.update(|cx| {
        let ws = ws.read(cx);
        let key = ws.pane_shown().expect("a stop in the pane");
        ws.conversation
            .trace()
            .walk()
            .into_iter()
            .find(|stop| StepKey::of_stop(stop) == key)
            .expect("the pane's stop is a stop of the walk")
    })
}

/// The pane's stop and the plane's choice are one: the node chosen is the
/// card drawn for the stop, and the stop chosen is it. The stop, for more.
fn one_selection(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>) -> Stop {
    let stop = pane_stop(cx, ws);
    cx.update(|cx| {
        let state = ws.read(cx).trace_state();
        assert_eq!(state.chosen(), Some(stop.drawn_as), "{stop:?}");
        assert_eq!(state.stop(), Some(stop.node), "{stop:?}");
    });
    stop
}

/// The place the pane's rule says.
fn place(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) -> String {
    value_of(cx, handle, "pane-head")
}

/// The card of `id` is whole in the plane.
fn in_view(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>, id: NodeId) -> bool {
    let (card, plane) = (
        bounds_of(cx, handle, card(id)),
        bounds_of(cx, handle, "trace-plane"),
    );
    card.top() >= plane.top()
        && card.bottom() <= plane.bottom()
        && card.left() >= plane.left()
        && card.right() <= plane.right()
}

/// One walk, one selection (`app.md` §14, §16): a press on a card, the
/// pane's previous and next, the plane's arrows with the pane open beside
/// and with it closed, `enter`, a search hit and a step opened from the
/// conversation all leave the pane's stop and the plane's choice the same;
/// previous then next comes back; a wait is a stop, a thought rides in its
/// request and is none; the buttons
/// are inert only at the ends; the walk crosses turns, a saved one's two
/// nodes counted, the rail following; Chat and Trace keep the stop.
pub(crate) fn one_walk_one_selection(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, ws) = fan_sized(&mut cx, 1440., 1080.);
    let (you, first, second, end) = (
        node_of(&mut cx, &ws, |node| matches!(node.kind, NodeKind::You)),
        node_of(&mut cx, &ws, request_node(1)),
        node_of(&mut cx, &ws, request_node(2)),
        node_of(&mut cx, &ws, end_node),
    );
    let sent = node_of(&mut cx, &ws, prompt_node);
    let (b, run) = (
        node_of(&mut cx, &ws, call("b")),
        node_of(&mut cx, &ws, call("c")),
    );
    let wait = node_of(&mut cx, &ws, |node| {
        matches!(node.kind, NodeKind::Waiting { .. })
    });

    // A press: the run, the seventh of nine (what the first request was
    // sent is a stop before it; its thought rides in it, no stop).
    click(&mut cx, handle, card(run));
    assert_eq!(value_of(&mut cx, handle, "tab-steps"), "9", "the stops");
    assert_eq!(one_selection(&mut cx, &ws).node, run);
    assert_eq!(place(&mut cx, handle), "7 of 9 · turn 1");
    // Previous: the wait on it, a stop with a page of its own.
    click(&mut cx, handle, "pane-previous");
    let stop = one_selection(&mut cx, &ws);
    assert_eq!(stop.node, wait);
    assert_eq!(
        pane_step(&mut cx, &ws),
        Some(StepKey::Node { turn: 0, id: wait })
    );
    assert_eq!(place(&mut cx, handle), "6 of 9 · turn 1");
    assert_eq!(
        label_of(&mut cx, handle, ("pane-call", 0usize)),
        "Run: rg -n 'leave out' docs",
        "the call it held"
    );
    // Next comes back.
    click(&mut cx, handle, "pane-next");
    assert_eq!(one_selection(&mut cx, &ws).node, run);
    // Back to the request, past the calls: its card is chosen, with no
    // caption, and nothing stands between it and its first call.
    for _ in 0..4 {
        click(&mut cx, handle, "pane-previous");
        one_selection(&mut cx, &ws);
    }
    let stop = one_selection(&mut cx, &ws);
    assert_eq!((stop.node, stop.drawn_as), (first, first));
    assert_eq!(caption_on(&mut cx, &ws), None);
    assert_eq!(place(&mut cx, handle), "3 of 9 · turn 1");
    // What it was sent, a page of its own before it.
    click(&mut cx, handle, "pane-previous");
    assert_eq!(one_selection(&mut cx, &ws).node, sent);
    assert_eq!(place(&mut cx, handle), "2 of 9 · turn 1");
    // The first stop: previous is inert there.
    click(&mut cx, handle, "pane-previous");
    assert_eq!(one_selection(&mut cx, &ws).node, you);
    assert_eq!(place(&mut cx, handle), "1 of 9 · turn 1");
    click(&mut cx, handle, "pane-previous");
    assert_eq!(
        one_selection(&mut cx, &ws).node,
        you,
        "nothing before the first"
    );
    // And the last: next is inert there.
    click(&mut cx, handle, card(end));
    assert_eq!(place(&mut cx, handle), "9 of 9 · turn 1");
    click(&mut cx, handle, "pane-next");
    assert_eq!(
        one_selection(&mut cx, &ws).node,
        end,
        "nothing after the last"
    );

    // The plane's arrows with the pane open beside: the pane follows at
    // once; `↑` from the run goes onto its wait.
    click(&mut cx, handle, card(you));
    for (key, to) in [
        ("down", sent),
        ("down", first),
        ("down", b),
        ("right", run),
        ("up", wait),
    ] {
        press_key(&mut cx, handle, key);
        assert_eq!(one_selection(&mut cx, &ws).node, to, "{key}");
        cx.update(|cx| assert!(ws.read(cx).pane_open(), "{key}"));
    }
    press_key(&mut cx, handle, "down");
    assert_eq!(one_selection(&mut cx, &ws).node, run, "back onto its card");
    // The pane closed: the arrows only choose, and `enter` opens.
    press_key(&mut cx, handle, "escape");
    cx.update(|cx| assert!(!ws.read(cx).pane_open()));
    press_key(&mut cx, handle, "down");
    assert_eq!(one_selection(&mut cx, &ws).node, second);
    cx.update(|cx| assert!(!ws.read(cx).pane_open(), "the arrows only chose"));
    press_key(&mut cx, handle, "enter");
    cx.update(|cx| assert!(ws.read(cx).pane_open()));
    assert_eq!(
        pane_step(&mut cx, &ws),
        Some(StepKey::Node {
            turn: 0,
            id: second
        })
    );
    one_selection(&mut cx, &ws);
    // A search hit, the pane open: chosen and shown.
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.search_trace_for("leave out", window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(one_selection(&mut cx, &ws).node, you, "the first hit");

    // Turns: a saved one, then two this launch ran; the walk crosses them,
    // and the timeline marks the turn walked to.
    let mut cx2 = cx;
    let (handle, ws) = sessions_of(
        &mut cx2,
        vec![
            ("explain the turn reducer", short_turn()),
            ("run the shell card tests", calls_turn()),
        ],
    );
    let walk = cx2.update(|cx| ws.read(cx).conversation.trace().walk());
    assert_eq!(walk.len(), 12, "{walk:#?}");
    let answer = walk[1].clone();
    cx2.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_step(StepKey::of_stop(&answer), window, cx);
        });
    })
    .unwrap();
    render(&mut cx2, handle);
    assert_eq!(
        value_of(&mut cx2, handle, "tab-steps"),
        "12",
        "a saved turn's two nodes count"
    );
    assert_eq!(one_selection(&mut cx2, &ws), answer);
    assert_eq!(place(&mut cx2, handle), "2 of 12 · turn 1");
    click(&mut cx2, handle, "pane-next");
    let stop = one_selection(&mut cx2, &ws);
    assert_eq!(stop, walk[2], "on into the next turn");
    assert_eq!(place(&mut cx2, handle), "3 of 12 · turn 2");
    render(&mut cx2, handle);
    assert_eq!(
        selected(&mut cx2, handle, ("timeline-turn", 1usize)),
        Some(true)
    );
    click(&mut cx2, handle, "pane-previous");
    assert_eq!(one_selection(&mut cx2, &ws), answer, "and back");

    // A step opened from the conversation, then the Trace view: the stop
    // chosen and in view; back on the chat, the step is kept.
    cx2.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Chat, cx)));
    render(&mut cx2, handle);
    cx2.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_step(call_key(2, "a"), window, cx);
        });
    })
    .unwrap();
    render(&mut cx2, handle);
    let read = one_selection(&mut cx2, &ws);
    cx2.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    render(&mut cx2, handle);
    assert_eq!(one_selection(&mut cx2, &ws), read);
    assert!(
        in_view(&mut cx2, handle, read.drawn_as),
        "brought into view"
    );
    cx2.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Chat, cx)));
    render(&mut cx2, handle);
    assert_eq!(pane_step(&mut cx2, &ws), Some(call_key(2, "a")));
}

/// A model's id with no space in it, as local engines name their models.
const LONG_ID: &str = "mlx-community/Qwen3-30B-A3B-4bit";
/// A model's name in a script that runs on with no space, one long word.
const RUN_ON: &str = "日本語のとても長いモデルの名前はここで折り返さなければならない";

/// A turn of two requests to two models, a long id and a run-on name, the
/// first with a thought and a read: what the facts block is tried on.
fn long_names_turn() -> Vec<Beat> {
    let start = |n: u32, model: &str| AgentEvent::RequestStart {
        n,
        model: model.to_string(),
        sent: sent(),
    };
    vec![
        Beat::Events(vec![start(1, LONG_ID)]),
        wait(400),
        Beat::Events(vec![thought("The card first.")]),
        wait(1_500),
        Beat::Events(vec![called(1, 12_400, 96, 9_000, 420)]),
        Beat::Events(vec![read("a", "clients/cli/src/tui/shell.rs")]),
        wait(30),
        Beat::Events(vec![read_end("a", 212)]),
        Beat::Events(vec![start(2, RUN_ON)]),
        wait(900),
        Beat::Events(vec![text("It is in tui/shell.rs.")]),
        Beat::Events(vec![answered(2, 13_100, 148, 12_000, 380)]),
        Beat::Events(done(25_500, 244)),
    ]
}

/// The facts block never breaks a word that fits, and never leaves the
/// pane: at a 320 px pane at the largest text size and a 760 px one at the
/// smallest, on the pages of a request to a model with a long id and of one
/// to a model whose name runs on with no space, every value's box ends
/// inside the pane, and a value whose widest word is wider than its box
/// takes the row to its end (the word is wider than the row, and breaks by
/// character); two short facts share a row only in the wide pane.
pub(crate) fn the_facts_never_break_a_word(mut cx: HeadlessAppContext) {
    for (size, width) in [
        (lulu_app::theme::TextSize::MAX, 320.),
        (lulu_app::theme::TextSize::MIN, 760.),
    ] {
        cx.update(|cx| {
            let look = lulu_app::theme::look(cx).clone().with_size(size);
            lulu_app::theme::apply(look, None, cx);
        });
        let (handle, ws) = trace_of(&mut cx, 1440., "which model is it?", long_names_turn());
        cx.update(|cx| ws.update(cx, |ws, cx| ws.set_pane_width(width, cx)));
        for n in [1, 2] {
            let request = node_of(&mut cx, &ws, request_node(n));
            // As a click on its card does, wherever the card is: at the
            // largest size the second is under the plane's foot.
            cx.update_window(handle.into(), |_, window, cx| {
                ws.update(cx, |ws, cx| ws.press_node(request, 1, window, cx));
            })
            .unwrap();
            render(&mut cx, handle);
            let (pane, facts) = (
                bounds_of(&mut cx, handle, "pane"),
                bounds_of(&mut cx, handle, "pane-facts"),
            );
            // Where a value's row ends: the block less its padding.
            let row_end = facts.right().as_f32() - 16.;
            let mut rows = Vec::new();
            let mut model = None;
            for at in 0usize.. {
                let id = ("pane-fact-value", at);
                if !has(&mut cx, handle, id) {
                    break;
                }
                let value = label_of(&mut cx, handle, id);
                let bounds = bounds_of(&mut cx, handle, id);
                let widest = cx
                    .update_window(handle.into(), |_, window, cx| {
                        let t = *lulu_app::theme::tokens(cx);
                        value
                            .split_whitespace()
                            .map(|word| {
                                lulu_app::theme::text_width(
                                    word,
                                    lulu_app::theme::Slot::Meta,
                                    &t,
                                    window,
                                    cx,
                                )
                            })
                            .fold(0., f32::max)
                    })
                    .unwrap();
                let (left, right) = (bounds.left().as_f32(), bounds.right().as_f32());
                assert!(
                    right <= pane.right().as_f32() + 0.5,
                    "{value:?} at {width} px ends past the pane: {right} > {:?}",
                    pane.right()
                );
                assert!(
                    right - left + 0.5 >= widest || right >= row_end - 9.,
                    "{value:?} at {width} px: a word {widest} wide that fits the row, in a box {}",
                    right - left
                );
                if value == LONG_ID || value == RUN_ON {
                    model = Some((widest, right - left));
                }
                rows.push(bounds.top());
            }
            let (word, boxed) = model.expect("the model's fact");
            if width < 400. {
                assert!(
                    word > boxed,
                    "the model's name is wider than the row at 320 px, and breaks"
                );
            } else {
                assert!(word <= boxed + 0.5, "whole at 760 px");
            }
            assert!(rows.len() >= 9, "the request's facts: {rows:?}");
            let shared = rows.windows(2).any(|pair| pair[0] == pair[1]);
            assert_eq!(
                shared,
                width > 400.,
                "two to a row only with room: {rows:?}"
            );
        }
    }
}

/// Walk: the pane on the first request's page after walking there with
/// next from your message, through the Prompt node of what it was sent,
/// the request's card chosen on the plane.
pub(crate) fn walk_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = fan_sized(&mut cx, 1440., 1080.);
    let you = node_of(&mut cx, &ws, |node| matches!(node.kind, NodeKind::You));
    let sent = node_of(&mut cx, &ws, prompt_node);
    let first = node_of(&mut cx, &ws, request_node(1));
    click(&mut cx, handle, card(you));
    click(&mut cx, handle, "pane-next");
    assert_eq!(
        one_selection(&mut cx, &ws).node,
        sent,
        "what it was sent first"
    );
    assert!(has(&mut cx, handle, "pane-views"), "the Prompt node's page");
    click(&mut cx, handle, "pane-next");
    assert_eq!(one_selection(&mut cx, &ws).node, first);
    assert_eq!(selected(&mut cx, handle, card(first)), Some(true));
    first_title_clear(&mut cx, handle);
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-walk", dark),
    );
}

/// A request that thought: its card marked (`sparkles` and how long it
/// thought), no card for the thought under it, its page on the Thinking tab
/// with the thought whole.
pub(crate) fn thought_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = fan_session(&mut cx, 1440.);
    let first = node_of(&mut cx, &ws, request_node(1));
    assert!(has(&mut cx, handle, "trace-thought"), "its card's mark");
    click(&mut cx, handle, card(first));
    assert_eq!(label_of(&mut cx, handle, ("pane-view", 1usize)), "Thinking");
    click(&mut cx, handle, ("pane-view", 1usize));
    assert_eq!(value_of(&mut cx, handle, "pane-views"), "Thinking");
    assert_eq!(one_selection(&mut cx, &ws).node, first, "still the request");
    assert!(has(&mut cx, handle, ("pane-row", 0usize)), "the thought");
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-thought", dark),
    );
}

/// The facts block in a 320 px pane at the largest text size: a request's
/// facts one to a row, its model's long id broken where it must be, inside
/// the pane.
pub(crate) fn facts_narrow_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    cx.update(|cx| {
        let look = lulu_app::theme::look(cx)
            .clone()
            .with_size(lulu_app::theme::TextSize::MAX);
        lulu_app::theme::apply(look, None, cx);
    });
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = trace_of(&mut cx, 1440., "which model is it?", long_names_turn());
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_pane_width(320., cx)));
    let first = node_of(&mut cx, &ws, request_node(1));
    click(&mut cx, handle, card(first));
    assert!(has(&mut cx, handle, "pane-facts"));
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-facts-narrow", dark),
    );
}

// ── What a request was sent ───────────────────────────────────────────

/// The second turn's request: sent another model's system prompt and one
/// tool fewer (no web search), the context as before.
fn updated_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request_sent(
            1,
            sent_on(
                "nemotron-3.5-lightning (local, 30B)",
                &TOOLS[..4],
                "2026-11-06",
            ),
        )]),
        wait(900),
        Beat::Events(vec![text("The trace reads the same events as the turn.")]),
        wait(700),
        Beat::Events(vec![answered(1, 10_400, 88, 9_600, 420)]),
        Beat::Events(done(10_400, 88)),
    ]
}

/// A session of two turns this launch ran: a short one, then one whose
/// request was sent another system prompt and tool set.
fn prompt_session(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<Workspace>) {
    let mut ws = None;
    let handle = open(cx, 1440., repo(), &mut ws);
    let ws = ws.unwrap();
    for (prompt, beats) in [
        ("explain the turn reducer", short_turn()),
        ("and the trace?", updated_turn()),
    ] {
        cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn(prompt, cx)));
        play(cx, handle, &ws, beats);
    }
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    render(cx, handle);
    (handle, ws)
}

/// Open node `id` of turn `turn` (from 0) in the pane, as a row of the
/// conversation or of a page does.
fn open_node(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    ws: &Entity<Workspace>,
    turn: usize,
    id: NodeId,
) {
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_step(StepKey::Node { turn, id }, window, cx);
        });
    })
    .unwrap();
    render(cx, handle);
}

/// The id of the Prompt node of turn `turn` (from 0).
fn prompt_of(cx: &mut HeadlessAppContext, ws: &Entity<Workspace>, turn: usize) -> NodeId {
    cx.update(|cx| {
        let trace = ws.read(cx).conversation.trace();
        trace.turns[turn]
            .nodes
            .iter()
            .find(|node| prompt_node(node))
            .expect("a Prompt node")
            .id
    })
}

/// The initial Prompt node chosen: its card on the spine between your
/// message and the request, its page on the system prompt whole (the first
/// has nothing to compare with, so no Diff).
pub(crate) fn prompt_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = trace_of(&mut cx, 1440., "explain the turn reducer", short_turn());
    let sent = node_of(&mut cx, &ws, prompt_node);
    assert_eq!(
        label_of(&mut cx, handle, card(sent)),
        "Prompt: Initial system prompt"
    );
    click(&mut cx, handle, card(sent));
    assert_eq!(value_of(&mut cx, handle, "pane-views"), "System prompt");
    assert_eq!(
        label_of(&mut cx, handle, ("pane-view", 0usize)),
        "System prompt"
    );
    assert_eq!(selected(&mut cx, handle, ("pane-view", 0usize)), Some(true));
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-prompt", dark),
    );
}

/// A later turn's Prompt node chosen, `System prompt and tools updated`,
/// the pane on its Diff: the model's line changed, the web search gone.
pub(crate) fn prompt_diff_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = prompt_session(&mut cx);
    let sent = prompt_of(&mut cx, &ws, 1);
    assert_eq!(
        label_of(&mut cx, handle, card(sent)),
        "Prompt: System prompt and tools updated"
    );
    click(&mut cx, handle, card(sent));
    assert_eq!(value_of(&mut cx, handle, "pane-views"), "Diff");
    assert!(has(&mut cx, handle, "pane-diff"));
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-prompt-diff", dark),
    );
}

/// The same node on its Tools view: each tool, its description and its
/// schema.
pub(crate) fn prompt_tools_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = prompt_session(&mut cx);
    let sent = prompt_of(&mut cx, &ws, 1);
    click(&mut cx, handle, card(sent));
    click(&mut cx, handle, ("pane-view", 2usize));
    assert_eq!(value_of(&mut cx, handle, "pane-views"), "Tools");
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-prompt-tools", dark),
    );
    // Each tool folded to its name and the first line of its description;
    // a press opens it, and the search opens the tool a match is in.
    let rows: Vec<String> = cx.update(|cx| {
        ws.read(cx)
            .pane_lines()
            .iter()
            .map(|row| row.text.clone())
            .collect()
    });
    let edit = rows.iter().position(|row| row == "edit").expect("edit");
    let expanded = |cx: &mut HeadlessAppContext, row: usize| {
        cx.update_window(handle.into(), |_, window, _| {
            window
                .try_find(("pane-row", row))
                .and_then(|found| found.expanded())
        })
        .unwrap()
    };
    assert_eq!(expanded(&mut cx, 0), Some(false), "read, folded");
    assert_eq!(expanded(&mut cx, edit), Some(false));
    click(&mut cx, handle, ("pane-row", 0usize));
    assert_eq!(expanded(&mut cx, 0), Some(true), "opened by a press");
    assert_eq!(label_of(&mut cx, handle, ("pane-row", 1usize)), rows[1]);
    click(&mut cx, handle, "pane-find");
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("replacing", cx);
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert_eq!(
        expanded(&mut cx, edit),
        Some(true),
        "a match is never hidden"
    );
    // Every tool open, the view is taller than its box: the wheel scrolls
    // it inside the box.
    press_key(&mut cx, handle, "escape");
    for name in ["edit", "bash", "text_search"] {
        let at = rows.iter().position(|row| row == name).expect("a tool");
        click(&mut cx, handle, ("pane-row", at));
    }
    let body = bounds_of(&mut cx, handle, "pane-body");
    let inner = bounds_of(&mut cx, handle, "pane-content");
    assert!(
        inner.size.height > body.size.height,
        "{inner:?} in {body:?}"
    );
    let first = bounds_of(&mut cx, handle, ("pane-row", 0usize));
    cx.update_window(handle.into(), |_, window, cx| {
        window.dispatch_event(
            gpui_kit::PlatformInput::ScrollWheel(gpui_kit::ScrollWheelEvent {
                position: body.center(),
                delta: gpui_kit::ScrollDelta::Pixels(gpui_kit::point(px(0.), px(-120.))),
                modifiers: gpui_kit::Modifiers::default(),
                touch_phase: gpui_kit::TouchPhase::Moved,
            }),
            cx,
        );
    })
    .unwrap();
    render(&mut cx, handle);
    let moved = bounds_of(&mut cx, handle, ("pane-row", 0usize));
    assert!(
        moved.origin.y < first.origin.y,
        "scrolled: {first:?} then {moved:?}, in {body:?}"
    );
    // The copy button in the box's corner holds still as it scrolls, and
    // copies the view whole, folded tools too.
    let button = bounds_of(&mut cx, handle, "pane-content-copy");
    assert!(body.contains(&button.origin), "{button:?} in {body:?}");
    click(&mut cx, handle, "pane-content-copy");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied, Some(rows.join("\n")));
}

/// What a request was sent, in the pane: a Prompt node's views each
/// searched and copied as shown; the view kept from one Prompt page to the
/// next; a request's "Sent with this request", whose rows open the Prompt
/// node through the one selection, and its context view; the walk through
/// a Prompt node; the caption says what changed, no payload.
pub(crate) fn reading_what_was_sent(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let (handle, ws) = prompt_session(&mut cx);
    let (initial, updated) = (prompt_of(&mut cx, &ws, 0), prompt_of(&mut cx, &ws, 1));
    let lines = |cx: &mut HeadlessAppContext| -> Vec<String> {
        cx.update(|cx| {
            ws.read(cx)
                .pane_lines()
                .iter()
                .map(|row| row.text.clone())
                .collect()
        })
    };

    // The Diff, searched and copied as it is shown.
    click(&mut cx, handle, card(updated));
    assert_eq!(one_selection(&mut cx, &ws).node, updated);
    let facts = value_of(&mut cx, handle, "pane-facts");
    assert!(
        facts.contains("Since: turn 1 · request 1")
            && facts.contains("Tools: 4 offered · 1 removed")
            && facts.contains("Removed: web_search"),
        "{facts}"
    );
    let diff = lines(&mut cx);
    assert!(
        diff.contains(&"− Model: deepseek-flash (cloud)".to_string()),
        "{diff:#?}"
    );
    assert!(diff.contains(&"+ Model: nemotron-3.5-lightning (local, 30B)".to_string()));
    assert!(diff.iter().any(|line| line.starts_with("− web_search")));
    click(&mut cx, handle, "pane-find");
    cx.update_window(handle.into(), |_, window, cx| {
        window.input("nemotron", cx);
        window.render_frame(cx);
        window.render_frame(cx);
    })
    .unwrap();
    assert!(
        has(&mut cx, handle, "pane-place"),
        "the search finds it in the Diff"
    );
    press_key(&mut cx, handle, "escape");
    press_key(&mut cx, handle, "y");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(
        copied.as_deref(),
        Some(diff.join("\n").as_str()),
        "the view shown"
    );

    // The Tools view: its rows are what search and copy read now.
    click(&mut cx, handle, ("pane-view", 2usize));
    let tools = lines(&mut cx);
    assert_eq!(tools[0], "read");
    assert!(!tools.iter().any(|line| line == "web_search"), "{tools:#?}");
    press_key(&mut cx, handle, "y");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied.as_deref(), Some(tools.join("\n").as_str()));
    // Kept on the next Prompt page; the first has no Diff, and the Tools
    // view stays.
    // (The first turn is above the plane's view: opened as a row of the
    // conversation opens it, through the one selection.)
    open_node(&mut cx, handle, &ws, 0, initial);
    assert_eq!(one_selection(&mut cx, &ws).node, initial);
    assert_eq!(value_of(&mut cx, handle, "pane-views"), "Tools");
    assert!(lines(&mut cx).iter().any(|line| line == "web_search"));
    click(&mut cx, handle, ("pane-view", 0usize));
    assert_eq!(value_of(&mut cx, handle, "pane-views"), "System prompt");
    assert!(lines(&mut cx)
        .iter()
        .any(|line| line == "Model: deepseek-flash (cloud)"));

    // A request's page: what it was sent, a row opening its Prompt node.
    let second = cx.update(|cx| {
        let trace = ws.read(cx).conversation.trace();
        trace.turns[1]
            .nodes
            .iter()
            .find(|node| request_node(1)(node))
            .expect("the second turn's request")
            .id
    });
    // (Below the view now, the first turn's Prompt node shown: opened as a
    // row opens it.)
    open_node(&mut cx, handle, &ws, 1, second);
    assert!(has(&mut cx, handle, "pane-sent"));
    assert_eq!(
        value_of(&mut cx, handle, ("pane-sent-piece", 0usize)),
        "changed here"
    );
    assert_eq!(value_of(&mut cx, handle, "pane-views"), "Reply");
    click(&mut cx, handle, ("pane-view", 1usize));
    let tail = lines(&mut cx);
    assert!(tail[0].starts_with("memory · "), "{tail:#?}");
    click(&mut cx, handle, ("pane-sent-piece", 0usize));
    assert_eq!(one_selection(&mut cx, &ws).node, updated, "its Prompt node");
    assert_eq!(
        pane_step(&mut cx, &ws),
        Some(StepKey::Node {
            turn: 1,
            id: updated
        })
    );
    // The first turn's second... its only request: unchanged since? It is
    // the first: changed here, its row opening the initial node.
    let first = cx.update(|cx| {
        let trace = ws.read(cx).conversation.trace();
        trace.turns[0]
            .nodes
            .iter()
            .find(|node| request_node(1)(node))
            .expect("the first turn's request")
            .id
    });
    open_node(&mut cx, handle, &ws, 0, first);
    click(&mut cx, handle, ("pane-sent-piece", 1usize));
    assert_eq!(one_selection(&mut cx, &ws).node, initial);

    // The walk: next from the second turn's message is its Prompt node.
    let you = cx.update(|cx| {
        let trace = ws.read(cx).conversation.trace();
        trace.turns[1]
            .nodes
            .iter()
            .find(|node| matches!(node.kind, NodeKind::You))
            .expect("your message")
            .id
    });
    click(&mut cx, handle, card(you));
    click(&mut cx, handle, "pane-next");
    assert_eq!(one_selection(&mut cx, &ws).node, updated);
    click(&mut cx, handle, "pane-next");
    assert_eq!(one_selection(&mut cx, &ws).node, second);

    // The caption: what changed, in a line.
    press_key(&mut cx, handle, "escape");
    rest_on(&mut cx, handle, card(updated));
    let caption = label_of(&mut cx, handle, "trace-caption");
    assert!(
        caption.starts_with("Prompt: System prompt and tools updated"),
        "{caption}"
    );
}

/// The ways in `one_walk_one_selection` does not take, each leaving the
/// pane's stop and the plane's choice the same:
/// - in a narrow window a click only chooses (the pane holds the stop) and
///   a double click opens it;
/// - a row of a page's calls opens its call;
/// - with the pane beside on Changes, the plane's arrows choose and leave the
///   tab, the stop being what Steps shows when the reader goes back;
/// - a call chosen that folds under the pane: the fold chosen, the pane on
///   the call;
/// - `⇧⌘O` after `esc` closed the pane and cleared the choice chooses again;
/// - at Far `↑↓` show each turn's end, and a running turn's page, whose
///   previous and next go to the stops around it;
/// - a step the trace has no node for (a thought before any request):
///   previous and next go to the pages around it, your message and the
///   request;
/// - `/expand` opens your own `!cmd` when it is the last step.
pub(crate) fn every_way_in_keeps_one_selection(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    // A narrow window.
    let (narrow, ws) = fan_sized(&mut cx, 1100., 1000.);
    let run = node_of(&mut cx, &ws, call("c"));
    click(&mut cx, narrow, card(run));
    cx.update(|cx| assert!(!ws.read(cx).pane_open(), "a click only chooses"));
    assert_eq!(one_selection(&mut cx, &ws).node, run);
    cx.update_window(narrow.into(), |_, window, cx| {
        window.double_click(card(run), cx);
    })
    .unwrap();
    render(&mut cx, narrow);
    cx.update(|cx| assert!(ws.read(cx).pane_open()));
    assert_eq!(one_selection(&mut cx, &ws).node, run);

    // A page's row, then Changes beside the plane.
    let (handle, ws) = fan_sized(&mut cx, 1440., 1080.);
    let (you, first, b) = (
        node_of(&mut cx, &ws, |node| matches!(node.kind, NodeKind::You)),
        node_of(&mut cx, &ws, request_node(1)),
        node_of(&mut cx, &ws, call("b")),
    );
    click(&mut cx, handle, card(first));
    click(&mut cx, handle, ("pane-call", 1usize));
    assert_eq!(one_selection(&mut cx, &ws).node, b, "the row's call");
    click(&mut cx, handle, card(you));
    click(&mut cx, handle, "tab-changes");
    // A press on a control gives the plane the keys and chooses nothing.
    click(&mut cx, handle, "trace-zoom-step");
    press_key(&mut cx, handle, "down");
    cx.update(|cx| assert_eq!(ws.read(cx).pane_tab(), lulu_app::views::Tab::Changes));
    // Down from your message is what the first request was sent.
    let sent = node_of(&mut cx, &ws, prompt_node);
    assert_eq!(one_selection(&mut cx, &ws).node, sent);
    click(&mut cx, handle, "tab-steps");
    assert_eq!(
        pane_step(&mut cx, &ws),
        Some(StepKey::Node { turn: 0, id: sent }),
        "Steps shows the stop chosen"
    );
    // Reopening after the choice was cleared (the middle call: the run is
    // under the pane beside the plane).
    click(&mut cx, handle, card(b));
    press_key(&mut cx, handle, "escape");
    press_key(&mut cx, handle, "escape");
    assert_eq!(chosen(&mut cx, &ws), None, "the choice cleared");
    press_key(&mut cx, handle, "cmd-shift-o");
    cx.update(|cx| assert!(ws.read(cx).pane_open()));
    assert_eq!(one_selection(&mut cx, &ws).node, b, "chosen again");

    // A call chosen, and the sixth call of its reply folds it.
    let mut beats = vec![
        Beat::Events(vec![request(1)]),
        wait(300),
        Beat::Events(vec![called(1, 9_000, 80, 6_000, 300)]),
    ];
    for id in ["a", "b", "c", "d", "e"] {
        beats.push(Beat::Events(vec![read(id, &format!("src/{id}.rs"))]));
    }
    let (handle, ws) = trace_of(&mut cx, 1440., "read them all", beats);
    let a = node_of(&mut cx, &ws, call("a"));
    click(&mut cx, handle, card(a));
    assert_eq!(one_selection(&mut cx, &ws).node, a);
    play(
        &mut cx,
        handle,
        &ws,
        vec![Beat::Events(vec![read("f", "src/f.rs")])],
    );
    render(&mut cx, handle);
    let fold = node_of(&mut cx, &ws, |node| {
        matches!(node.kind, NodeKind::Fold { .. })
    });
    assert_eq!(pane_step(&mut cx, &ws), Some(call_key(0, "a")));
    let stop = one_selection(&mut cx, &ws);
    assert_eq!((stop.node, stop.drawn_as), (a, fold), "the fold chosen");

    // Far: the arrows show each turn's end, then the running turn's page
    // (no call id said twice: a call is known by its id alone).
    let (handle, ws) = sessions_of(
        &mut cx,
        vec![
            ("explain the turn reducer", short_turn()),
            ("explain it again", short_turn()),
            ("run the shell card tests", running_turn()),
        ],
    );
    press_ground(&mut cx, handle);
    press_key(&mut cx, handle, "-");
    press_key(&mut cx, handle, "-");
    click(&mut cx, handle, ("trace-frame", 1usize));
    assert_eq!(pane_step(&mut cx, &ws), Some(StepKey::Turn(1)));
    one_selection(&mut cx, &ws);
    press_key(&mut cx, handle, "down");
    assert_eq!(
        pane_step(&mut cx, &ws),
        Some(StepKey::Turn(2)),
        "the next end"
    );
    one_selection(&mut cx, &ws);
    press_key(&mut cx, handle, "down");
    assert_eq!(
        pane_step(&mut cx, &ws),
        Some(StepKey::Turn(3)),
        "the running turn"
    );
    cx.update(|cx| {
        let state = ws.read(cx).trace_state();
        assert_eq!((state.marked_turn(), state.chosen()), (Some(3), None));
    });
    assert_eq!(place(&mut cx, handle), "turn 4");
    let walk = cx.update(|cx| ws.read(cx).conversation.trace().walk());
    click(&mut cx, handle, "pane-previous");
    assert_eq!(
        one_selection(&mut cx, &ws),
        walk[walk.len() - 1],
        "the last stop of the running turn"
    );

    // A thought before any request: a step with no node.
    let early = vec![
        Beat::Events(vec![thought("Before any request.")]),
        wait(400),
        Beat::Events(vec![request(1)]),
        wait(300),
        Beat::Events(vec![called(1, 9_000, 80, 6_000, 300)]),
        Beat::Events(vec![read("a", "src/a.rs")]),
        Beat::Events(vec![read_end("a", 12)]),
        Beat::Events(vec![request(2)]),
        Beat::Events(vec![text("Done.")]),
        Beat::Events(vec![answered(2, 9_000, 10, 6_000, 300)]),
        Beat::Events(done(18_000, 90)),
    ];
    let (handle, ws) = sessions_of(
        &mut cx,
        vec![("explain the turn reducer", short_turn()), ("go on", early)],
    );
    let at = cx.update(|cx| {
        ws.read(cx).conversation.turns()[2]
            .blocks
            .iter()
            .position(|block| matches!(block, agent::turn::Block::Thinking { .. }))
            .expect("the thought")
    });
    let thought_key = StepKey::Block(2, at);
    let open = |cx: &mut HeadlessAppContext| {
        cx.update_window(handle.into(), |_, window, cx| {
            ws.update(cx, |ws, cx| ws.open_step(thought_key.clone(), window, cx));
        })
        .unwrap();
        render(cx, handle);
    };
    open(&mut cx);
    assert_eq!(pane_step(&mut cx, &ws), Some(thought_key.clone()));
    assert_eq!(chosen(&mut cx, &ws), None, "nothing on the plane is it");
    assert_eq!(place(&mut cx, handle), "turn 3");
    let walk = cx.update(|cx| ws.read(cx).conversation.trace().walk());
    let you = walk
        .iter()
        .position(|stop| stop.turn == 2 && stop.opens == agent::turn::trace::Opens::Page)
        .expect("the third turn's message");
    click(&mut cx, handle, "pane-previous");
    assert_eq!(
        one_selection(&mut cx, &ws),
        walk[you],
        "your message before it"
    );
    click(&mut cx, handle, "pane-next");
    assert_eq!(
        one_selection(&mut cx, &ws),
        walk[you + 1],
        "then the request, the next stop"
    );
    open(&mut cx);
    click(&mut cx, handle, "pane-next");
    assert_eq!(
        one_selection(&mut cx, &ws),
        walk[you + 1],
        "the request after it"
    );
    click(&mut cx, handle, "pane-previous");
    assert_eq!(one_selection(&mut cx, &ws), walk[you]);

    // Your own `!cmd`, the last step: `/expand` opens it.
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.conversation.push_blocks([agent::turn::Block::ToolCall {
                call_id: "shell-1".to_string(),
                name: agent::turn::LOCAL_RUN.to_string(),
                label: ToolLabel {
                    verb: "Run".to_string(),
                    target: agent::model::LabelTarget::Text("ls".to_string()),
                },
                args: json!({ "command": "ls" }),
                status: agent::turn::ToolStatus::Done,
                result: Some(json!({"code": "ok", "summary": "a b"}).to_string()),
                progress: agent::turn::Progress::default(),
                elapsed_ms: Some(5),
            }]);
            ws.apply_events(Vec::new(), cx);
        });
    });
    press_key(&mut cx, handle, "escape");
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| ws.expand(window, cx));
    })
    .unwrap();
    render(&mut cx, handle);
    assert_eq!(
        pane_step(&mut cx, &ws),
        Some(call_key(2, "shell-1")),
        "the last step, your own run"
    );
}

// ── What the trace draws beside the chain ─────────────────────────────

/// A turn whose reply announced a read and made no call: lulu asks again,
/// and the model reads and answers.
fn nudged_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(600),
        Beat::Events(vec![text("Let me read the main HTML files:")]),
        wait(300),
        Beat::Events(vec![answered(1, 22_000, 31, 17_000, 410)]),
        Beat::Events(vec![AgentEvent::Nudged {
            kind: agent::NudgeKind::Announced,
            text: Some(
                "Your last reply made no tool call, so nothing ran. Make the tool call now."
                    .to_string(),
            ),
            calls: Vec::new(),
        }]),
        Beat::Events(vec![request(2)]),
        wait(1_900),
        Beat::Events(vec![called(2, 22_400, 120, 17_600, 380)]),
        Beat::Events(vec![read("a", "index-light.html")]),
        wait(14),
        Beat::Events(vec![read_end("a", 240)]),
        Beat::Events(vec![request(3)]),
        wait(800),
        Beat::Events(vec![text(
            "This project is a résumé site: three static pages, no build step.",
        )]),
        wait(400),
        Beat::Events(vec![answered(3, 23_100, 96, 22_000, 300)]),
        Beat::Events(done(67_500, 247)),
    ]
}

/// The Nudge node chosen: `Lulu asked again` on the spine between the
/// request that announced a read and the one that made it, `reply` in
/// `accent`; its page says why, and what lulu sent.
pub(crate) fn nudge_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = trace_of(&mut cx, 1440., "explain this project", nudged_turn());
    let nudge = node_of(&mut cx, &ws, |node| matches!(node.kind, NodeKind::Nudge(_)));
    assert_eq!(
        label_of(&mut cx, handle, card(nudge)),
        "Lulu asked again: Announced an action, made no call"
    );
    click(&mut cx, handle, card(nudge));
    assert_eq!(one_selection(&mut cx, &ws).node, nudge);
    let sent = cx.update(|cx| {
        ws.read(cx)
            .pane_lines()
            .iter()
            .map(|row| row.text.clone())
            .collect::<Vec<_>>()
            .join("\n")
    });
    assert!(
        sent.contains("Make the tool call now."),
        "what lulu sent, on its page: {sent}"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-nudge", dark),
    );
}

/// Two turns, and between them the model switched and the web search tool
/// turned off: drawn after the end of the turn they followed.
fn settings_session(cx: &mut HeadlessAppContext) -> (WindowHandle<Root>, Entity<Workspace>) {
    let mut ws = None;
    let handle = open(cx, 1440., repo(), &mut ws);
    let ws = ws.unwrap();
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("explain the turn reducer", cx)));
    play(cx, handle, &ws, short_turn());
    play(
        cx,
        handle,
        &ws,
        vec![
            wait(2_000),
            Beat::Events(vec![AgentEvent::ModelChanged {
                was: "deepseek:deepseek-flash".parse().ok(),
                is: format!("omlx:{MODEL}").parse().ok(),
            }]),
            wait(8_000),
            Beat::Events(vec![AgentEvent::ToolsChanged {
                added: Vec::new(),
                removed: vec!["web_search".to_string()],
                changed: Vec::new(),
            }]),
            wait(20_000),
        ],
    );
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("and the trace?", cx)));
    play(cx, handle, &ws, updated_turn());
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    render(cx, handle);
    (handle, ws)
}

/// The settings between two turns: `Model changed` and `Tool removed` after
/// the first turn's end, joined to nothing, `sliders-vertical` in
/// `chip_paste`; the model change chosen, its page saying was and is.
pub(crate) fn settings_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = settings_session(&mut cx);
    let (model, removed) = cx.update(|cx| {
        let trace = ws.read(cx).conversation.trace();
        let of = |word: &str| {
            trace.turns[0]
                .nodes
                .iter()
                .find(
                    |node| matches!(&node.kind, NodeKind::Setting(change) if change.word() == word),
                )
                .expect("the change, in the turn it followed")
                .id
        };
        (of("Model changed"), of("Tool removed"))
    });
    open_node(&mut cx, handle, &ws, 0, model);
    assert_eq!(one_selection(&mut cx, &ws).node, model);
    assert_eq!(
        label_of(&mut cx, handle, card(model)),
        "Model changed: deepseek-flash → nemotron-3.5-lightning"
    );
    assert_eq!(
        label_of(&mut cx, handle, card(removed)),
        "Tool removed: web_search"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-settings", dark),
    );
}

/// The 32 tools a browser plugin's MCP server offers, by their full names.
fn chrome_tools() -> Vec<String> {
    [
        "click",
        "close_page",
        "drag",
        "emulate",
        "evaluate_script",
        "fill",
        "fill_form",
        "get_console_message",
        "get_css_styles",
        "get_network_request",
        "handle_dialog",
        "hover",
        "lighthouse_audit",
        "list_console_messages",
        "list_network_requests",
        "list_pages",
        "navigate_page",
        "new_page",
        "performance_analyze_insight",
        "performance_start_trace",
        "performance_stop_trace",
        "press_key",
        "resize_page",
        "screencast_start",
        "screencast_stop",
        "select_page",
        "take_screenshot",
        "take_snapshot",
        "type_text",
        "upload_file",
        "wait_for",
        "scroll",
    ]
    .iter()
    .map(|tool| format!("mcp__lulu-chrome__chrome_{tool}"))
    .collect()
}

/// A plugin's MCP server added 32 tools before a turn: its card titled by
/// the server and the count, its caption a line a fact (the list counted),
/// its page a Details section and an `Added` section that lists the first
/// eight under their shared prefix, then `Show all 32`; each section folds
/// and copies.
pub(crate) fn tools_added_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let mut ws = None;
    let handle = open(&mut cx, 1440., repo(), &mut ws);
    let ws = ws.unwrap();
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("explain the turn reducer", cx)));
    play(&mut cx, handle, &ws, short_turn());
    play(
        &mut cx,
        handle,
        &ws,
        vec![
            wait(2_000),
            Beat::Events(vec![AgentEvent::ToolsChanged {
                added: chrome_tools(),
                removed: Vec::new(),
                changed: Vec::new(),
            }]),
            wait(2_000),
        ],
    );
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    render(&mut cx, handle);
    let added = node_of(
        &mut cx,
        &ws,
        |node| matches!(&node.kind, NodeKind::Setting(change) if change.word() == "Tools added"),
    );
    assert_eq!(
        label_of(&mut cx, handle, card(added)),
        "Tools added: lulu-chrome · 32 tools"
    );
    rest_on(&mut cx, handle, card(added));
    assert_eq!(
        value_of(&mut cx, handle, "trace-caption"),
        "Added: 32 tools · Applies from: the next turn",
        "the list counted, never listed"
    );
    open_node(&mut cx, handle, &ws, 0, added);
    let expanded = |cx: &mut HeadlessAppContext, id: &'static str| {
        cx.update_window(handle.into(), |_, window, _| {
            window.try_find(id).and_then(|found| found.expanded())
        })
        .unwrap()
    };
    assert_eq!(expanded(&mut cx, "pane-section-details"), Some(true));
    assert_eq!(expanded(&mut cx, "pane-section-list-added"), Some(true));
    assert!(has(&mut cx, handle, "pane-list-all-list-added"), "Show all");
    assert_eq!(
        label_of(&mut cx, handle, "pane-list-all-list-added"),
        "Show all 32"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-tools-added", dark),
    );
    // The copy button puts the list whole on the clipboard, a name a line.
    click(&mut cx, handle, "pane-section-copy-list-added");
    let copied = cx.update(|cx| cx.read_from_clipboard().and_then(|item| item.text()));
    assert_eq!(copied, Some(chrome_tools().join("\n")));
    assert_eq!(
        expanded(&mut cx, "pane-section-list-added"),
        Some(true),
        "a copy never folds it"
    );
    // Show all, then a press on the header folds it; the fold is kept.
    click(&mut cx, handle, "pane-list-all-list-added");
    assert!(!has(&mut cx, handle, "pane-list-all-list-added"));
    click(&mut cx, handle, "pane-section-list-added");
    assert_eq!(expanded(&mut cx, "pane-section-list-added"), Some(false));
    assert!(!has(&mut cx, handle, "pane-list-list-added"));
    click(&mut cx, handle, "pane-section-details");
    assert!(!has(&mut cx, handle, "pane-facts"), "Details folded");
    click(&mut cx, handle, "pane-section-details");
    assert!(has(&mut cx, handle, "pane-facts"));
}

/// A turn whose third request was shed of two old tool results to fit.
fn shed_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(900),
        Beat::Events(vec![called(1, 14_000, 96, 9_000, 420)]),
        Beat::Events(vec![run("a", "ls -la")]),
        wait(30),
        Beat::Events(vec![super::boards::run_end("a")]),
        Beat::Events(vec![request(2)]),
        wait(1_100),
        Beat::Events(vec![called(2, 21_000, 80, 14_000, 380)]),
        Beat::Events(vec![run("b", "find . -name '*.html'")]),
        wait(30),
        Beat::Events(vec![super::boards::run_end("b")]),
        Beat::Events(vec![AgentEvent::Shed {
            n: 3,
            results: 2,
            tokens: 6_100,
            calls: vec![
                "Run ls -la".to_string(),
                "Run find . -name '*.html'".to_string(),
            ],
        }]),
        Beat::Events(vec![request(3)]),
        wait(1_800),
        Beat::Events(vec![text(
            "This project is a résumé site: three static pages, no build step.",
        )]),
        wait(600),
        Beat::Events(vec![answered(3, 29_000, 1_020, 24_000, 400)]),
        Beat::Events(done(64_000, 1_196)),
    ]
}

/// A shed aside on the request it was for: `Shed 2 old tool results`,
/// `6.1k freed`, chosen, its page naming the two runs it cut.
pub(crate) fn shed_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = trace_of(&mut cx, 1440., "explain this project", shed_turn());
    let shed = node_of(&mut cx, &ws, |node| {
        matches!(
            node.kind,
            NodeKind::Context(agent::turn::trace::ContextAside::Shed(_))
        )
    });
    let aside = ("trace-aside", usize::try_from(shed.0).unwrap());
    open_node(&mut cx, handle, &ws, 0, shed);
    assert_eq!(one_selection(&mut cx, &ws).node, shed);
    assert_eq!(
        label_of(&mut cx, handle, aside),
        "Context: Shed 2 old tool results"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-shed", dark),
    );
}

/// A turn that gives its calls the ids every turn gives them, `call_0` and
/// `call_1`, the second asked about before it runs.
fn same_ids_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(500),
        Beat::Events(vec![called(1, 9_000, 80, 6_000, 300)]),
        Beat::Events(vec![
            read("call_0", "src/lib.rs"),
            run("call_1", "cargo test"),
        ]),
        wait(20),
        Beat::Events(vec![read_end("call_0", 40)]),
        Beat::Events(vec![asks_to_run(9, "call_1", "cargo test")]),
    ]
}

/// The rest of [`same_ids_turn`] once the run is allowed.
fn same_ids_after() -> Vec<Beat> {
    vec![
        wait(30),
        Beat::Events(vec![super::boards::run_end("call_1")]),
        Beat::Events(vec![request(2)]),
        wait(600),
        Beat::Events(vec![text("The tests pass.")]),
        Beat::Events(vec![answered(2, 9_500, 20, 8_000, 300)]),
        Beat::Events(done(18_500, 100)),
    ]
}

/// A call is one call (trace PR 3): two turns that give their calls the
/// same ids. A press on each turn's call, the pane's previous and next, the
/// walk and a step opened from the conversation each land on that turn's
/// call; the question on the second turn's run is that run's, and its wait
/// sits on it.
pub(crate) fn a_call_is_one_call_across_turns(mut cx: HeadlessAppContext) {
    cx.update(lulu_app::keymap::bind);
    let mut ws = None;
    let handle = open(&mut cx, 1440., repo(), &mut ws);
    let ws = ws.unwrap();
    for (turn, prompt) in ["test it", "test it again"].into_iter().enumerate() {
        cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn(prompt, cx)));
        play(&mut cx, handle, &ws, same_ids_turn());
        // The question is this turn's run, and the row asked about is too.
        cx.update(|cx| {
            let ws = ws.read(cx);
            let question = ws.conversation.question.as_ref().expect("asked");
            assert_eq!(question.call_id.as_deref(), Some("call_1"));
            let trace = ws.conversation.trace();
            let wait = trace.turns[turn]
                .nodes
                .iter()
                .find(|node| matches!(node.kind, NodeKind::Waiting { .. }))
                .expect("the wait on the run");
            assert_eq!(
                wait.step,
                Some(agent::turn::trace::StepRef::Call(
                    agent::turn::trace::CallRef::new(turn, "call_1")
                ))
            );
            assert!(
                trace.turns[..turn].iter().all(|earlier| !earlier
                    .nodes
                    .iter()
                    .any(|node| matches!(node.kind, NodeKind::Waiting { .. })
                        && node.status == agent::turn::trace::NodeStatus::Waiting)),
                "no earlier call waits"
            );
        });
        cx.update_window(handle.into(), |_, window, cx| {
            window.click(("choice", 0usize), cx);
        })
        .unwrap();
        render(&mut cx, handle);
        play(&mut cx, handle, &ws, same_ids_after());
    }
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    render(&mut cx, handle);
    let call_in = |cx: &mut HeadlessAppContext, turn: usize, id: &str| {
        cx.update(|cx| {
            ws.read(cx).conversation.trace().turns[turn]
                .nodes
                .iter()
                .find(|node| matches!(&node.kind, NodeKind::Tool(facts) if facts.call.id == id))
                .expect("the call")
                .id
        })
    };
    for turn in [0, 1] {
        // A press on the turn's own `call_0`.
        let read = call_in(&mut cx, turn, "call_0");
        // The timeline takes the plane to the turn; a press on its read.
        click(&mut cx, handle, ("timeline-turn", turn));
        click(&mut cx, handle, card(read));
        assert_eq!(one_selection(&mut cx, &ws).node, read, "turn {turn}");
        assert_eq!(pane_step(&mut cx, &ws), Some(call_key(turn, "call_0")));
        // Next: the wait on the turn's own run, then the run.
        click(&mut cx, handle, "pane-next");
        let wait = one_selection(&mut cx, &ws);
        assert_eq!(wait.turn, turn);
        click(&mut cx, handle, "pane-next");
        let run = call_in(&mut cx, turn, "call_1");
        assert_eq!(one_selection(&mut cx, &ws).node, run, "turn {turn}");
        assert_eq!(pane_step(&mut cx, &ws), Some(call_key(turn, "call_1")));
        // Previous comes back through the wait to the read.
        click(&mut cx, handle, "pane-previous");
        click(&mut cx, handle, "pane-previous");
        assert_eq!(one_selection(&mut cx, &ws).node, read);
    }
    // A step opened from the conversation: the first turn's run.
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Chat, cx)));
    render(&mut cx, handle);
    cx.update_window(handle.into(), |_, window, cx| {
        ws.update(cx, |ws, cx| {
            ws.open_step(call_key(0, "call_1"), window, cx);
        });
    })
    .unwrap();
    render(&mut cx, handle);
    let first_run = call_in(&mut cx, 0, "call_1");
    assert_eq!(one_selection(&mut cx, &ws).node, first_run);
    assert_eq!(one_selection(&mut cx, &ws).turn, 0, "the first turn's");
    // The walk holds each call once.
    let walk = cx.update(|cx| ws.read(cx).conversation.trace().walk());
    let calls: Vec<StepKey> = walk
        .iter()
        .map(StepKey::of_stop)
        .filter(|key| matches!(key, StepKey::Call(_)))
        .collect();
    assert_eq!(
        calls,
        [
            call_key(0, "call_0"),
            call_key(0, "call_1"),
            call_key(1, "call_0"),
            call_key(1, "call_1")
        ]
    );
}

/// A session an earlier launch saved: its first turn from before the record
/// was kept (your words and the answer), its second with its record
/// (`shed_turn`, run `r2`), opened as the sidebar opens it.
fn recorded_session(
    cx: &mut HeadlessAppContext,
    width: f32,
    height: f32,
) -> (WindowHandle<Root>, Entity<Workspace>) {
    let mut scratch = agent::turn::Transcript::new();
    let t0 = Instant::now();
    scratch.set_clock_origin(
        t0,
        std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_764_431_089),
    );
    let mut at = t0;
    scratch.begin_at(
        Some(agent::turn::UserMessage {
            text: "explain this project".to_string(),
            verb_len: None,
        }),
        at,
    );
    for beat in shed_turn() {
        match beat {
            Beat::Events(events) => {
                for event in events {
                    scratch.apply_at(&event, at);
                }
            }
            Beat::Wait(gap) => at += gap,
        }
    }
    let recorded = agent::turn::trace::Recorded::of(&scratch, &["r2"]);
    let answer = scratch.turn_view(0).unwrap().answer();
    let run: Arc<str> = Arc::from("r2");
    let saved = [
        agent::model::Message::user("what does the bridge do?"),
        agent::model::Message::assistant_text(
            "It runs the agent on a runtime of its own and hands calls over as futures.",
        ),
        agent::model::Message::user("explain this project").stamped(Some(&run), None),
        agent::model::Message::assistant_text(answer).stamped(Some(&run), None),
    ];
    let mut ws = None;
    let handle = open_sized(cx, width, height, repo(), &mut ws);
    let ws = ws.unwrap();
    cx.update(|cx| {
        ws.update(cx, |ws, cx| {
            ws.resume_saved("s-0".to_string(), &saved, &recorded, cx);
        });
    });
    render(cx, handle);
    (handle, ws)
}

/// The saved session on the plane: the quiet row over the first turn only,
/// which kept no record, and the second drawn whole from its record.
pub(crate) fn recorded_trace_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = recorded_session(&mut cx, 1440., 1560.);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    render(&mut cx, handle);
    assert!(
        has(&mut cx, handle, "trace-saved"),
        "over the unrecorded turn"
    );
    let trace = cx.update(|cx| ws.read(cx).conversation.transcript().trace());
    assert!(trace.turns[0].saved && !trace.turns[1].saved);
    assert!(
        trace.turns[1].nodes.iter().any(|node| matches!(
            node.kind,
            NodeKind::Context(agent::turn::trace::ContextAside::Shed(_))
        )),
        "the record keeps the shed aside"
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-trace-recorded", dark),
    );
}

/// The same session in the conversation: the saved turn folded under the
/// quiet row, the recorded one open on its step rows, its answer and its
/// footer, as a turn this launch ran is.
pub(crate) fn recorded_chat_board(mut cx: HeadlessAppContext, out: &Path, dark: bool) {
    if !dark {
        cx.update(|cx| lulu_app::theme::set_dark(false, None, cx));
    }
    let (handle, ws) = recorded_session(&mut cx, 1440., 1000.);
    let turns = cx.update(|cx| {
        ws.read(cx)
            .conversation
            .turns()
            .iter()
            .map(|turn| (turn.saved, turn.steps))
            .collect::<Vec<_>>()
    });
    assert_eq!(turns, [(true, 0), (false, 2)]);
    // The saved turn is folded; the recorded one, the last, is open on its
    // step rows, its answer and its footer.
    assert_eq!(
        super::boards::rows_of(&mut cx, handle, "folded", 40).len(),
        1
    );
    capture(
        &mut cx,
        handle,
        out,
        &super::golden::named("app-chat-recorded", dark),
    );
    // Once a turn after it begins, the recorded turn folds and says its
    // steps and its time on its row, as a turn this launch ran does.
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn("and the tests?", cx)));
    render(&mut cx, handle);
    let folded = super::boards::rows_of(&mut cx, handle, "folded", 40);
    assert_eq!(folded.len(), 2, "both turns folded");
    let meta = super::boards::value_of(&mut cx, handle, ("folded", folded[1]));
    assert!(meta.starts_with("2 steps"), "{meta}");
    assert!(meta.contains('s'), "and its time: {meta}");
    assert_eq!(
        super::boards::value_of(&mut cx, handle, ("folded", folded[0])),
        "",
        "the turn with no record says nothing"
    );
}
