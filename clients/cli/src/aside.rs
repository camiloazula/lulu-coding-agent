//! The side agent that answers `/aside` (design spec §9.17).
//!
//! An aside is a question about the conversation, asked while a turn may be
//! running, whose answer must not enter the conversation. So it is not an op
//! of the session's agent: it is a second, tool-less agent built for the one
//! question on the SDK's stateless path (`agent::Agent::builder`, then
//! `AgentBundle::runner` over the saved transcript, as `examples/http-host`
//! drives it). That path is the real request cycle, so the aside gets what a
//! turn gets, for free: the context budget and its hard-window floor,
//! redaction, the session's provider settings, and the sanitizer on the
//! answer. It never enters the main agent's op queue, so it cannot hold up
//! an approval or a `Cancel`, and nothing it does is saved.
//!
//! It is built for each aside from the settings of the moment, so it always
//! follows `/model` and a config reload, with nothing to keep in sync.

use std::sync::Arc;

use agent::capabilities_core::{MemoryError, SessionMemory};
use agent::{Agent, AgentBuilder, AgentBundle, Config, Message, ModelRef, RunEnd};

/// The side agent's whole system prompt: the one-line definition, with the
/// agent's instruction list (which is about calling tools) left out. A small
/// model follows the prompt over the question, so the prompt says what the
/// question will not have to.
pub(crate) const ASIDE_PROMPT: &str = "\
You are LULU, answering a side question about the conversation so far. The \
conversation above is the user's work with a coding agent; the question is an \
aside, asked while that work goes on. Answer it briefly and directly, from the \
conversation and what you know. You have no tools: do not call any, and do not \
offer to run, read or change anything. Your answer is shown once and is not \
kept in the conversation.";

/// The agent for one aside: `cfg`'s providers and settings with `model`,
/// the aside's own prompt, no tools, and the sanitizer on its answer.
///
/// # Errors
/// The bundle cannot be assembled (a provider the config does not describe).
pub(crate) fn side_agent(cfg: &Config, model: ModelRef) -> Result<AgentBundle, String> {
    side_agent_builder(cfg)
        .model(model)
        .build()
        .map_err(|error| format!("The aside's agent could not be built: {error}"))
}

/// Everything of the side agent but its model: the aside's config and the
/// sanitizer, no tools. The tests put a scripted model on it.
fn side_agent_builder(cfg: &Config) -> AgentBuilder {
    Agent::builder()
        .config(aside_config(cfg))
        .capability_arc(capability_sanitizer::register())
}

/// `cfg` with the aside's prompt in place of the agent's definition and
/// instructions (empty instructions leave the definition on its own); the
/// providers and the model settings are the session's.
fn aside_config(cfg: &Config) -> Config {
    Config {
        system_prompt: Some(ASIDE_PROMPT.to_string()),
        instructions: Some(String::new()),
        ..cfg.clone()
    }
}

/// Ask `question` of `bundle` over `history`, and shut the agent down.
///
/// # Errors
/// The run failed, stopped before answering, or answered nothing.
pub(crate) async fn answer(
    bundle: &AgentBundle,
    history: &[Message],
    question: &str,
) -> Result<String, String> {
    let run = bundle
        .runner
        .run(bundle.stateless_context(), question, history)
        .await;
    bundle.shutdown("aside").await;
    let run = run.map_err(|error| format!("The aside could not be answered: {error}"))?;
    match run.end {
        RunEnd::Output(text) => {
            let text = text.trim();
            if text.is_empty() {
                Err("The model gave no answer.".to_string())
            } else {
                Ok(text.to_string())
            }
        }
        RunEnd::Incomplete(ending) => Err(ending.notice()),
        // There are no tools to defer on.
        RunEnd::Deferred(_) => {
            Err("The model tried to call a tool instead of answering.".to_string())
        }
    }
}

