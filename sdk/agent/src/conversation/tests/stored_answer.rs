//! Conversation tests of the stored answer, clearing a session, and history maintenance.

use super::*;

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
