//! The maintainer: when compaction trips, manual and automatic passes, and the store.

use super::*;
use capabilities_core::RecoverPoisonedLock;
use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use capabilities_core::{SessionLayout, SessionMemory, SessionMeta};
use model::{
    BoxStream, CompletionRequest, CompletionResponse, Model, ModelError, StopReason, Usage,
};

const SESSION: &str = "test-session";

/// An in-memory session store that counts every access, so a test can
/// prove a declined pass never touched it.
#[derive(Default)]
struct FakeMemory {
    transcripts: Mutex<HashMap<String, Vec<Message>>>,
    accesses: AtomicUsize,
    fail_save: bool,
}

impl FakeMemory {
    fn with(messages: Vec<Message>) -> Arc<Self> {
        let memory = Self::default();
        memory
            .transcripts
            .lock()
            .recover_poisoned()
            .insert(SESSION.to_string(), messages);
        Arc::new(memory)
    }

    fn stored(&self) -> Option<Vec<Message>> {
        self.transcripts
            .lock()
            .recover_poisoned()
            .get(SESSION)
            .cloned()
    }

    fn accesses(&self) -> usize {
        self.accesses.load(Ordering::SeqCst)
    }
}

#[async_trait]
impl SessionMemory for FakeMemory {
    async fn reserve_session_id(&self, _cwd: &Path) -> Result<String, MemoryError> {
        Ok(SESSION.to_string())
    }

    async fn save_transcript(
        &self,
        session_id: &str,
        messages: &[Message],
        _model: &str,
        _cwd: &str,
    ) -> Result<(), MemoryError> {
        self.accesses.fetch_add(1, Ordering::SeqCst);
        if self.fail_save {
            return Err(MemoryError::Backend("disk full".to_string()));
        }
        self.transcripts
            .lock()
            .recover_poisoned()
            .insert(session_id.to_string(), messages.to_vec());
        Ok(())
    }

    async fn list_sessions(&self, _limit: usize) -> Vec<SessionMeta> {
        Vec::new()
    }

    async fn set_title(&self, _session_id: &str, _title: &str) -> Result<(), MemoryError> {
        Ok(())
    }

    async fn set_archived(&self, _session_id: &str, _archived: bool) -> Result<(), MemoryError> {
        Ok(())
    }

    async fn set_pinned(&self, _session_id: &str, _pinned: bool) -> Result<(), MemoryError> {
        Ok(())
    }

    async fn load_transcript(&self, session_id: &str) -> Result<Vec<Message>, MemoryError> {
        self.accesses.fetch_add(1, Ordering::SeqCst);
        self.transcripts
            .lock()
            .recover_poisoned()
            .get(session_id)
            .cloned()
            .ok_or_else(|| MemoryError::NotFound(session_id.to_string()))
    }

    async fn delete_session(&self, _session_id: &str) -> Result<bool, MemoryError> {
        Ok(false)
    }

    fn layout(&self, _session_id: &str) -> Option<SessionLayout> {
        None
    }
}

/// Builds a maintenance context with an explicit window / usage so the
/// threshold and model-call behavior can be exercised in isolation.
fn ctx(
    trigger: HistoryMaintenanceTrigger,
    context_window: usize,
    used_tokens: usize,
    model: Arc<dyn Model>,
    memory: Arc<dyn SessionMemory>,
) -> HistoryMaintenanceContext {
    HistoryMaintenanceContext {
        trigger,
        session_id: Arc::from(SESSION),
        memory,
        model_label: Arc::from("test-model"),
        cwd: Arc::from("."),
        model,
        limits: model::ModelLimits::with_window(context_window, model::LimitSource::Engine),
        engine_profile: model::EngineProfile::UNKNOWN,
        used_tokens,
    }
}

/// A model that returns a short fixed summary — long histories shrink.
struct ShortSummaryModel;
#[async_trait::async_trait]
impl Model for ShortSummaryModel {
    fn name(&self) -> &'static str {
        "short-summary-model"
    }
    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<CompletionResponse, ModelError> {
        Ok(CompletionResponse {
            message: Message::assistant_text("Short summary."),
            usage: Usage::default(),
            stop_reason: StopReason::EndTurn,
        })
    }
    fn stream(&self, _request: CompletionRequest) -> BoxStream {
        Box::pin(futures::stream::empty())
    }
}

/// A model that panics if the summarizer ever calls it — proves the
/// below-threshold path never reaches the model.
struct NeverCalledModel;
#[async_trait::async_trait]
impl Model for NeverCalledModel {
    fn name(&self) -> &'static str {
        "never-called-model"
    }
    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<CompletionResponse, ModelError> {
        panic!("model must not be called when maintenance is below threshold");
    }
    fn stream(&self, _request: CompletionRequest) -> BoxStream {
        panic!("model must not be streamed when maintenance is below threshold");
    }
}

