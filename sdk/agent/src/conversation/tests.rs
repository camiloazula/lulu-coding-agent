#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use std::sync::{Arc, Mutex, PoisonError};

use capabilities_core::{Capability, SessionMemory};
use model::{ModelRef, ProviderName};

use super::*;
use crate::Runner;

/// Answers every request with one fixed text. With `count_factor`, it also
/// counts a request as an engine would: that factor times lulu's estimate,
/// each count noted in `counts`.
struct TextModel {
    text: String,
    context_window: usize,
    count_factor: Option<f64>,
    counts: Arc<std::sync::atomic::AtomicU32>,
}

#[async_trait::async_trait]
impl model::Model for TextModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "text-test-model"
    }

    fn engine_profile(&self) -> model::EngineProfile {
        text_model_profile()
    }

    fn limits(&self) -> model::ModelLimits {
        model::ModelLimits::with_window(self.context_window, model::LimitSource::Engine)
    }

    async fn count_tokens(&self, req: &model::CompletionRequest) -> Option<usize> {
        let factor = self.count_factor?;
        self.counts
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let estimate = build_breakdown_from_request(
            &req.messages,
            &req.tools,
            0,
            capabilities_core::budget::WindowPlan::new(0),
            "",
        )
        .used_tokens;
        Some((estimate as f64 * factor).ceil() as usize)
    }

    async fn complete(
        &self,
        _req: model::CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Ok(model::CompletionResponse {
            message: Message::assistant_text(self.text.clone()),
            usage: Usage::default(),
            stop_reason: model::StopReason::EndTurn,
        })
    }

    fn stream(&self, _req: model::CompletionRequest) -> model::BoxStream {
        let events = vec![
            Ok(model::StreamEvent::TextDelta(self.text.clone())),
            Ok(model::StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(model::StopReason::EndTurn),
            }),
        ];
        Box::pin(futures::stream::iter(events))
    }
}

/// A bundle over a temporary workspace whose memory capability keeps its
/// transcripts inside that workspace, never the user's home.
struct Fixture {
    bundle: AgentBundle,
    store: Arc<dyn SessionMemory>,
    workspace: tempfile::TempDir,
}

fn fixture(text: &str, context_window: usize, extra: Vec<Arc<dyn Capability>>) -> Fixture {
    fixture_with(
        TextModel {
            text: text.to_string(),
            context_window,
            count_factor: None,
            counts: Arc::default(),
        },
        extra,
    )
}

fn fixture_with(model: TextModel, extra: Vec<Arc<dyn Capability>>) -> Fixture {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let memory = Arc::new(capability_memory::MemoryCapability::with_file_backend(
        workspace.path().join("session-records"),
    ));
    let store = memory.handle();
    let mut capabilities: Vec<Arc<dyn Capability>> = vec![memory];
    capabilities.extend(extra);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(capabilities)
            .build()
            .expect("test agent has a model"),
    );
    let bundle = AgentBundle::new(
        agent,
        Arc::new(config::Config::default()),
        Some(ModelRef::new(ProviderName::openai(), "text-test-model")),
        None,
        vec![workspace.path().to_path_buf()],
    )
    .expect("test bundle has unambiguous singleton resources");
    Fixture {
        bundle,
        store,
        workspace,
    }
}

fn request(session_id: &str, text: &str) -> TurnRequest {
    TurnRequest {
        session_id: session_id.to_string(),
        run_id: crate::tool_offload::new_run_id(),
        text: text.to_string(),
        images: Vec::new(),
        approval: Arc::new(capabilities_core::DeniedApproval),
        cleanup_tracker: AsyncCleanupTracker::default(),
        retry: false,
    }
}

async fn settle(bundle: &AgentBundle, session_id: &str, text: &str) -> SettledTurn {
    match bundle.run_turn(request(session_id, text), None).await {
        Ok(TurnEnd::Settled(settled)) => settled,
        Ok(TurnEnd::Deferred(_)) => panic!("a text answer does not defer"),
        Err(error) => panic!("the turn runs: {error}"),
    }
}

