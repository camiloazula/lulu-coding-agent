//! The Trace view's boards (`docs/design/app.md` §11, §16): the plane drawn
//! from scripted turns on a held clock, dark and light, and its flows: the
//! switch and its key, a click on a node, the ground's click and drag, and what a frame of a long turn
//! costs.
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent::sent::{RequestSent, Source};
use agent::turn::trace::{NodeId, NodeKind, TraceNode, WalkStop};
use agent::{AgentEvent, ToolLabel};
use gpui_kit::component::Root;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{px, Entity, HeadlessAppContext, WindowHandle};
use lulu_app::views::trace::geometry::Zoom;
use lulu_app::views::trace::CaptionTarget;
use lulu_app::views::{CentreColumn, SessionView, StepKey};
use serde_json::json;

use super::boards::{
    capture, done, edit, edit_end, open, open_sized, play, read, read_end, repo, run, text,
    thought, wait, Beat,
};
use crate::Settle as _;

#[path = "trace/captions.rs"]
mod captions;
#[path = "trace/feature_boards.rs"]
mod feature_boards;
#[path = "trace/long_turns.rs"]
mod long_turns;
#[path = "trace/plane_boards.rs"]
mod plane_boards;
#[path = "trace/reading.rs"]
mod reading;
#[path = "trace/selection.rs"]
mod selection;
#[path = "trace/switching.rs"]
mod switching;
#[path = "trace/turns.rs"]
mod turns;
#[path = "trace/walking.rs"]
mod walking;
pub(crate) use captions::*;
pub(crate) use feature_boards::*;
pub(crate) use long_turns::*;
pub(crate) use plane_boards::*;
pub(crate) use reading::*;
pub(crate) use selection::*;
pub(crate) use switching::*;
pub(crate) use turns::*;
pub(crate) use walking::*;

const MODEL: &str = "nemotron-3.5-lightning";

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
        usage_reported: true,
        first_token_ms: Some(first_token_ms),
        stop: Some(agent::model::StopReason::EndTurn),
        broke: None,
        watch: None,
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
            usage_reported,
            first_token_ms,
            ..
        } => AgentEvent::RequestEnd {
            n,
            ending,
            usage,
            cache_reported,
            usage_reported,
            first_token_ms,
            stop: Some(agent::model::StopReason::ToolUse),
            broke: None,
            watch: None,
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
    session_view: &Entity<SessionView>,
    pick: impl Fn(&TraceNode) -> bool,
) -> NodeId {
    cx.update(|cx| {
        let trace = session_view.read(cx).conversation.trace();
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
) -> (WindowHandle<Root>, Entity<SessionView>) {
    trace_sized(cx, width, 900., prompt, beats)
}

/// [`trace_of`], `height` tall.
fn trace_sized(
    cx: &mut HeadlessAppContext,
    width: f32,
    height: f32,
    prompt: &str,
    beats: Vec<Beat>,
) -> (WindowHandle<Root>, Entity<SessionView>) {
    let mut session_view = None;
    let handle = open_sized(cx, width, height, repo(), &mut session_view);
    let session_view = session_view.unwrap();
    cx.update(|cx| session_view.update(cx, |session_view, cx| session_view.begin_turn(prompt, cx)));
    play(cx, handle, &session_view, beats);
    cx.update(|cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_view(CentreColumn::Trace, cx);
        });
    });
    render(cx, handle);
    (handle, session_view)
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

// ── Reading a node ────────────────────────────────────────────────────

/// The step the pane shows, if it is on the Steps tab.
fn pane_step(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> Option<StepKey> {
    cx.update(|cx| session_view.read(cx).pane_step())
}

fn chosen(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> Option<NodeId> {
    cx.update(|cx| session_view.read(cx).trace_state().chosen())
}

fn request_node(n: u32) -> impl Fn(&TraceNode) -> bool {
    move |node| matches!(&node.kind, NodeKind::Request(facts) if facts.n == n)
}

fn prompt_node(node: &TraceNode) -> bool {
    matches!(node.kind, NodeKind::Prompt(_))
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

/// The first frame's title is clear of the controls over the plane: the
/// placement keeps a turn's top in view while its newest card fits.
fn first_title_clear(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) {
    let controls = bounds_of(cx, handle, "trace-zoom");
    let first = bounds_of(cx, handle, ("trace-frame", 0usize));
    assert!(first.top() >= controls.bottom(), "{first:?} {controls:?}");
}

// ── One walk, one selection ───────────────────────────────────────────

/// The stop the pane holds (shown or not), as the trace's walk has it.
fn pane_stop(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> WalkStop {
    cx.update(|cx| {
        let session_view = session_view.read(cx);
        let key = session_view.pane_shown().expect("a stop in the pane");
        session_view
            .conversation
            .trace()
            .walk()
            .into_iter()
            .find(|stop| StepKey::of_stop(stop) == key)
            .expect("the pane's stop is a stop of the walk")
    })
}

/// The pane's stop and the plane's choice are one: the node chosen is the
/// card drawn for the stop, and the stop chosen is it. The stop, for more.
fn one_selection(cx: &mut HeadlessAppContext, session_view: &Entity<SessionView>) -> WalkStop {
    let stop = pane_stop(cx, session_view);
    cx.update(|cx| {
        let state = session_view.read(cx).trace_state();
        assert_eq!(state.chosen(), Some(stop.drawn_as), "{stop:?}");
        assert_eq!(state.stop(), Some(stop.node), "{stop:?}");
    });
    stop
}

/// The place the pane's rule says.
fn place(cx: &mut HeadlessAppContext, handle: WindowHandle<Root>) -> String {
    value_of(cx, handle, "pane-head")
}

/// Open node `id` of turn `turn` (from 0) in the pane, as a row of the
/// conversation or of a page does.
fn open_node(
    cx: &mut HeadlessAppContext,
    handle: WindowHandle<Root>,
    session_view: &Entity<SessionView>,
    turn: usize,
    id: NodeId,
) {
    cx.update_window(handle.into(), |_, window, cx| {
        session_view.update(cx, |session_view, cx| {
            session_view.open_step(StepKey::Node { turn, id }, window, cx);
        });
    })
    .unwrap();
    render(cx, handle);
}