fn long_history() -> Vec<Message> {
    (0..10)
        .flat_map(|i| {
            [
                Message::user(format!("request {i}: {}", "u".repeat(2_000))),
                Message::assistant_text(format!("answer {i}: {}", "a".repeat(2_000))),
            ]
        })
        .collect()
}

/// An input limit below the window (an engine's, or one learned from an
/// out-of-memory refusal) moves the trigger under it: a conversation
/// far below the window's trigger but over the limit compacts.
#[test]
fn an_input_limit_below_the_window_moves_the_trigger() {
    let mut limited = ctx(
        HistoryMaintenanceTrigger::AutoAfterTurn,
        100_000,
        19_000,
        Arc::new(NeverCalledModel),
        Arc::new(FakeMemory::default()),
    );
    assert!(!over_threshold(&limited), "far below the window's trigger");
    limited.limits.input = Some(model::Limit::new(18_000, model::LimitSource::Memory));
    assert!(over_threshold(&limited), "over the learned limit");
}

/// The trigger under an input limit keeps its headroom, as on a plain
/// window: a conversation still under the limit but past nine tenths of it
/// compacts, so the pass runs before a request is refused (#304).
#[test]
fn an_input_limit_below_the_window_trips_before_the_limit() {
    let at = |used_tokens| {
        let mut limited = ctx(
            HistoryMaintenanceTrigger::AutoAfterTurn,
            100_000,
            used_tokens,
            Arc::new(NeverCalledModel),
            Arc::new(FakeMemory::default()),
        );
        limited.limits.input = Some(model::Limit::new(18_000, model::LimitSource::Memory));
        limited
    };
    assert!(!over_threshold(&at(16_200)), "at nine tenths of the limit");
    assert!(
        over_threshold(&at(16_201)),
        "past nine tenths, under 18,000"
    );
    assert!(over_threshold(&at(17_999)), "just under the limit");
}

#[test]
fn over_threshold_requires_bounded_window_and_usage_above_trigger() {
    let memory: Arc<dyn SessionMemory> = Arc::new(FakeMemory::default());
    // Unbounded window never triggers, no matter the usage.
    assert!(!over_threshold(&ctx(
        HistoryMaintenanceTrigger::AutoAfterTurn,
        0,
        1_000_000,
        Arc::new(NeverCalledModel),
        memory.clone(),
    )));
    // Bounded, but usage under the 90% trigger (90_000 for a 100k window).
    assert!(!over_threshold(&ctx(
        HistoryMaintenanceTrigger::AutoAfterTurn,
        100_000,
        80_000,
        Arc::new(NeverCalledModel),
        memory.clone(),
    )));
    // Bounded and over the trigger.
    assert!(over_threshold(&ctx(
        HistoryMaintenanceTrigger::AutoAfterTurn,
        100_000,
        95_000,
        Arc::new(NeverCalledModel),
        memory,
    )));
}

#[test]
fn classify_covers_shrink_noop_grow_and_empty() {
    let one = vec![Message::user("hello there friend")];
    // Empty is refused, never wiped.
    assert!(matches!(
        classify(100, Vec::new()),
        Err(HistoryMaintenanceOutcome::Failed(_))
    ));
    // Shrunk → accepted for saving.
    let after = model::estimate::history_tokens(&one);
    assert!(matches!(classify(after + 100, one.clone()), Ok(ref kept) if kept.len() == 1));
    // Equal tokens → Unchanged (a genuine no-op).
    assert!(matches!(
        classify(after, one.clone()),
        Err(HistoryMaintenanceOutcome::Unchanged)
    ));
    // Grew → Failed (before < after).
    assert!(matches!(
        classify(after.saturating_sub(1), one),
        Err(HistoryMaintenanceOutcome::Failed(_))
    ));
}

#[tokio::test]
async fn auto_below_threshold_declines_without_touching_store_or_model() {
    // Huge window + tiny usage → below threshold → Unchanged. Neither the
    // store nor the model (which panics if called) is reached.
    let memory = FakeMemory::with(long_history());
    let out = CompactionMaintainer
        .maintain(&ctx(
            HistoryMaintenanceTrigger::AutoAfterTurn,
            1_000_000,
            10,
            Arc::new(NeverCalledModel),
            memory.clone(),
        ))
        .await;
    assert_eq!(out, HistoryMaintenanceOutcome::Unchanged);
    assert_eq!(memory.accesses(), 0, "a declined auto pass reads nothing");
}