#[tokio::test]
async fn a_recorded_turn_saves_the_durable_pair_after_the_prior_conversation() {
    let fixture = fixture("the <thinking>hidden</thinking>answer", 128_000, Vec::new());
    let session = "20260925-conversation-pair";
    fixture
        .store
        .save_transcript(
            session,
            &[Message::user("before"), Message::assistant_text("earlier")],
            "m",
            ".",
        )
        .await
        .unwrap();

    let settled = settle(&fixture.bundle, session, "question").await;
    assert_eq!(settled.output(), "the answer", "leaked tags are filtered");
    let record = fixture.bundle.record_turn(settled).await;
    assert!(record.context().used_tokens > 0);
    let saved = fixture.bundle.save_turn(record).await;
    assert_eq!(saved, Some(Ok(session.to_string())));

    let stored = fixture.store.load_transcript(session).await.unwrap();
    let texts: Vec<String> = stored.iter().map(Message::text_content).collect();
    assert_eq!(texts, ["before", "earlier", "question", "the answer"]);
    assert!(stored[2].run_id.is_some(), "the pair keeps its run id");
    assert_eq!(stored[2].run_id, stored[3].run_id);
    assert_eq!(stored[3].conversation_id.as_deref(), Some(session));
}

#[tokio::test]
async fn a_turn_without_a_session_id_is_not_saved() {
    let fixture = fixture("answer", 128_000, Vec::new());
    let settled = settle(&fixture.bundle, "", "question").await;
    let record = fixture.bundle.record_turn(settled).await;
    assert_eq!(fixture.bundle.save_turn(record).await, None);
}

#[tokio::test]
async fn record_turn_spills_an_oversized_answer() {
    let fixture = fixture("", 4_096, Vec::new());
    let workspace = fixture.workspace.path();
    let session_id = "20260702-f4-spill";
    let layout = fixture
        .store
        .layout(session_id)
        .expect("valid test session id");
    let huge = format!("# Big answer\n{}", "detail ".repeat(3_000));
    std::fs::write(workspace.join("source.rs"), "fn observed() {}").unwrap();
    let roots = vec![workspace.to_path_buf()];
    let args = serde_json::json!({"path": "source.rs"});
    let basis = capabilities_core::spill::capture_tool_basis(&roots, "read", &args);
    let provenance = capabilities_core::spill::finish_provenance(
        basis.clone(),
        basis,
        Some(&args),
        "read result",
    );
    let mut observation = history::tool_event_from_result(
        session_id,
        "source-run",
        1,
        "read",
        &args,
        r#"{"code":"ok","summary":"read"}"#,
    );
    observation.provenance = Some(provenance);
    let observation_id = observation.record_id.clone();
    history::append_event_nofollow(workspace, &layout, &observation).unwrap();

    let run: Arc<str> = Arc::from("run-spill");
    let conversation: Arc<str> = Arc::from(session_id);
    let settled = SettledTurn {
        session_id: session_id.to_string(),
        history: Vec::new(),
        text: "expanded user".to_string(),
        images: Vec::new(),
        new_messages: vec![
            Message::user("expanded user").stamped(Some(&run), Some(&conversation)),
            Message::assistant_text(huge.clone()).stamped(Some(&run), Some(&conversation)),
        ],
        output: huge.clone(),
        incomplete: None,
        report: String::new(),
        recovered: false,
        usage: Usage::default(),
    };
    let record = fixture.bundle.record_turn(settled).await;
    assert!(matches!(
        fixture.bundle.save_turn(record).await,
        Some(Ok(_))
    ));

    let saved = fixture
        .store
        .load_transcript(session_id)
        .await
        .expect("saved session should load");
    let durable = saved[1].text_content();
    assert!(durable.starts_with("# Big answer"));
    assert!(durable.contains(".lulu/sessions/20260702-f4-spill/artifacts/answer-"));
    assert!(
        durable.chars().count() < huge.chars().count(),
        "durable response should be the spill view, not the full answer"
    );
    let manifest = std::fs::read_to_string(workspace.join(&layout.manifest)).unwrap();
    let artifact = capabilities_core::spill::parse_manifest(&manifest)
        .pop()
        .unwrap();
    let artifact_provenance = artifact.provenance.unwrap();
    assert_eq!(artifact_provenance.derived_from, vec![observation_id]);
    assert!(matches!(
        artifact_provenance.basis,
        capabilities_core::spill::FreshnessBasis::Dependencies {
            complete: false,
            ..
        }
    ));
}

