//! The bad-model suite: a scripted model plays the habits
//! of a weak local model, and the harness has to hold with the real tools
//! behind it. Every test runs the real `io` capability over a temporary
//! workspace, with the real sanitizer, grounding and permission capabilities, so what
//! is asserted is what a user of `lulu` would see, not what a fake tool
//! returns.
use super::*;
use std::fmt::Write as _;

use capability_io::LocalIo;
use capability_permission::{Mode, PermissionCapability};
use model::ToolChoice;

use crate::turn::trace::FactReader;

/// A temporary workspace holding `files`, and a context rooted in it.
fn workspace(files: &[(&str, &str)]) -> (tempfile::TempDir, CapabilityContext) {
    let dir = tempfile::tempdir().expect("temp workspace");
    for (name, body) in files {
        std::fs::write(dir.path().join(name), body).expect("write fixture");
    }
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from("bad-model");
    ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    (dir, ctx)
}

/// A runner with the real local tools over `dir`, and the sanitizer,
/// grounding and permission capabilities. Bash runs only when the test sets
/// [`Mode::Bypass`]; the manual mode defers it with nobody to ask, except a
/// line that only reads, which runs.
fn runner(model: ScriptedModel, dir: &tempfile::TempDir) -> Arc<Runner<CapabilityContext, String>> {
    runner_with(model, dir, Vec::new())
}

/// [`runner`] with `extra` capabilities registered between the sanitizer and
/// grounding, where `lulu` registers the ones that add context to a request.
fn runner_with(
    model: ScriptedModel,
    dir: &tempfile::TempDir,
    extra: Vec<Arc<dyn Capability>>,
) -> Arc<Runner<CapabilityContext, String>> {
    runner_with_effort(model, dir, extra, None)
}

/// [`runner_with`] holding the reasoning `effort` setting, when there is one.
fn runner_with_effort(
    model: ScriptedModel,
    dir: &tempfile::TempDir,
    extra: Vec<Arc<dyn Capability>>,
    effort: Option<LiveSetting>,
) -> Arc<Runner<CapabilityContext, String>> {
    runner_with_tools(model, dir, extra, effort, Vec::new())
}

/// [`runner_with_effort`] with `tools` registered beside io's: the tools of a
/// capability the test builds itself (code's `ast_search`, memory's
/// `history_lookup`), as `lulu` registers them.
fn runner_with_tools(
    model: ScriptedModel,
    dir: &tempfile::TempDir,
    extra: Vec<Arc<dyn Capability>>,
    effort: Option<LiveSetting>,
    tools: Vec<Tool<CapabilityContext>>,
) -> Arc<Runner<CapabilityContext, String>> {
    runner_with_grounding(
        model,
        dir,
        extra,
        effort,
        tools,
        capability_grounding::register(),
    )
}

/// [`runner`] whose grounding asks `registry`, not `PyPI`, npm or crates.io,
/// whether a package exists: a test that runs an install line never reaches
/// the network through the capability's package check.
#[cfg(unix)]
fn runner_with_registry(
    model: ScriptedModel,
    dir: &tempfile::TempDir,
    registry: Arc<dyn capability_grounding::PackageRegistry>,
) -> Arc<Runner<CapabilityContext, String>> {
    runner_with_grounding(
        model,
        dir,
        Vec::new(),
        None,
        Vec::new(),
        capability_grounding::register_with_registry(registry),
    )
}

/// [`runner_with_tools`] with the `grounding` capability the test gives.
fn runner_with_grounding(
    model: ScriptedModel,
    dir: &tempfile::TempDir,
    extra: Vec<Arc<dyn Capability>>,
    effort: Option<LiveSetting>,
    tools: Vec<Tool<CapabilityContext>>,
    grounding_capability: Arc<dyn Capability>,
) -> Arc<Runner<CapabilityContext, String>> {
    let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
        .expect("a workspace root")
        .without_sandbox();
    runner_over(model, io, extra, effort, tools, grounding_capability)
}

/// [`runner_with_grounding`] over the `io` backend the test gives.
fn runner_over(
    model: ScriptedModel,
    io: LocalIo,
    extra: Vec<Arc<dyn Capability>>,
    effort: Option<LiveSetting>,
    tools: Vec<Tool<CapabilityContext>>,
    grounding_capability: Arc<dyn Capability>,
) -> Arc<Runner<CapabilityContext, String>> {
    let mut builder = Runner::<CapabilityContext, String>::builder()
        .model_arc(Arc::new(model))
        .system_prompt("sys")
        .max_iterations(60);
    if let Some(effort) = effort {
        builder = builder.effort(effort);
    }
    for tool in io.tools().into_iter().chain(tools) {
        builder = builder.tool(tool);
    }
    let mut capabilities: Vec<Arc<dyn Capability>> =
        vec![Arc::new(io), capability_sanitizer::register()];
    capabilities.extend(extra);
    capabilities.push(grounding_capability);
    capabilities.push(Arc::new(PermissionCapability::default()));
    Arc::new(
        builder
            .capabilities(capabilities)
            .build()
            .expect("test agent has a model"),
    )
}

