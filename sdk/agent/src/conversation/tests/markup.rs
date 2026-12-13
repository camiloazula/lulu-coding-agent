//! Conversation tests of markup and markers in what is saved, and of the context breakdown.

use capabilities_core::{Hooks, Provided, RecoverPoisonedLock, RequestHooks};

use super::*;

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
            .recover_poisoned()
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

    fn provide(&self, out: &mut Provided) {
        out.provide::<dyn HistoryMaintainer>(Arc::new(self.clone()));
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
    let labels = summarises.0.lock().recover_poisoned().clone();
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
        assert_eq!(ctx.model.engine_profile, text_model_profile());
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

    fn provide(&self, out: &mut Provided) {
        out.provide::<dyn HistoryMaintainer>(Arc::new(Inspected));
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            request: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl RequestHooks for Inspected {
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