#[tokio::test]
async fn a_cancelled_turn_is_saved_as_an_interrupted_pair() {
    let fixture = fixture("", 4_096, Vec::new());
    let session_id = "20260708-cancelled-turn";

    let record = fixture
        .bundle
        .record_cancelled_turn(
            session_id,
            "run-cancelled",
            "please refactor the parser",
            Vec::new(),
            None,
        )
        .await
        .expect("an unsaved session reads as empty");
    assert!(matches!(
        fixture.bundle.save_turn(record).await,
        Some(Ok(_))
    ));

    let saved = fixture
        .store
        .load_transcript(session_id)
        .await
        .expect("cancelled turn session should load");
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].text_content(), "please refactor the parser");
    let marker = saved[1].text_content();
    assert!(marker.contains("<turn_cancelled>"));
    assert!(marker.contains("no assistant answer was completed or saved"));
    for message in &saved {
        assert_eq!(message.conversation_id.as_deref(), Some(session_id));
        assert_eq!(message.run_id.as_deref(), Some("run-cancelled"));
    }
}

/// An incomplete turn is saved marked as incomplete: its narration is never
/// stored as the answer, and the pair keeps the run's ids.
#[tokio::test]
async fn an_incomplete_turn_is_saved_marked_not_as_its_narration() {
    let fixture = fixture("", 4_096, Vec::new());
    let session_id = "20260926-incomplete-turn";
    let run: Arc<str> = Arc::from("run-incomplete");
    let conversation: Arc<str> = Arc::from(session_id);
    let narration = "Let me read the remaining crates:";
    let settled = SettledTurn {
        session_id: session_id.to_string(),
        history: Vec::new(),
        text: "what if the acp needs to search the web?".to_string(),
        images: Vec::new(),
        new_messages: vec![
            Message::user("what if the acp needs to search the web?")
                .stamped(Some(&run), Some(&conversation)),
            Message::assistant_text(narration).stamped(Some(&run), Some(&conversation)),
        ],
        output: String::new(),
        incomplete: Some(TurnIncomplete {
            reason: crate::IncompleteReason::Stalled,
            promised: narration.to_string(),
            recovery_spent: false,
        }),
        report: String::new(),
        recovered: false,
        usage: Usage::default(),
    };
    let record = fixture.bundle.record_turn(settled).await;
    assert!(matches!(
        fixture.bundle.save_turn(record).await,
        Some(Ok(_))
    ));

    let saved = fixture
        .store
        .load_transcript(session_id)
        .await
        .expect("incomplete turn session should load");
    assert_eq!(saved.len(), 2);
    let marker = saved[1].text_content();
    assert!(
        marker.starts_with("<turn_incomplete reason=\"stalled\">"),
        "{marker}"
    );
    assert!(marker.contains("No final answer was given"), "{marker}");
    assert!(
        marker.contains(&format!("it said \"{narration}\" but made no tool call")),
        "the marker names the promise, as a fact: {marker}"
    );
    assert!(
        !marker.starts_with(narration),
        "the narration is not stored as the answer"
    );
    assert_eq!(saved[1].run_id.as_deref(), Some("run-incomplete"));
    assert_eq!(saved[1].conversation_id.as_deref(), Some(session_id));
}

/// A turn that ran out of steps is saved with the model's report, trimmed of
/// the blank lines around it, and the marker after it; the stored answer is no
/// longer the marker alone.
#[tokio::test]
async fn a_turn_that_ran_out_of_steps_is_saved_as_its_report_and_the_marker() {
    let fixture = fixture("", 4_096, Vec::new());
    let session_id = "20261206-iteration-cap";
    let run: Arc<str> = Arc::from("run-cap");
    let conversation: Arc<str> = Arc::from(session_id);
    let settled = SettledTurn {
        session_id: session_id.to_string(),
        history: Vec::new(),
        text: "run the checks".to_string(),
        images: Vec::new(),
        new_messages: vec![
            Message::user("run the checks").stamped(Some(&run), Some(&conversation)),
            Message::assistant_text("Fmt and clippy passed.")
                .stamped(Some(&run), Some(&conversation)),
        ],
        output: String::new(),
        incomplete: Some(TurnIncomplete {
            reason: crate::IncompleteReason::IterationCap,
            promised: "100".to_string(),
            recovery_spent: false,
        }),
        report: "\n\nFmt and clippy passed. Tests are still running.\n\n".to_string(),
        recovered: false,
        usage: Usage::default(),
    };
    let record = fixture.bundle.record_turn(settled).await;
    assert!(matches!(
        fixture.bundle.save_turn(record).await,
        Some(Ok(_))
    ));
    let saved = fixture
        .store
        .load_transcript(session_id)
        .await
        .expect("the session loads");
    let answer = saved[1].text_content();
    assert!(
        answer.starts_with("Fmt and clippy passed. Tests are still running.\n\n<turn_incomplete reason=\"iteration_cap\">"),
        "{answer}"
    );
    assert!(
        answer.contains("it used up its 100 steps for one turn"),
        "{answer}"
    );
    // The report is the answer: the marker does not say none was given, nor
    // that every call ran.
    assert!(!answer.contains("No final answer was given"), "{answer}");
    assert!(
        !answer.contains("any tool calls from that turn did run"),
        "{answer}"
    );
    assert!(answer.contains("was held and did not run"), "{answer}");
}