/// Every tool result body in `messages`, in order.
fn tool_results(messages: &[Message]) -> Vec<String> {
    messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::ToolResult { content, .. } => Some(content.to_string()),
            _ => None,
        })
        .collect()
}

fn repeated(body: &str) -> bool {
    body.contains("repeated call: you already made this exact")
}

fn read_args(path: &str) -> String {
    serde_json::json!({ "path": path }).to_string()
}

/// A `bash` call with a command, as the model writes it.
fn bash_args(command: &str) -> String {
    serde_json::json!({ "command": command }).to_string()
}

/// The file the no-progress tests read again and again: thirty lines.
const SEEN: &str = "seen.md";

/// `count` numbered lines, each starting with `prefix`.
fn numbered_lines(prefix: &str, count: usize) -> String {
    let mut out = String::new();
    for n in 1..=count {
        let _ = writeln!(out, "{prefix}line-{n}");
    }
    out
}

/// A word for `number`, in letters, so that a thought made of them says
/// something new at every word (numbers that count up would fold to one word
/// for the thought watch, and `hmm hmm` is a loop).
fn letters(mut number: usize) -> String {
    let mut word = String::new();
    loop {
        word.push(char::from(
            b'a' + u8::try_from(number % 26).expect("a letter"),
        ));
        number /= 26;
        if number == 0 {
            return word;
        }
    }
}

fn seen_body() -> String {
    numbered_lines("", 30)
}

/// A workspace holding [`SEEN`] and `others`.
fn seen_workspace(others: &[(&str, &str)]) -> (tempfile::TempDir, CapabilityContext) {
    let body = seen_body();
    let mut files = vec![(SEEN, body.as_str())];
    files.extend_from_slice(others);
    workspace(&files)
}

/// The first look at [`SEEN`] through `tool` (`read`, or a borrowed name for
/// it): every line of it is new.
fn first_look(tool: &str) -> Vec<StreamEvent> {
    call_turn("look", tool, &read_args(SEEN))
}

/// The `i`th read of lines of [`SEEN`] that the first look returned, asked a
/// different way each time (a range of lines inside the file, never the same
/// call twice): no progress.
fn reread(tool: &str, i: usize) -> Vec<StreamEvent> {
    let args = serde_json::json!({
        "path": SEEN,
        "start_line": 1 + i / 15,
        "end_line": 15 + i % 15,
    });
    call_turn(&format!("rr{i}"), tool, &args.to_string())
}

/// A model that looks at [`SEEN`] and then reads the same lines `rereads`
/// times, each time asked another way.
fn stuck_turns(tool: &str, rereads: usize) -> Vec<Vec<StreamEvent>> {
    std::iter::once(first_look(tool))
        .chain((0..rereads).map(|i| reread(tool, i)))
        .collect()
}

/// The refusal of a read of lines already returned, after `made` calls in a
/// row that found nothing new, whole.
fn no_progress_refusal(made: usize) -> String {
    format!(
        "you already have this, so it was not run: your last {made} read and search calls \
         found nothing new. Read something you have not seen yet, or answer with what you have."
    )
}

/// The refusal of every read and search once the streak reached the stop.
fn gathering_stopped_refusal(made: usize) -> String {
    format!(
        "read and search calls are off for now: your last {made} found nothing new. Answer \
         with what you have, or make a change."
    )
}

/// The one notice at two thirds of the limit, whole.
fn budget_notice_text() -> String {
    let made = NO_PROGRESS_NOTICE_AT;
    let left = NO_PROGRESS_LIMIT - made;
    format!(
        "Your last {made} read and search calls gave you nothing new; {left} more like them \
         will run. Read something you have not seen yet, or answer with what you have."
    )
}

/// How many messages of `request` carry the gathering notice.
fn notices_in(request: &CompletionRequest) -> usize {
    request
        .messages
        .iter()
        .filter(|message| {
            message.role == Role::User && message.text_content().contains(&budget_notice_text())
        })
        .count()
}

/// Whether `request` offers the `read` tool.
fn offers_read(request: &CompletionRequest) -> bool {
    request.tools.iter().any(|tool| tool.name == "read")
}

/// A reply of `text` that ends with `stop` and carries no tool call.
fn stop_turn(text: &str, stop: StopReason) -> Vec<StreamEvent> {
    let mut frames = Vec::new();
    if !text.is_empty() {
        frames.push(StreamEvent::TextDelta(text.into()));
    }
    frames.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(stop),
    });
    frames
}

