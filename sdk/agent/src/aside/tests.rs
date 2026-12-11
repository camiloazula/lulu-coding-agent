use std::sync::{Arc, Mutex, PoisonError};

use model::Model;

use super::*;
use crate::ProviderName;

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
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "scripted"
    }

    fn limits(&self) -> model::ModelLimits {
        model::ModelLimits::with_window(self.window, model::LimitSource::Engine)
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
    builder(&Config::default(), capability_sanitizer::register())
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
    assert!(prompt.starts_with(PROMPT), "{prompt}");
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

/// The warnings the test process logged, read by what they name: the one
/// subscriber of the process (a build logs on the thread that builds, but
/// another test's callsite visit must not decide what this one sees).
mod warned {
    use std::fmt::Debug;
    use std::sync::{Mutex, OnceLock, PoisonError};

    use tracing::field::{Field, Visit};
    use tracing_subscriber::layer::{Context, SubscriberExt as _};
    use tracing_subscriber::Layer;

    static LINES: Mutex<Vec<String>> = Mutex::new(Vec::new());

    struct Message(String);

    impl Visit for Message {
        fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
            if field.name() == "message" {
                self.0 = format!("{value:?}");
            }
        }
    }

    struct Capture;

    impl<S: tracing::Subscriber> Layer<S> for Capture {
        fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
            // Only warnings are kept, so the capture does not grow with every
            // debug event of every test.
            if *event.metadata().level() == tracing::Level::WARN {
                let mut message = Message(String::new());
                event.record(&mut message);
                LINES
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(message.0);
            }
        }
    }

    pub(super) fn install() {
        static ONCE: OnceLock<()> = OnceLock::new();
        ONCE.get_or_init(|| {
            tracing::subscriber::set_global_default(tracing_subscriber::registry().with(Capture))
                .expect("no other test installs a global subscriber");
        });
    }

    pub(super) fn naming(word: &str) -> Vec<String> {
        LINES
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter(|line| line.contains(word))
            .cloned()
            .collect()
    }
}

/// The session's slot picks name capabilities the side agent does not have
/// (it has the sanitizer alone), and a valid pick there is not stale config:
/// building one says nothing, where the session's own config said "remove it".
#[test]
fn a_slot_pick_of_the_session_is_not_warned_about_by_the_side_agent() {
    warned::install();
    let mut cfg = Config::default();
    cfg.set_capability_slot("aside-slot-test", "aside-capability-test");
    cfg.providers
        .entry(ProviderName::openai())
        .or_default()
        .base_url = Some("http://localhost:11434/v1".to_string());
    let model: ModelRef = "openai:test-model".parse().unwrap();

    // The same build with the session's config as it is: the finding is real
    // there, which is what makes the empty line below mean something.
    Agent::builder()
        .config(cfg.clone())
        .capability_arc(capability_sanitizer::register())
        .model(model.clone())
        .build()
        .expect("builds offline");
    assert_eq!(warned::naming("aside-slot-test").len(), 1);

    side_agent(builder(&cfg, capability_sanitizer::register()), model).expect("builds offline");
    assert_eq!(
        warned::naming("aside-slot-test").len(),
        1,
        "the aside adds no line: {:?}",
        warned::naming("aside-slot-test")
    );
}

/// The side agent's bundle is what `side_agent` says: the config's
/// providers with the aside's prompt, one capability, no tools.
#[test]
fn the_side_agent_is_the_sessions_model_with_no_tools() {
    let mut cfg = Config::default();
    cfg.providers
        .entry(ProviderName::openai())
        .or_default()
        .base_url = Some("http://localhost:11434/v1".to_string());
    let model: ModelRef = "openai:test-model".parse().unwrap();

    let bundle = side_agent(
        builder(&cfg, capability_sanitizer::register()),
        model.clone(),
    )
    .expect("builds offline");

    assert_eq!(bundle.model.as_ref(), Some(&model));
    assert_eq!(bundle.capability_count(), 1);
    assert_eq!(bundle.config.system_prompt.as_deref(), Some(PROMPT));
    assert_eq!(
        bundle.config.providers[&ProviderName::openai()]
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
    assert!(error.contains("context full"), "{error}");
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
/// cargo test -p agent --all-features -- --ignored aside_live --nocapture
/// ```
#[tokio::test]
#[ignore = "needs the configured model; run by hand"]
async fn aside_live_answers_from_the_configured_model() {
    let cfg = config::load_config();
    let model = cfg.model.clone().expect("a model in ~/.lulu/config.yaml");
    let bundle = side_agent(builder(&cfg, capability_sanitizer::register()), model)
        .expect("the side agent builds");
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
    let memory =
        capability_memory::MemoryCapability::with_file_backend(dir.path().join("session-records"));
    let store: Arc<dyn SessionMemory> = memory.handle();
    let cfg = Config::default();

    let refused = ask(
        builder(&cfg, capability_sanitizer::register()),
        None,
        Arc::clone(&store),
        "s-1",
        "why?",
    )
    .await;
    assert_eq!(
        refused,
        Err("No model is selected. Choose one with /model.".to_string())
    );

    // An id nothing was saved under is an empty conversation; the
    // unconfigured provider then refuses the request, not the read.
    let unsaved = ask(
        builder(&cfg, capability_sanitizer::register()),
        Some("openai:test-model".parse().unwrap()),
        store,
        "never-saved",
        "why?",
    )
    .await;
    let error = unsaved.expect_err("no provider is configured");
    assert!(
        error.starts_with("The aside could not be answered:"),
        "{error}"
    );
}

/// The card shows the words as typed; the side agent is asked what a pasted
/// chip in them stands for, and a question with nothing in it asks nothing.
#[test]
fn a_question_is_split_into_what_is_shown_and_what_is_asked() {
    let expand = |text: &str| text.replace("[Pasted #1]", "line 1\nline 2");
    assert_eq!(
        question_pair("  what is [Pasted #1]?  ", expand),
        Some((
            "what is [Pasted #1]?".to_string(),
            "what is line 1\nline 2?".to_string()
        ))
    );
    assert_eq!(question_pair("   ", expand), None);
    assert_eq!(
        question_pair("[Pasted #1]", |_| "\n\n".to_string()),
        None,
        "a paste of blank lines asks nothing"
    );
}