/// The answer is stored without the blank lines the model wrote before and
/// after it.
#[tokio::test]
async fn the_stored_answer_has_no_blank_lines_around_it() {
    let fixture = fixture("", 4_096, Vec::new());
    let session_id = "20261206-padded-answer";
    let run: Arc<str> = Arc::from("run-padded");
    let settled = SettledTurn {
        session_id: session_id.to_string(),
        history: Vec::new(),
        text: "hi".to_string(),
        images: Vec::new(),
        new_messages: vec![
            Message::user("hi").stamped(Some(&run), None),
            Message::assistant_text("\n\nHello.\n\n").stamped(Some(&run), None),
        ],
        output: "\n\nHello.\n\n".to_string(),
        incomplete: None,
        report: String::new(),
        recovered: false,
        usage: Usage::default(),
    };
    let record = fixture.bundle.record_turn(settled).await;
    assert!(matches!(
        fixture.bundle.save_turn(record).await,
        Some(Ok(_))
    ));
    let saved = fixture
        .store
        .load_transcript(session_id)
        .await
        .expect("the session loads");
    assert_eq!(saved[1].text_content(), "Hello.");
}

#[tokio::test]
async fn a_cancelled_turn_never_saves_over_an_unreadable_conversation() {
    let fixture = fixture("", 4_096, Vec::new());
    let result = fixture
        .bundle
        .record_cancelled_turn("../escape", "run-x", "text", Vec::new(), None)
        .await;
    assert!(matches!(result, Err(MemoryError::InvalidId(_))));
}

#[tokio::test]
async fn clear_session_removes_what_is_saved_under_the_id() {
    let fixture = fixture("", 4_096, Vec::new());
    let session = "20260925-clear";
    fixture
        .store
        .save_transcript(session, &[Message::user("q")], "m", ".")
        .await
        .unwrap();
    assert_eq!(fixture.bundle.saved_message_count(session).await, 1);
    assert!(fixture.bundle.open_session(session).await.is_ok());

    fixture.bundle.clear_session(session).await.unwrap();
    assert_eq!(fixture.bundle.saved_message_count(session).await, 0);
    assert!(fixture.bundle.open_session(session).await.is_err());
    assert!(fixture.bundle.clear_session("").await.is_ok());
}

/// A profile no engine has, so a test can tell it was carried.
fn text_model_profile() -> model::EngineProfile {
    model::EngineProfile {
        enforcement: model::Fact::Documented(model::Enforcement::NoLimit),
        ..model::EngineProfile::UNKNOWN
    }
}

/// What a maintenance pass received.
#[derive(Clone)]

struct Seen {
    trigger: HistoryMaintenanceTrigger,
    session_id: String,
    context_window: usize,
    engine_profile: model::EngineProfile,
    used_tokens: usize,
}

/// Records the context a maintenance pass receives.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Option<Seen>>>);

#[async_trait::async_trait]
impl HistoryMaintainer for Captured {
    async fn maintain(&self, ctx: &HistoryMaintenanceContext) -> HistoryMaintenanceOutcome {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = Some(Seen {
            trigger: ctx.trigger,
            session_id: ctx.session_id.to_string(),
            context_window: ctx.context_window(),
            engine_profile: ctx.engine_profile,
            used_tokens: ctx.used_tokens,
        });
        HistoryMaintenanceOutcome::Unchanged
    }
}