/// How many messages of `request` carry a stall nudge.
fn stall_nudges(request: &CompletionRequest) -> usize {
    request
        .messages
        .iter()
        .filter(|message| {
            message.role == Role::User && message.text_content().contains("nothing ran")
        })
        .count()
}

/// Run `turns` against a notes workspace and return the result and every
/// request the model received.
async fn run_stall(turns: Vec<Vec<StreamEvent>>) -> (RunResult<String>, Vec<CompletionRequest>) {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();
    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what is in notes.md?"))
        .await
        .expect("the run ends");
    let requests = requests.lock().unwrap().clone();
    (result, requests)
}

/// A context in a fresh workspace (holding `notes.md`) whose session journals
/// its events, and the journal's layout. Memory's home is a folder inside
/// the workspace, so both go when the workspace does.
fn journaled_workspace(
    session_id: &str,
) -> (
    tempfile::TempDir,
    CapabilityContext,
    capabilities_core::SessionLayout,
) {
    let (dir, mut ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let memory: Arc<dyn capabilities_core::SessionMemory> = Arc::new(
        capability_memory::FileMemory::at(dir.path().join(".memory-home")),
    );
    let layout = memory.layout(session_id).expect("valid test session id");
    ctx.session.id = Arc::from(session_id);
    ctx.session.memory = Some(memory);
    (dir, ctx, layout)
}

/// The summaries of every `kind` event the session journaled, in order.
fn journaled(
    dir: &tempfile::TempDir,
    layout: &capabilities_core::SessionLayout,
    kind: history::HistoryKind,
) -> Vec<String> {
    history::read_events_nofollow(dir.path(), layout)
        .expect("journal should be readable")
        .into_iter()
        .filter(|event| event.kind == kind)
        .map(|event| event.summary.unwrap_or_default())
        .collect()
}

/// [`run_reasoning`] on a scripted model the test prepared.
async fn run_reasoning_on(model: ScriptedModel) -> (RunResult<String>, Vec<CompletionRequest>) {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let requests = model.requests.clone();
    let effort = LiveSetting::new("effort", vec!["low", "high"], "high");
    let result = runner_with_effort(model, &dir, Vec::new(), Some(effort))
        .run_request(ctx, RunRequest::prompt("explain notes.md"))
        .await
        .expect("the run ends");
    let requests = requests.lock().unwrap().clone();
    (result, requests)
}

/// A reply whose stream breaks in the middle of a tool call: some text, then
/// the call's start and half its arguments.
fn broken_call_turn(text: &str, id: &str, name: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::TextDelta(text.into()),
        StreamEvent::ToolCallStart {
            id: id.into(),
            name: name.into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: id.into(),
            fragment: r#"{"path": "no"#.into(),
        },
    ]
}

/// What oMLX sends when the model quotes a tool-call tag in its answer: the
/// text, a whole call the model never made, and no closing frame.
fn quoted_call_turn(text: &str) -> Vec<StreamEvent> {
    quoted_call_to(text, "NAME")
}

/// [`quoted_call_turn`] with the quoted tag naming `name`.
fn quoted_call_to(text: &str, name: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::TextDelta(text.into()),
        StreamEvent::ToolCallStart {
            id: "q1".into(),
            name: name.into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "q1".into(),
            fragment: r#"{"KEY": "VALUE"}"#.into(),
        },
    ]
}

/// The error oMLX ends a stream with when a call in the model's output did
/// not parse, as it sends it.
const BROKEN_CALL: (&str, &str) = (
    "invalid_tool_call",
    "Model output contains an unrecoverable tool call.",
);

/// How a request ended, as the run said it: its ending, usage, whether the
/// server reported the usage, and what a broken stream held.
type EndSaid = (RequestEnding, Usage, bool, Option<StreamBreak>);

