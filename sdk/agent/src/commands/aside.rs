//! The side agent that answers `/aside` (design spec §9.17), for every
//! frontend.
//!
//! An aside is a question about the conversation, asked while a turn may be
//! running, whose answer must not enter the conversation. So it is not an op
//! of the session's agent: it is a second, tool-less agent built for the one
//! question on the SDK's stateless path ([`crate::Agent::builder`], then
//! [`AgentBundle::runner`] over the saved transcript, as `examples/http-host`
//! drives it). That path is the real request cycle, so the aside gets what a
//! turn gets, for free: the context budget and its "context full" floor,
//! redaction, the session's provider settings, and whatever capabilities the
//! client adds (the sanitizer on the answer: `sdk/agent` depends on no
//! capability, so the client hands it to [`builder`]). It never enters the
//! session agent's op queue, so it cannot hold up an approval or a `Cancel`,
//! and nothing it does is saved.
//!
//! It is built for each aside from the settings of the moment, so it always
//! follows `/model` and a config reload, with nothing to keep in sync.

use std::sync::Arc;

use capabilities_core::{MemoryError, SessionMemory};

use crate::{
    Agent, AgentBuilder, AgentBundle, BundleBuildError, Config, Message, ModelRef, RunEnd,
    RunError, RunRequest, TurnIncomplete,
};

mod card;

pub use card::{AsideStatus, Asides, Card};

/// The side agent's whole system prompt: the one-line definition, with the
/// agent's instruction list (which is about calling tools) left out. A small
/// model follows the prompt over the question, so the prompt says what the
/// question will not have to.
pub const PROMPT: &str = "\
You are LULU, answering a side question about the conversation so far. The \
conversation above is the user's work with a coding agent; the question is an \
aside, asked while that work goes on. Answer it briefly and directly, from the \
conversation and what you know. You have no tools: do not call any, and do not \
offer to run, read or change anything. Your answer is shown once and is not \
kept in the conversation.";

/// The question as the card shows it and as the side agent is asked it, or
/// `None` when nothing was asked: the words as typed, trimmed, and what any
/// pasted chip in them stands for (`expand`); a chip of blank lines asks
/// nothing. Every frontend splits `/aside <question>` this way.
#[must_use]
pub fn question_pair(
    question: &str,
    expand: impl FnOnce(&str) -> String,
) -> Option<(String, String)> {
    let shown = question.trim();
    if shown.is_empty() {
        return None;
    }
    let asked = expand(shown).trim().to_string();
    if asked.is_empty() {
        return None;
    }
    Some((shown.to_string(), asked))
}

/// Everything of the side agent but its model: `cfg`'s providers and settings
/// with the aside's prompt, no tools, and the client's `sanitizer_capability`
/// (`capability_sanitizer::register()`) so the answer is cleaned like a
/// turn's. The sanitizer is a capability, which the SDK may not depend on, so
/// each client hands it in; taking it here means no aside is built without
/// one.
pub fn builder(
    cfg: &Config,
    sanitizer_capability: Arc<dyn capabilities_core::Capability>,
) -> AgentBuilder {
    Agent::builder()
        .config(aside_config(cfg))
        .capability_arc(sanitizer_capability)
}

/// `cfg` with the aside's prompt in place of the agent's definition and
/// instructions (empty instructions leave the definition on its own); the
/// providers and the model settings are the session's. The slot picks are the
/// session's capabilities': the side agent has only the sanitizer, so a pick
/// for a slot it does not have is no stale config there, and is dropped.
fn aside_config(cfg: &Config) -> Config {
    Config {
        system_prompt: Some(PROMPT.to_string()),
        instructions: Some(String::new()),
        capability_slots: std::collections::HashMap::new(),
        ..cfg.clone()
    }
}

/// Why an aside has no answer. The words are what its card says.
#[derive(Debug, thiserror::Error)]
pub enum AsideError {
    /// No model is selected to ask.
    #[error("No model is selected. Choose one with /model.")]
    NoModel,
    /// The conversation saved under the session could not be read.
    #[error("The conversation could not be read: {error}")]
    Transcript { error: MemoryError },
    /// The side agent could not be assembled.
    #[error("The aside's agent could not be built: {error}")]
    Build { error: BundleBuildError },
    /// The run failed.
    #[error("The aside could not be answered: {error}")]
    Run { error: RunError },
    /// The model answered with nothing.
    #[error("The model gave no answer.")]
    NoAnswer,
    /// The run stopped before an answer, in the notice a turn's would get.
    #[error("{}", .0.notice())]
    Incomplete(TurnIncomplete),
    /// The model called a tool, and the side agent has none.
    #[error("The model tried to call a tool instead of answering.")]
    ToolCall,
}

/// The side agent for one aside on `model`, from `side` ([`builder`] with
/// the client's capabilities).
///
/// # Errors
/// The bundle cannot be assembled (a provider the config does not describe).
pub fn side_agent(side: AgentBuilder, model: ModelRef) -> Result<AgentBundle, AsideError> {
    side.model(model)
        .build()
        .map_err(|error| AsideError::Build { error })
}

/// Ask `question` of `bundle` over `history`, and shut the agent down.
///
/// # Errors
/// The run failed, stopped before answering, or answered nothing.
pub async fn answer(
    bundle: &AgentBundle,
    history: &[Message],
    question: &str,
) -> Result<String, AsideError> {
    let run = bundle
        .runner
        .run_request(
            bundle.stateless_context(),
            RunRequest::prompt(question).history(history),
        )
        .await;
    bundle.shutdown(crate::ShutdownBoundary::Aside).await;
    let run = run.map_err(|error| AsideError::Run { error })?;
    match run.end {
        RunEnd::Output(text) => {
            let text = text.trim();
            if text.is_empty() {
                Err(AsideError::NoAnswer)
            } else {
                Ok(text.to_string())
            }
        }
        RunEnd::Incomplete(ending) => Err(AsideError::Incomplete(ending)),
        // There are no tools to defer on.
        RunEnd::Deferred(_) => Err(AsideError::ToolCall),
    }
}

/// `/aside`: the conversation saved under `session_id` (none yet: an empty
/// one), the side agent from `side` on `model`, its answer.
///
/// # Errors
/// No model is selected, the transcript cannot be read, or [`answer`] fails.
pub async fn ask(
    side: AgentBuilder,
    model: Option<ModelRef>,
    memory: Arc<dyn SessionMemory>,
    session_id: &str,
    question: &str,
) -> Result<String, AsideError> {
    let Some(model) = model else {
        return Err(AsideError::NoModel);
    };
    let history = if session_id.is_empty() {
        Vec::new()
    } else {
        match memory.load_transcript(session_id).await {
            Ok(history) => history,
            Err(MemoryError::NotFound(_)) => Vec::new(),
            Err(error) => return Err(AsideError::Transcript { error }),
        }
    };
    let bundle = side_agent(side, model)?;
    answer(&bundle, &history, question).await
}

#[cfg(test)]
mod tests;