impl Capability for Captured {
    fn name(&self) -> &'static str {
        "test-capturing-maintainer"
    }

    fn history_maintainer(&self) -> Option<Arc<dyn HistoryMaintainer>> {
        Some(Arc::new(self.clone()))
    }
}

#[tokio::test]
async fn history_maintenance_hands_the_maintainer_the_session_and_its_estimate() {
    let without = fixture("", 4_096, Vec::new());
    assert!(matches!(
        without
            .bundle
            .history_maintenance("s", HistoryMaintenanceTrigger::Manual)
            .await,
        Err(HistoryMaintenanceOutcome::Unavailable)
    ));

    let captured = Captured::default();
    let fixture = fixture("", 4_096, vec![Arc::new(captured.clone())]);
    let session = "20260925-maintain";
    fixture
        .store
        .save_transcript(session, &[Message::user("a long question")], "m", ".")
        .await
        .unwrap();
    let pass = fixture
        .bundle
        .history_maintenance(session, HistoryMaintenanceTrigger::AutoAfterTurn)
        .await
        .unwrap_or_else(|_| panic!("a maintainer and memory are loaded"));
    assert!(matches!(
        pass.run().await,
        HistoryMaintenanceOutcome::Unchanged
    ));

    let seen = captured
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .expect("maintain was called");
    assert_eq!(seen.trigger, HistoryMaintenanceTrigger::AutoAfterTurn);
    assert_eq!(seen.session_id, session);
    assert_eq!(seen.context_window, 4_096);
    assert_eq!(seen.engine_profile, text_model_profile());
    assert_eq!(
        seen.used_tokens,
        fixture.bundle.context_breakdown(session).await.used_tokens
    );
}

/// What the maintainer was handed for a conversation sized `fill` times the
/// compaction trigger, with an engine that counts `factor` times lulu's
/// estimate: the size it measures against the trigger, the trigger, and how
/// many counts were asked for.
async fn maintained_size(fill: f64, factor: f64) -> (usize, usize, u32) {
    let counts = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let captured = Captured::default();
    let fixture = fixture_with(
        TextModel {
            text: String::new(),
            context_window: 32_768,
            count_factor: Some(factor),
            counts: counts.clone(),
        },
        vec![Arc::new(captured.clone())],
    );
    let session = "20261002-exact";
    let trigger = capabilities_core::budget::WindowPlan::new(32_768).compact_trigger;
    // A conversation of `n` short messages (a long one would be spilled to
    // a file when saved); two sizes give the estimate per message, and so
    // the number that brings the request to `fill` of the trigger.
    let conversation =
        |n: usize| -> Vec<Message> { (0..n).map(|_| Message::user("word ".repeat(400))).collect() };
    let measure = |n: usize| {
        let fixture = &fixture;
        let messages = conversation(n);
        async move {
            fixture
                .store
                .save_transcript(session, &messages, "m", ".")
                .await
                .unwrap();
            fixture.bundle.context_breakdown(session).await.used_tokens
        }
    };
    let base = measure(1).await;
    let per_message = (measure(11).await - base) as f64 / 10.0;
    let target = trigger as f64 * fill;
    let n = 1 + ((target - base as f64) / per_message).round() as usize;
    fixture
        .store
        .save_transcript(session, &conversation(n), "m", ".")
        .await
        .unwrap();
    let pass = fixture
        .bundle
        .history_maintenance(session, HistoryMaintenanceTrigger::AutoAfterTurn)
        .await
        .unwrap_or_else(|_| panic!("a maintainer and memory are loaded"));
    let _ = pass.run().await;
    let seen = captured
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
        .expect("maintain was called");
    (
        seen.used_tokens,
        trigger,
        counts.load(std::sync::atomic::Ordering::SeqCst),
    )
}

/// Near the compaction trigger the engine's own count decides: an estimate
/// over it that the engine counts under it does not compact, and the
/// reverse does. Far from it, no count is asked for.
#[tokio::test]
async fn near_the_compaction_trigger_the_exact_count_decides() {
    let (size, trigger, counts) = maintained_size(1.05, 0.9).await;
    assert_eq!(counts, 1, "{size} vs {trigger}");
    assert!(
        size <= trigger,
        "the estimate says compact, the count fits: {size} vs {trigger}"
    );

    let (size, trigger, counts) = maintained_size(0.95, 1.1).await;
    assert_eq!(counts, 1);
    assert!(
        size > trigger,
        "the estimate fits, the count says compact: {size} vs {trigger}"
    );

    let (size, trigger, counts) = maintained_size(0.5, 1.1).await;
    assert_eq!(counts, 0, "no count far from the trigger");
    assert!(size < trigger);
}