/// Run `model` for one turn and fold what the run said as a session does:
/// through the forwarder into the reducer. How the turn ended, the turn's
/// requests' ends as the run said them, and the reducer holding the turn
/// ended.
async fn run_and_fold(
    model: ScriptedModel,
) -> (RunEnd<String>, Vec<EndSaid>, crate::turn::Transcript) {
    use crate::turn::{Transcript, UserMessage};
    use crate::AgentEvent;

    let (workspace_dir, ctx) = workspace(&[]);
    let (events_tx, mut events_rx) = mpsc::channel(4096);
    let result = runner(model, &workspace_dir)
        .run_request(
            ctx,
            RunRequest::prompt("describe the project").events(events_tx),
        )
        .await
        .expect("a broken stream ends the turn, not in an error");
    let mut run_events = Vec::new();
    while let Ok(event) = events_rx.try_recv() {
        run_events.push(event);
    }
    let ends = run_events
        .iter()
        .filter_map(|event| match event {
            RunEvent::RequestEnd {
                ending,
                usage,
                usage_reported,
                broke,
                ..
            } => Some((*ending, usage.clone(), *usage_reported, broke.clone())),
            _ => None,
        })
        .collect();
    let (forward_tx, mut forward_rx) = mpsc::channel(4096);
    let (replay_tx, replay_rx) = mpsc::channel(4096);
    for event in run_events {
        replay_tx.send(event).await.expect("the forwarder's input");
    }
    drop(replay_tx);
    crate::op_loop::forward_agent_events(replay_rx, forward_tx).await;
    let mut live = Transcript::new();
    live.begin(Some(UserMessage {
        text: "describe the project".into(),
        verb_len: None,
    }));
    while let Some(event) = forward_rx.recv().await {
        live.apply(&event);
    }
    live.apply(&AgentEvent::Done {
        input_tokens: 0,
        output_tokens: 0,
    });
    live.apply(&AgentEvent::TurnIdle);
    (result.end, ends, live)
}

/// The first request of turn 1 of `trace`'s facts, by name.
fn request_facts_of(
    trace: &crate::turn::trace::Trace,
    request: usize,
) -> Vec<crate::turn::trace::Fact> {
    let turn = &trace.turns[0];
    let node = turn
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, crate::turn::trace::NodeKind::Request(_)))
        .nth(request)
        .expect("the request");
    FactReader::at(turn, chrono::FixedOffset::east_opt(0).expect("UTC")).request(node)
}

fn fact_of(facts: &[crate::turn::trace::Fact], name: &str) -> String {
    facts
        .iter()
        .find(|fact| fact.name == name)
        .unwrap_or_else(|| panic!("a `{name}` fact in {facts:?}"))
        .value
        .clone()
}

/// The context the capabilities added at the end of `request`: what its last
/// message holds inside the `context` label, after a blank line; empty when
/// there is none.
fn tail_of(request: &CompletionRequest) -> String {
    let text = request
        .messages
        .last()
        .map(Message::text_content)
        .unwrap_or_default();
    let open = format!("{}\n", capabilities_core::TAIL_CONTEXT_OPEN);
    let close = format!("\n{}", capabilities_core::TAIL_CONTEXT_CLOSE);
    text.split_once(&open)
        .map(|(_, tail)| {
            let tail = tail.strip_suffix(&close).unwrap_or(tail);
            format!("\n\n{tail}")
        })
        .unwrap_or_default()
}

mod alias_gates;
mod broken_calls;
mod cut_and_repeat;
mod cut_replies;
mod gap_nudges;
mod gathering;
mod guard_texts;
mod guide_guard;
mod held_calls;
mod jobs;
mod key_reads;
mod missing_file_answers;
mod nested_worktrees;
mod notices;
mod nudges;
mod poisoned_results;
mod reasoning;
mod recovery;
mod repeat_reads;
mod session_image;
mod shedding;
mod shell_reads;
mod stable_prefix;
mod stalls;
mod stream_trace;
mod text_calls;
mod tool_results;
mod undecodable_args;
mod unverified_claims;
mod url_guard;

/// Four 2 KB notes to read, one per call, then an answer.
fn four_reads() -> (Vec<(String, String)>, Vec<Vec<StreamEvent>>) {
    let files: Vec<(String, String)> = (1..=4)
        .map(|n| {
            let mut body = String::new();
            for line in 0..64 {
                let _ = writeln!(body, "note {n} line {line:02}: {}", "x".repeat(16));
            }
            (format!("note{n}.md"), body)
        })
        .collect();
    let mut turns: Vec<Vec<StreamEvent>> = files
        .iter()
        .enumerate()
        .map(|(i, (name, _))| call_turn(&format!("r{i}"), "read", &read_args(name)))
        .collect();
    turns.push(text_turn("Read them all."));
    (files, turns)
}

fn workspace_of(files: &[(String, String)]) -> (tempfile::TempDir, CapabilityContext) {
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_str()))
        .collect();
    workspace(&refs)
}

/// The estimate of each request a scripted model received.
fn estimates(requests: &Arc<Mutex<Vec<CompletionRequest>>>) -> Vec<usize> {
    requests
        .lock()
        .unwrap()
        .iter()
        .map(|sent| request::post_hook_request_tokens(&sent.messages, &sent.tools))
        .collect()
}

fn stubbed(request: &CompletionRequest) -> bool {
    request
        .messages
        .iter()
        .flat_map(|message| &message.parts)
        .any(|part| {
            matches!(part, Part::ToolResult { content, .. }
                if content.starts_with("[earlier tool output elided"))
        })
}