/// `/aside`: the conversation saved under `session_id` (none yet: an empty
/// one), a side agent on `model`, its answer.
///
/// # Errors
/// No model is selected, the transcript cannot be read, or [`answer`] fails.
pub(crate) async fn ask(
    cfg: Arc<Config>,
    model: Option<ModelRef>,
    memory: Arc<dyn SessionMemory>,
    session_id: String,
    question: String,
) -> Result<String, String> {
    let Some(model) = model else {
        return Err("No model is selected. Choose one with /model.".to_string());
    };
    let history = if session_id.is_empty() {
        Vec::new()
    } else {
        match memory.load_transcript(&session_id).await {
            Ok(history) => history,
            Err(MemoryError::NotFound(_)) => Vec::new(),
            Err(error) => return Err(format!("The conversation could not be read: {error}")),
        }
    };
    let bundle = side_agent(&cfg, model)?;
    answer(&bundle, &history, &question).await
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};

    use agent::model::{self, Model};

    use super::*;

    /// A model that records every request and answers `reply` to each,
    /// reporting a `window` of tokens.
    struct Scripted {
        reply: &'static str,
        window: usize,
        requests: Arc<Mutex<Vec<model::CompletionRequest>>>,
    }

    impl Scripted {
        fn new(
            reply: &'static str,
            window: usize,
        ) -> (Arc<Self>, Arc<Mutex<Vec<model::CompletionRequest>>>) {
            let requests = Arc::new(Mutex::new(Vec::new()));
            let model = Arc::new(Self {
                reply,
                window,
                requests: Arc::clone(&requests),
            });
            (model, requests)
        }
    }

    #[async_trait::async_trait]
    impl Model for Scripted {
        #[allow(clippy::unnecessary_literal_bound)]
        fn name(&self) -> &str {
            "scripted"
        }

        fn context_window_tokens(&self) -> usize {
            self.window
        }

        async fn complete(
            &self,
            req: model::CompletionRequest,
        ) -> Result<model::CompletionResponse, model::ModelError> {
            self.record(req);
            Ok(model::CompletionResponse {
                message: Message::assistant_text(self.reply),
                usage: model::Usage::default(),
                stop_reason: model::StopReason::EndTurn,
            })
        }

        fn stream(&self, req: model::CompletionRequest) -> model::BoxStream {
            self.record(req);
            Box::pin(futures::stream::iter(vec![
                Ok(model::StreamEvent::TextDelta(self.reply.to_string())),
                Ok(model::StreamEvent::Done {
                    usage: model::Usage::default(),
                    stop: Some(model::StopReason::EndTurn),
                }),
            ]))
        }
    }

    impl Scripted {
        fn record(&self, req: model::CompletionRequest) {
            self.requests
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(req);
        }
    }

    /// A side agent on `model`, as [`side_agent`] builds one but with the
    /// caller's model in place of a resolved provider client.
    fn scripted_agent(model: Arc<Scripted>) -> AgentBundle {
        side_agent_builder(&Config::default())
            .model_impl(model)
            .build()
            .expect("the side agent builds")
    }

    fn last_request(requests: &Mutex<Vec<model::CompletionRequest>>) -> model::CompletionRequest {
        requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .last()
            .cloned()
            .expect("the model was asked")
    }

    /// The request is the aside's: its own short prompt and no tools, the
    /// saved conversation, then the question. The answer comes back trimmed.
    #[tokio::test]
    async fn an_aside_asks_with_its_own_prompt_no_tools_and_the_history() {
        let (model, requests) = Scripted::new("  It skips the hooks.  ", 0);
        let bundle = scripted_agent(model);
        let history = vec![
            Message::user("commit the change"),
            Message::assistant_text("Done."),
        ];

        let answer = answer(&bundle, &history, "what does --no-verify do?").await;

        assert_eq!(answer, Ok("It skips the hooks.".to_string()));
        let request = last_request(&requests);
        assert!(request.tools.is_empty(), "no tools");
        let system = request.messages.first().expect("a system message");
        assert_eq!(system.role, model::Role::System);
        let prompt = system.text_content();
        assert!(prompt.starts_with(ASIDE_PROMPT), "{prompt}");
        assert!(
            !prompt.contains("calling tools"),
            "the agent's tool instructions stay out: {prompt}"
        );
        let texts: Vec<String> = request.messages.iter().map(Message::text_content).collect();
        assert!(texts.iter().any(|text| text == "commit the change"));
        assert_eq!(
            texts.last().map(String::as_str),
            Some("what does --no-verify do?")
        );
    }

    /// The side agent's bundle is what `side_agent` says: the config's
    /// providers with the aside's prompt, one capability, no tools.
    #[test]
    fn the_side_agent_is_the_sessions_model_with_no_tools() {
        let mut cfg = Config::default();
        cfg.providers
            .entry(agent::Provider::OpenAi)
            .or_default()
            .base_url = Some("http://localhost:11434/v1".to_string());
        let model: ModelRef = "openai:test-model".parse().unwrap();

        let bundle = side_agent(&cfg, model.clone()).expect("builds offline");

        assert_eq!(bundle.model.as_ref(), Some(&model));
        assert_eq!(bundle.capability_count(), 1);
        assert_eq!(bundle.config.system_prompt.as_deref(), Some(ASIDE_PROMPT));
        assert_eq!(
            bundle.config.providers[&agent::Provider::OpenAi]
                .base_url
                .as_deref(),
            Some("http://localhost:11434/v1")
        );
        assert!(bundle.storage().is_none(), "nothing is stored");
    }

    /// The answer goes through the sanitizer like a turn's: what the model
    /// wrote reaches a terminal with no escape sequence in it.
    #[tokio::test]
    async fn the_answer_is_cleaned_before_it_is_shown() {
        let (model, _requests) = Scripted::new("fine\u{1b}[31m red\u{1b}[0m\u{7}", 0);
        let bundle = scripted_agent(model);

        let answer = answer(&bundle, &[], "colour?").await.expect("answers");

        assert!(!answer.chars().any(char::is_control), "{answer:?}");
        assert!(answer.contains("fine"), "{answer}");
    }

    /// A conversation the model's window cannot hold is refused with the
    /// request cycle's words, before the provider is asked.
    #[tokio::test]
    async fn a_conversation_over_the_window_is_refused_before_the_model() {
        let (model, requests) = Scripted::new("never", 64);
        let bundle = scripted_agent(model);
        let history = vec![
            Message::user("x".repeat(4_000)),
            Message::assistant_text("y".repeat(4_000)),
        ];

        let answer = answer(&bundle, &history, "what?").await;

        let error = answer.expect_err("refused");
        assert!(error.contains("context window too small"), "{error}");
        assert!(requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .is_empty());
    }

    #[tokio::test]
    async fn an_empty_answer_is_an_error() {
        let (model, _requests) = Scripted::new("   ", 0);
        let bundle = scripted_agent(model);

        assert_eq!(
            answer(&bundle, &[], "?").await,
            Err("The model gave no answer.".to_string())
        );
    }

    /// The side agent on the configured model (`~/.lulu/config.yaml`), by
    /// hand like `just dogfood`; its output goes in the pull request:
    ///
    /// ```text
    /// cargo test -p lulu --all-features -- --ignored aside_live --nocapture
    /// ```
    #[tokio::test]
    #[ignore = "needs the configured model; run by hand"]
    async fn aside_live_answers_from_the_configured_model() {
        let cfg = agent::config::load_config();
        let model = cfg.model.clone().expect("a model in ~/.lulu/config.yaml");
        let bundle = side_agent(&cfg, model).expect("the side agent builds");
        let history = vec![
            Message::user("Add a --json flag to the status command."),
            Message::assistant_text(
                "Done: `lulu status --json` prints the report as JSON; the table stays the \
                 default.",
            ),
        ];

        let answer = answer(
            &bundle,
            &history,
            "In one sentence: what does the --json flag we just added do?",
        )
        .await
        .expect("the model answers");

        println!("\n{answer}\n");
        let lower = answer.to_lowercase();
        assert!(lower.contains("json"), "{answer}");
        assert!(
            !answer.contains("<tool_call>") && !answer.contains("\"name\":"),
            "a text tool call reached the card: {answer}"
        );
    }

    /// `ask` with no model selected, and with an id the store never saved:
    /// the first is refused, the second asks over an empty conversation.
    #[tokio::test]
    async fn ask_refuses_without_a_model_and_reads_a_missing_session_as_empty() {
        let dir = tempfile::tempdir().expect("a temp dir");
        let memory = capability_memory::MemoryCapability::with_file_backend(
            dir.path().join("session-records"),
        );
        let store: Arc<dyn SessionMemory> = memory.handle();
        let cfg = Arc::new(Config::default());

        let refused = ask(
            Arc::clone(&cfg),
            None,
            Arc::clone(&store),
            "s-1".to_string(),
            "why?".to_string(),
        )
        .await;
        assert_eq!(
            refused,
            Err("No model is selected. Choose one with /model.".to_string())
        );

        // An id nothing was saved under is an empty conversation; the
        // unconfigured provider then refuses the request, not the read.
        let unsaved = ask(
            cfg,
            Some("openai:test-model".parse().unwrap()),
            store,
            "never-saved".to_string(),
            "why?".to_string(),
        )
        .await;
        let error = unsaved.expect_err("no provider is configured");
        assert!(
            error.starts_with("The aside could not be answered:"),
            "{error}"
        );
    }
}