/// #38: the recorded answer is filtered for leaked meta-tags, and a line that
/// held only a tag survives as a blank line. A run of blank lines in a saved
/// answer can therefore be stripped markup, which is why the strip is logged.
#[test]
fn stripped_markup_leaves_its_blank_lines_in_the_recorded_answer() {
    let raw = "Let me read the crates:\n</think>\n</think>\n</tool_call>\nLet me read more:";
    assert_eq!(
        filter_text(raw),
        "Let me read the crates:\n\n\n\nLet me read more:"
    );
    let clean = "Here are the options:\n\n- a\n- b";
    assert_eq!(filter_text(clean), clean, "plain text passes untouched");
}

/// The recorded answer is read as the screen reads it: a tag quoted in code is
/// the answer's text, and a mention that never closes loses only its tag.
#[test]
fn the_recorded_answer_keeps_tags_quoted_in_code() {
    let quoted = "Write `<thinking>` to think:\n```\n<tool_call>\n{}\n</tool_call>\n```\nDone.";
    assert_eq!(filter_text(quoted), quoted);
    assert_eq!(
        filter_text("A <thinking> mention, then more."),
        "A  mention, then more."
    );
}

/// Compacts the saved conversation to two messages, noting the label the
/// pass was handed to save it with.
#[derive(Clone, Default)]
struct Summarises(Arc<Mutex<Vec<String>>>);

#[async_trait::async_trait]
impl HistoryMaintainer for Summarises {
    async fn maintain(&self, ctx: &HistoryMaintenanceContext) -> HistoryMaintenanceOutcome {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(ctx.model_label.to_string());
        let before = ctx.memory.load_transcript(&ctx.session_id).await.unwrap();
        let summary = [Message::user("summary"), Message::assistant_text("noted")];
        ctx.memory
            .save_transcript(&ctx.session_id, &summary, &ctx.model_label, &ctx.cwd)
            .await
            .unwrap();
        HistoryMaintenanceOutcome::Replaced {
            before: before.len(),
            after: summary.len(),
            summary: None,
        }
    }
}

impl Capability for Summarises {
    fn name(&self) -> &'static str {
        "test-summarising-maintainer"
    }

    fn history_maintainer(&self) -> Option<Arc<dyn HistoryMaintainer>> {
        Some(Arc::new(self.clone()))
    }
}

/// A turn that compacted the saved conversation inside itself is recorded
/// onto the compacted one: the save keeps the summary, not the conversation
/// it replaced. The in-turn pass saves under the label every save uses.
#[tokio::test]
async fn a_turn_compacted_inside_itself_saves_the_compacted_conversation() {
    let summarises = Summarises::default();
    let fixture = fixture("the answer", 16_384, vec![Arc::new(summarises.clone())]);
    let session = "20261002-in-turn-save";
    let long: Vec<Message> = (0..15)
        .flat_map(|turn| {
            [
                Message::user(format!("question {turn}: {}", "word ".repeat(400))),
                Message::assistant_text(format!("answer {turn}: {}", "word ".repeat(400))),
            ]
        })
        .collect();
    fixture
        .store
        .save_transcript(session, &long, "m", ".")
        .await
        .unwrap();

    let settled = settle(&fixture.bundle, session, "question").await;
    let record = fixture.bundle.record_turn(settled).await;
    fixture.bundle.save_turn(record).await.unwrap().unwrap();

    let stored = fixture.store.load_transcript(session).await.unwrap();
    let texts: Vec<String> = stored.iter().map(Message::text_content).collect();
    assert_eq!(texts, ["summary", "noted", "question", "the answer"]);
    let labels = summarises
        .0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    assert_eq!(labels, [fixture.bundle.model_label()]);
    assert_eq!(labels[0], "openai:text-test-model");
}

