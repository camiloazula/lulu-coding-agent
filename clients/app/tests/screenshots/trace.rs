//! The Trace view's boards (`docs/design/app.md` §11, §16): the plane drawn
//! from scripted turns on a held clock, dark and light, and its flows: the
//! switch and its key, a click on a node at full width and in a narrow
//! window, the ground's click and drag, and what a frame of a long turn
//! costs.

use std::path::Path;
use std::time::{Duration, Instant};

use agent::turn::trace::{NodeId, NodeKind, TraceNode};
use agent::{AgentEvent, ToolLabel};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::views::{View, Workspace};
use serde_json::json;

use super::boards::{
    capture, done, edit, edit_end, open, play, read, read_end, repo, run, text, thought, wait, Beat,
};
use crate::Settle as _;

const MODEL: &str = "nemotron-3.5-lightning";

fn request(n: u32) -> AgentEvent {
    AgentEvent::RequestStart {
        n,
        model: MODEL.to_string(),
    }
}

/// Request `n` answered, having read `input` tokens (`cached` of them from
/// the cache) and written `output`.
fn answered(n: u32, input: u32, output: u32, cached: u32, first_token_ms: u64) -> AgentEvent {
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
fn asks_to_run(approval_id: u64, id: &str, command: &str) -> AgentEvent {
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

fn run_failed(id: &str) -> AgentEvent {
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

fn render(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    for _ in 0..3 {
        cx.update_window(handle.into(), |_, window, cx| window.render_frame(cx))
            .unwrap();
    }
}

fn has(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    id: impl Into<gpui_kit::ElementId>,
) -> bool {
    let id = id.into();
    cx.update_window(handle.into(), |_, window, _| window.try_find(id).is_some())
        .unwrap()
}

fn label_of(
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

fn value_of(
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

fn selected(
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

fn bounds_of(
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

fn call(id: &'static str) -> impl Fn(&TraceNode) -> bool {
    move |node| matches!(&node.kind, NodeKind::Tool(facts) if facts.call_id == id)
}

/// A window `width` wide on a held clock with the board's sidebar, `prompt`
/// begun and `beats` played, then the Trace view put on.
fn trace_of(
    cx: &mut HeadlessAppContext,
    width: f32,
    prompt: &str,
    beats: Vec<Beat>,
) -> (WindowHandle<Root>, Entity<Workspace>) {
    let mut ws = None;
    let handle = open(cx, width, repo(), &mut ws);
    let ws = ws.unwrap();
    cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn(prompt, cx)));
    play(cx, handle, &ws, beats);
    cx.update(|cx| ws.update(cx, |ws, cx| ws.set_view(View::Trace, cx)));
    render(cx, handle);
    (handle, ws)
}

/// A short turn: a request that thought and answered.
fn short_turn() -> Vec<Beat> {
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
    let mut ws = None;
    let handle = open(&mut cx, 1440., repo(), &mut ws);
    let ws = ws.unwrap();
    let saved = [
        agent::model::Message::user("what does the bridge do?"),
        agent::model::Message::assistant_text(
            "It runs the agent on a runtime of its own and hands calls over as futures.",
        ),
    ];
    cx.update(|cx| ws.update(cx, |ws, cx| ws.resume_saved("s-0".to_string(), &saved, cx)));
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
    assert_eq!(value_of(&mut cx, handle, card(model)), "2.7s");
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
        Beat::Events(vec![answered(1, 12_400, 96, 9_000, 420)]),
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
    let (handle, ws) = trace_of(
        cx,
        width,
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
        Beat::Events(vec![answered(1, 18_200, 310, 12_000, 700)]),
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
        Beat::Events(vec![answered(2, 24_100, 820, 18_000, 900)]),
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
            |node| matches!(&node.kind, NodeKind::Tool(facts) if facts.call_id == format!("r{at}")),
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
fn running_turn() -> Vec<Beat> {
    vec![
        Beat::Events(vec![request(1)]),
        wait(800),
        Beat::Events(vec![text("The tests first, and the card while they run.")]),
        wait(600),
        Beat::Events(vec![answered(1, 8_200, 120, 6_000, 500)]),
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
    assert!(has(&mut cx, handle, "stop"), "and Stop");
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

/// The five boards, in `dark` or light.
pub(crate) fn boards(context: fn() -> HeadlessAppContext, out: &Path, dark: bool) {
    done_board(context(), out, dark);
    fan_board(context(), out, dark);
    crowded_board(context(), out, dark);
    running_board(context(), out, dark);
    switch_board(context(), out, dark);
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

    // A narrow window: the strip is tight, the words go.
    let mut narrow = None;
    let small = open(&mut cx, 700., repo(), &mut narrow);
    render(&mut cx, small);
    let tight = bounds_of(&mut cx, small, "view-trace").size.width.as_f32();
    assert!(
        tight < 30. && wide > tight + 20.,
        "icons alone: {tight} against {wide}"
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
    let (handle, ws) = fan_session(&mut cx, 1440.);
    let run = node_of(&mut cx, &ws, call("c"));
    cx.update_window(handle.into(), |_, window, cx| window.click(card(run), cx))
        .unwrap();
    render(&mut cx, handle);
    cx.update(|cx| {
        let ws = ws.read(cx);
        assert_eq!(ws.trace_state().chosen(), Some(run));
        assert!(ws.pane_open(), "the pane opens on its step");
        assert_eq!(
            ws.pane_step(),
            Some(lulu_app::views::StepKey::Call("c".to_string()))
        );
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
    // The request has no step: chosen, and the pane stays as it is.
    let model = node_of(
        &mut cx,
        &ws,
        |node| matches!(&node.kind, NodeKind::Request(facts) if facts.n == 2),
    );
    cx.update_window(handle.into(), |_, window, cx| window.click(card(model), cx))
        .unwrap();
    render(&mut cx, handle);
    cx.update(|cx| assert_eq!(ws.read(cx).trace_state().chosen(), Some(model)));

    // The ground: a click clears the choice; a drag moves the plane.
    let plane = bounds_of(&mut cx, handle, "trace-plane");
    let ground = gpui_kit::point(plane.left() + px(12.), plane.top() + px(12.));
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
            gpui_kit::point(ground.x + px(40.), ground.y + px(60.)),
            cx,
        );
    })
    .unwrap();
    render(&mut cx, handle);
    cx.update(|cx| {
        let state = ws.read(cx).trace_state();
        let after = state.pan().unwrap();
        assert!(
            (after.x - before.x - 40.).abs() < 1. && (after.y - before.y - 60.).abs() < 1.,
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
    let (narrow, ws2) = fan_session(&mut cx2, 1100.);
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
        assert_eq!(
            ws.pane_step(),
            Some(lulu_app::views::StepKey::Call("c".to_string()))
        );
    });
}

/// A turn of three hundred nodes on the plane: what a frame of it costs with
/// every node built (building only what is on screen is the next step's).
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
    // A debug build draws a frame of it in about 10 ms; the gate's
    // instrumented build in a few times that. Past this, something builds
    // or reads far more than the plane holds.
    assert!(
        total / 10 < FRAME_LIMIT,
        "a frame of {nodes} nodes takes {:?}",
        total / 10
    );
}

/// The most a frame of the plane may take on average in these measures.
const FRAME_LIMIT: Duration = Duration::from_millis(100);

/// Forty turns of thirty nodes that ended, and a forty-first that runs: what
/// a tick of the window costs on the plane while the turn runs (the turns
/// that ended are read and laid out once, the running one at each tick).
/// What it measures is written to stderr.
pub(crate) fn a_running_turn_after_forty(mut cx: HeadlessAppContext) {
    let mut ws = None;
    let handle = open(&mut cx, 1440., repo(), &mut ws);
    let ws = ws.unwrap();
    let build = Instant::now();
    for turn in 0..40u32 {
        cx.update(|cx| ws.update(cx, |ws, cx| ws.begin_turn(&format!("turn {turn}"), cx)));
        let mut events = Vec::new();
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
    assert!(
        total / 10 < FRAME_LIMIT * 4,
        "a tick of {nodes} nodes takes {:?}",
        total / 10
    );
}
