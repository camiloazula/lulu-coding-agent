//! The client-side thinking cut-off: a stream that thinks past its
//! limit is stopped and the half-reply is dropped (nothing of it is recorded,
//! no tool call it had begun is left in the history). On an engine whose
//! thinking can be turned off the plan's allowance is the limit and the run
//! asks again with reasoning off; on any other request the limit is the
//! backstop (three quarters of the plan's reply, or the request's `max_tokens`
//! where that is less) and the model is told.
use std::fmt::Write as _;

use model::{Message, Part, Reasoning, ToolChoice};

use crate::{IncompleteReason, ThinkingRecovery};

use super::jittery_thought::fresh_prose;
use super::*;

mod after_cut;
mod cut;
mod limits;

/// A window small enough that the plan's thinking allowance is 512 tokens
/// (a 2,048-token reply and a quarter of it), which the run counts at the
/// prose rate: 2,048 bytes of thinking.
const WINDOW: usize = 8_192;
const ALLOWANCE_TOKENS: usize = 512;

/// `bytes` bytes of thinking, in chunks, as a model streams it: words that
/// are never said twice (a thought that repeats is cut by the repeat watch,
/// which these tests leave alone), each chunk padded with spaces to 256 bytes.
pub(super) fn thinking(bytes: usize) -> Vec<StreamEvent> {
    (0..bytes / 256)
        .map(|chunk| StreamEvent::ThinkingDelta(format!("{:<256}", fresh_prose(chunk * 36, 36))))
        .collect()
}

/// A turn that thinks `bytes`, then answers.
pub(super) fn thinks_then_answers(bytes: usize, answer: &str) -> Vec<StreamEvent> {
    let mut turn = thinking(bytes);
    turn.extend(text_turn(answer));
    turn
}

pub(super) struct Run {
    pub(super) result: RunResult<String>,
    pub(super) requests: Vec<CompletionRequest>,
    pub(super) events: Vec<RunEvent<String>>,
}

/// Run `turns` on an engine with an off switch.
async fn run(turns: Vec<Vec<StreamEvent>>) -> Run {
    run_on(off_switch_profile(), turns).await
}

/// Run `turns` on a small window at effort `high` with a `read_big` tool, on
/// an engine with `profile`.
async fn run_on(profile: model::EngineProfile, turns: Vec<Vec<StreamEvent>>) -> Run {
    run_model(
        ScriptedModel::new(turns)
            .with_context_window(WINDOW)
            .with_engine_profile(profile),
    )
    .await
}

/// Run the scripted `model` the way [`run_on`] does.
async fn run_model(model: ScriptedModel) -> Run {
    run_model_after(model, &[]).await
}

/// Run the scripted `model` after the conversation `history`.
async fn run_model_after(model: ScriptedModel, history: &[Message]) -> Run {
    run_model_with_effort(
        model,
        history,
        LiveSetting::new("effort", vec!["low", "high"], "high"),
        None,
    )
    .await
}

/// What a test does each time the model's `read_big` call runs: with the
/// session's context and the call's number (0-based).
pub(super) type OnRead = Arc<dyn Fn(&CapabilityContext, usize) + Send + Sync>;

/// Run the scripted `model` after `history` with the effort setting `effort`
/// (whose current value is the session's level), and `on_read`, if any, called
/// with the session's state each time the model's `read_big` call runs: a
/// stand-in for the person choosing `/effort` mid-turn.
pub(super) async fn run_model_with_effort(
    model: ScriptedModel,
    history: &[Message],
    effort: LiveSetting,
    on_read: Option<OnRead>,
) -> Run {
    let requests = model.requests.clone();
    let reads = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut builder = Runner::<CapabilityContext, String>::builder();
    if on_read.is_some() {
        // A session is what holds a `/effort` chosen mid-turn.
        builder = builder.capabilities(Vec::new());
    }
    let agent = Arc::new(
        builder
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .effort(effort)
            .tool(
                Tool::from_def(
                    ToolDef::new(
                        "read_big",
                        "reads a file",
                        serde_json::json!({"type":"object","properties":{}}),
                    ),
                    move |ctx: CapabilityContext, _args: serde_json::Value| {
                        let nth = reads.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        if let Some(on_read) = &on_read {
                            on_read(&ctx, nth);
                        }
                        async { Ok::<String, String>("file contents".to_string()) }
                    },
                )
                .read_only(),
            )
            .build()
            .expect("test agent has a model"),
    );
    let (tx, mut rx) = mpsc::channel(256);
    let result = agent
        .run_request(
            CapabilityContext::detached(),
            RunRequest::prompt("go").history(history).events(tx),
        )
        .await
        .expect("the run ends");
    let mut events = Vec::new();
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    let requests = requests.lock().unwrap().clone();
    Run {
        result,
        requests,
        events,
    }
}

pub(super) fn cuts(run: &Run) -> Vec<(usize, usize)> {
    run.events
        .iter()
        .filter_map(|event| match event {
            RunEvent::ThinkingCut { thought, limit, .. } => Some((*thought, *limit)),
            _ => None,
        })
        .collect()
}

/// What the model is told in `request` about its thinking being stopped.
pub(super) fn told_in(request: &CompletionRequest) -> Vec<String> {
    request
        .messages
        .iter()
        .filter(|message| message.role == Role::User)
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::Text { content } if content.contains("kind=\"thinking_stopped\"") => {
                Some(content.to_string())
            }
            _ => None,
        })
        .collect()
}

/// How the run went on after each thinking stop, in order.
pub(super) fn recoveries(run: &Run) -> Vec<ThinkingRecovery> {
    run.events
        .iter()
        .filter_map(|event| match event {
            RunEvent::ThinkingCut { recovery, .. } | RunEvent::ThinkingRepeat { recovery, .. } => {
                Some(*recovery)
            }
            _ => None,
        })
        .collect()
}

/// Thinking that does not repeat, `bytes` of it, in lines.
pub(super) fn varied_thinking(bytes: usize) -> Vec<StreamEvent> {
    let mut thought = String::new();
    let mut line = 0_u32;
    while thought.len() < bytes {
        let _ = writeln!(
            thought,
            "case {line} weighs the options: {:x}",
            line.wrapping_mul(2_654_435_761)
        );
        line += 1;
    }
    thought.truncate(bytes);
    vec![StreamEvent::ThinkingDelta(thought)]
}