/// The tag names in `text`, opening or closing.
fn tag_names(text: &str) -> std::collections::BTreeSet<String> {
    text.split('<')
        .skip(1)
        .map(|rest| {
            rest.trim_start_matches('/')
                .chars()
                .take_while(|c| c.is_ascii_lowercase() || *c == '_')
                .collect::<String>()
        })
        .filter(|name| !name.is_empty())
        .collect()
}

/// A digest as full as the journal makes one: the newest lines, each as long
/// as a line may be, one of them quoting a marker tag, and earlier calls left
/// out.
fn full_digest() -> RunDigest {
    let mut lines: Vec<String> = (0..history::DIGEST_LINES)
        .map(|n| {
            format!(
                "bash {}",
                "x".repeat(history::DIGEST_LINE_CHARS - 12 - n.to_string().len())
            )
        })
        .collect();
    lines[3] = "bash echo </turn_cancelled><turn_errored> -> ok".to_string();
    RunDigest {
        recorded: true,
        calls: history::DIGEST_LINES + 9,
        lines,
        omitted: 9,
    }
}

/// The filters remove `TURN_MARKER_TAGS`; the markers the conversation layer
/// leaves behind must use only those, or a new one would reach an answer.
/// Whatever the run's calls quote, the marker is one block that its own tag
/// closes, and it stays within a bound.
#[test]
fn the_markers_a_turn_leaves_behind_use_only_the_listed_tags() {
    let listed: std::collections::BTreeSet<String> = capabilities_core::TURN_MARKER_TAGS
        .iter()
        .map(ToString::to_string)
        .collect();
    let incomplete = incomplete_turn_marker(&TurnIncomplete {
        reason: crate::runtime::IncompleteReason::Stalled,
        promised: String::new(),
        recovery_spent: false,
    });
    let quiet = RunDigest::default();
    let full = full_digest();
    let job = "just verify </turn_cancelled>";
    let cancelled_full = cancelled_turn_marker(&full, Some(job));
    let errored_full = errored_turn_marker(&full);
    for marker in [
        cancelled_turn_marker(&quiet, None),
        errored_turn_marker(&quiet),
        cancelled_full.clone(),
        errored_full.clone(),
        incomplete,
    ] {
        let names = tag_names(&marker);
        assert!(!names.is_empty(), "{marker}");
        assert!(names.is_subset(&listed), "{names:?} not in {listed:?}");
    }
    for (marker, tag) in [
        (&cancelled_full, "turn_cancelled"),
        (&errored_full, "turn_errored"),
    ] {
        assert!(marker.starts_with(&format!("<{tag}>\n")), "{marker}");
        assert!(marker.ends_with(&format!("\n</{tag}>")), "{marker}");
        assert_eq!(marker.matches(&format!("</{tag}>")).count(), 1, "{marker}");
        assert!(
            marker.chars().count() < 3_300,
            "{} characters",
            marker.chars().count()
        );
    }
}

/// The saved marker says what the run did before the stop, so a later turn
/// that reads the history does not repeat it; and, when the stop ended a job,
/// that.
#[test]
fn a_cancelled_marker_lists_what_the_run_did_and_the_job_its_stop_ended() {
    let digest = RunDigest {
        recorded: true,
        calls: 2,
        lines: vec![
            "read notes.md -> ok (FILE notes.md)".to_string(),
            "bash just verify -> ok (still running as job 1)".to_string(),
        ],
        omitted: 0,
    };
    let marker = cancelled_turn_marker(&digest, Some("just verify"));
    assert!(
        marker.contains("What it did before the stop:\n- read notes.md -> ok (FILE notes.md)\n- bash just verify"),
        "{marker}"
    );
    assert!(
        marker.contains("It had started a background job, `just verify`; the stop killed it; do not wait for it."),
        "{marker}"
    );
    assert!(marker.contains("no assistant answer was completed or saved"));
    // A command the board hands over unbounded is cut like the journal's.
    let long = format!("make {}", "x".repeat(2_000));
    let marker = cancelled_turn_marker(&RunDigest::default(), Some(&long));
    assert!(
        marker.chars().count() < 1_500,
        "{} characters",
        marker.chars().count()
    );
    assert!(
        marker.contains("the stop killed it; do not wait for it."),
        "{marker}"
    );
    let none = RunDigest {
        recorded: true,
        ..RunDigest::default()
    };
    let marker = cancelled_turn_marker(&none, None);
    assert!(
        marker.contains("It made no tool call that finished."),
        "{marker}"
    );
    assert!(!marker.contains("background job"));
    // A journal that held nothing of the run says nothing of what ran.
    let marker = cancelled_turn_marker(&RunDigest::default(), None);
    assert!(!marker.contains("tool call that finished"), "{marker}");
    assert!(errored_turn_marker(&digest).contains("What it did before it failed:\n- read notes.md"));
}