#[tokio::test]
async fn manual_pass_rewrites_the_store() {
    // Manual bypasses the threshold; a long history summarized to a short
    // fixed string shrinks, and the store holds the rewrite afterwards.
    let memory = FakeMemory::with(long_history());
    let out = CompactionMaintainer
        .maintain(&ctx(
            HistoryMaintenanceTrigger::Manual,
            100_000,
            0,
            Arc::new(ShortSummaryModel),
            memory.clone(),
        ))
        .await;
    let stored = memory.stored().expect("the session is still saved");
    let HistoryMaintenanceOutcome::Replaced {
        before,
        after,
        summary,
    } = out
    else {
        panic!("{out:?}");
    };
    assert_eq!((before, after), (20, stored.len()));
    // The model call that wrote the summary is said, by its model.
    assert_eq!(
        summary.map(|call| call.model),
        Some("short-summary-model".to_string())
    );
    assert!(stored.len() < 20, "the saved conversation shrank");
    assert!(stored
        .iter()
        .any(|message| message.text_content().contains("Short summary.")));
    for message in &stored {
        assert_eq!(
            message.conversation_id.as_deref(),
            Some(SESSION),
            "the rewrite belongs to the conversation it compacted"
        );
    }
}

#[tokio::test]
async fn auto_over_threshold_rewrites_the_store() {
    let memory = FakeMemory::with(long_history());
    let out = CompactionMaintainer
        .maintain(&ctx(
            HistoryMaintenanceTrigger::AutoAfterTurn,
            100_000,
            95_000,
            Arc::new(ShortSummaryModel),
            memory.clone(),
        ))
        .await;
    assert!(matches!(
        out,
        HistoryMaintenanceOutcome::Replaced { before: 20, .. }
    ));
    assert!(memory.stored().expect("saved").len() < 20);
}

#[tokio::test]
async fn manual_short_history_is_unchanged() {
    // Too short to summarize: the strategy returns it unchanged → equal
    // tokens → Unchanged (not an error), and nothing is saved.
    let short = vec![
        Message::user("hi"),
        Message::assistant_text("hello"),
        Message::user("bye"),
    ];
    let memory = FakeMemory::with(short);
    let out = CompactionMaintainer
        .maintain(&ctx(
            HistoryMaintenanceTrigger::Manual,
            100_000,
            0,
            Arc::new(NeverCalledModel),
            memory.clone(),
        ))
        .await;
    assert_eq!(out, HistoryMaintenanceOutcome::Unchanged);
    assert_eq!(memory.accesses(), 1, "one load, no save");
}

#[tokio::test]
async fn an_unsaved_session_is_unchanged_without_calling_the_model() {
    // A reserved id whose first turn was never saved: NotFound.
    let memory = Arc::new(FakeMemory::default());
    let out = CompactionMaintainer
        .maintain(&ctx(
            HistoryMaintenanceTrigger::Manual,
            100_000,
            0,
            Arc::new(NeverCalledModel),
            memory,
        ))
        .await;
    assert_eq!(out, HistoryMaintenanceOutcome::Unchanged);
}

#[tokio::test]
async fn a_detached_context_is_unchanged_without_reading() {
    let memory = FakeMemory::with(long_history());
    let mut detached = ctx(
        HistoryMaintenanceTrigger::Manual,
        100_000,
        0,
        Arc::new(NeverCalledModel),
        memory.clone(),
    );
    detached.session_id = Arc::from("");
    let out = CompactionMaintainer.maintain(&detached).await;
    assert_eq!(out, HistoryMaintenanceOutcome::Unchanged);
    assert_eq!(memory.accesses(), 0);
}

#[tokio::test]
async fn a_failed_save_leaves_the_store_untouched() {
    let memory = Arc::new(FakeMemory {
        fail_save: true,
        ..FakeMemory::default()
    });
    memory
        .transcripts
        .lock()
        .recover_poisoned()
        .insert(SESSION.to_string(), long_history());
    let out = CompactionMaintainer
        .maintain(&ctx(
            HistoryMaintenanceTrigger::Manual,
            100_000,
            0,
            Arc::new(ShortSummaryModel),
            memory.clone(),
        ))
        .await;
    let HistoryMaintenanceOutcome::Failed(reason) = out else {
        panic!("a failed save must surface as Failed, got {out:?}");
    };
    assert!(reason.contains("disk full"), "{reason}");
    assert_eq!(memory.stored().expect("still saved").len(), 20);
}

/// The estimate folds what a manual pass folds (all but the last four
/// messages), counts the turns among them, and sizes a summary at the
/// top of the length the prompt asks for.
#[test]
fn the_estimate_says_what_a_pass_would_fold_and_free() {
    let history = long_history();
    let estimate = CompactionMaintainer
        .estimate(&history)
        .expect("long enough");
    assert_eq!(estimate.folded_messages, 16, "all but the last four");
    assert_eq!(estimate.folded_turns, 8, "a turn is the user's message");
    assert_eq!(
        estimate.folded_tokens,
        model::estimate::history_tokens(&history[..16])
    );
    assert!(
        estimate.summary_tokens > 0 && estimate.summary_tokens < estimate.folded_tokens,
        "{estimate:?}"
    );
    assert_eq!(
        estimate.freed_tokens(),
        estimate.folded_tokens - estimate.summary_tokens
    );
    assert_eq!(
        CompactionMaintainer.estimate(&history[..5]),
        None,
        "too short to fold"
    );
}