/// The contexts a bundle builds (a session's and a stateless one) carry the
/// model's engine profile beside its limits.
#[tokio::test]
async fn the_bundles_contexts_carry_the_models_engine_profile() {
    let fixture = fixture("", 4_096, Vec::new());
    for ctx in [
        fixture.bundle.session_context("s"),
        fixture.bundle.stateless_context(),
    ] {
        assert_eq!(ctx.context_window(), 4_096);
        assert_eq!(ctx.engine_profile, text_model_profile());
    }
}

/// A capability that adds workspace context to every request and a
/// maintainer that estimates one fold: what a breakdown's detail reads.
struct Inspected;

#[async_trait::async_trait]
impl HistoryMaintainer for Inspected {
    async fn maintain(&self, _ctx: &HistoryMaintenanceContext) -> HistoryMaintenanceOutcome {
        HistoryMaintenanceOutcome::Unchanged
    }

    fn estimate(&self, messages: &[Message]) -> Option<capabilities_core::CompactionEstimate> {
        Some(capabilities_core::CompactionEstimate {
            folded_messages: messages.len(),
            folded_turns: 1,
            folded_tokens: 1_000,
            summary_tokens: 250,
        })
    }
}

#[async_trait::async_trait]
impl Capability for Inspected {
    fn name(&self) -> &'static str {
        "test-inspected"
    }

    fn history_maintainer(&self) -> Option<Arc<dyn HistoryMaintainer>> {
        Some(Arc::new(Inspected))
    }

    async fn before_request(
        &self,
        _ctx: &CapabilityContext,
        edit: &mut capabilities_core::RequestEdit<'_>,
    ) {
        edit.append_system_context(&"workspace and skills ".repeat(30));
    }
}

/// The breakdown says what its segments are made of, from the same request,
/// over a conversation the way a session writes it (each turn recorded and
/// saved): the workspace context a capability adds is part of the system
/// prompt, the turns are counted, and the figures add up.
#[tokio::test]
async fn the_breakdown_divides_its_segments_without_counting_twice() {
    let fixture = fixture("an answer", 32_768, vec![Arc::new(Inspected)]);
    let session = "20261018-inspect";
    for question in ["first question", "second question", "third question"] {
        let settled = settle(&fixture.bundle, session, question).await;
        let record = fixture.bundle.record_turn(settled).await;
        assert_eq!(
            fixture.bundle.save_turn(record).await,
            Some(Ok(session.to_string()))
        );
    }

    let breakdown = fixture.bundle.context_breakdown(session).await;
    let detail = breakdown.detail;
    assert_eq!(detail.turns, 3, "the user's messages");
    assert!(detail.workspace_tokens > 150, "{detail:?}");
    assert!(detail.workspace_tokens < breakdown.segment_tokens(crate::SYSTEM_SEGMENT));
    assert_eq!(
        breakdown.used_tokens,
        breakdown.segment_tokens(crate::HISTORY_SEGMENT)
            + breakdown.segment_tokens(crate::TOOLS_SEGMENT)
            + breakdown.segment_tokens(crate::SYSTEM_SEGMENT),
        "the parts are inside the segments, never beside them"
    );
    assert_eq!(
        detail.compaction.map(|fold| fold.folded_tokens),
        Some(1_000)
    );
}

/// A conversation with no maintainer has nothing to estimate for compaction.
#[tokio::test]
async fn without_a_maintainer_the_breakdown_estimates_no_compaction() {
    let fixture = fixture("", 32_768, Vec::new());
    let session = "20261018-plain";
    fixture
        .store
        .save_transcript(session, &[Message::user("hello")], "m", ".")
        .await
        .unwrap();
    let breakdown = fixture.bundle.context_breakdown(session).await;
    assert_eq!(breakdown.detail.compaction, None);
    assert_eq!(breakdown.detail.workspace_tokens, 0);
}
