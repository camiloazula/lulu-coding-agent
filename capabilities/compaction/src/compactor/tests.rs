//! The compactors: the transcript a summary reads, a hung call's fallback, redaction.

use super::*;
use crate::compact::render_transcript;
use capabilities_core::RecoverPoisonedLock;
use model::{CompletionResponse, ModelError, Part, Role, StopReason, Usage};
use std::sync::Mutex;

fn fake_anthropic_key() -> String {
    [
        "sk-ant-api03-",
        "aB3dEf6GhIjKlM9nOpQrStUvWxYz",
        "12cD3456eF7gH8",
    ]
    .concat()
}

fn fake_password_assignment() -> String {
    "password=fixture-secret-value".to_string()
}

fn render_for_summary(messages: &[Message]) -> String {
    render_transcript(messages, LLM_TOOL_RESULT_CAP, true)
}

#[test]
fn render_transcript_strips_system_messages() {
    let messages = vec![
        Message::system("system instructions"),
        Message::user("hello"),
        Message::assistant_text("hi"),
    ];
    let rendered = render_for_summary(&messages);
    assert!(!rendered.contains("system instructions"));
    assert!(rendered.contains("USER: hello"));
    assert!(rendered.contains("ASSISTANT: hi"));
}

#[test]
fn render_transcript_truncates_long_tool_results() {
    let huge = "x".repeat(5000);
    let message = Message::new(
        Role::Assistant,
        vec![Part::ToolResult {
            call_id: "c1".into(),
            content: huge.into(),
        }],
    );
    let rendered = render_for_summary(&[message]);
    assert!(rendered.contains("TOOL[c1]"));
    assert!(rendered.ends_with('…'));
    // 1200 chars + ellipsis + "TOOL[c1] → " prefix
    assert!(rendered.len() < 1500);
}

struct RecordingSummaryModel {
    requests: Mutex<Vec<CompletionRequest>>,
}

#[async_trait::async_trait]
impl Model for RecordingSummaryModel {
    fn name(&self) -> &'static str {
        "summary-mock"
    }

    async fn complete(&self, request: CompletionRequest) -> Result<CompletionResponse, ModelError> {
        self.requests.lock().recover_poisoned().push(request);
        Ok(CompletionResponse {
            message: Message::assistant_text("Short safe summary."),
            usage: Usage::default(),
            stop_reason: StopReason::EndTurn,
        })
    }

    fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
        Box::pin(futures::stream::empty())
    }
}

/// A model whose summary call never answers.
struct HungModel(model::ModelSettings);

#[async_trait::async_trait]
impl Model for HungModel {
    fn name(&self) -> &'static str {
        "hung-mock"
    }

    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<CompletionResponse, ModelError> {
        std::future::pending().await
    }

    fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
        Box::pin(futures::stream::empty())
    }

    fn settings(&self) -> model::ModelSettings {
        self.0.clone()
    }
}

fn long_conversation() -> Vec<Message> {
    (0..8)
        .map(|n| {
            if n % 2 == 0 {
                Message::user(format!("question {n}"))
            } else {
                Message::assistant_text(format!("answer {n}"))
            }
        })
        .collect()
}

/// A summary call that never answers is given up on at its allowance and
/// the mechanical compaction takes over, instead of holding the turn for as
/// long as the transport would wait.
#[tokio::test(start_paused = true)]
async fn a_hung_summary_call_falls_back_to_the_mechanical_compaction() {
    let settings = model::ModelSettings {
        stream_watchdog: Some(model::StreamWatchdog {
            silence_secs: None,
            hard_limit_secs: Some(300),
        }),
        ..model::ModelSettings::default()
    };
    let started = tokio::time::Instant::now();
    let mut called = None;
    let compacted = LlmSummaryCompactor
        .compact(
            long_conversation(),
            Arc::new(HungModel(settings)) as Arc<dyn Model>,
            &mut called,
        )
        .await;
    assert!(called.is_none(), "no model call was answered");
    // The first-output allowance of a small prompt (180 s, and 15 s for
    // each started 1,000 tokens) and the 400 s a summary may take to write.
    let waited = tokio::time::Instant::now() - started;
    assert!(
        (580..=595).contains(&waited.as_secs()),
        "gave up after {waited:?}"
    );
    let wire = |messages: &[Message]| serde_json::to_value(messages).unwrap();
    assert_eq!(
        wire(&compacted),
        wire(&mechanical_compact(long_conversation())),
        "the mechanical version"
    );
}

#[test]
fn the_summary_wait_is_the_first_output_allowance_plus_room_to_write() {
    let wait = |silence, hard, tokens| {
        summary_wait(
            &model::ModelSettings {
                stream_watchdog: Some(model::StreamWatchdog {
                    silence_secs: silence,
                    hard_limit_secs: hard,
                }),
                ..model::ModelSettings::default()
            },
            tokens,
        )
        .map(|wait| wait.as_secs())
    };
    let write = u64::from(SUMMARY_MAX_TOKENS) / SLOW_FLOOR_TOKENS_PER_SEC;
    assert_eq!(write, 400);
    // 4,000 tokens: 180 s + 4 x 15 s before the first word, then the writing.
    assert_eq!(wait(None, None, 4_000), Some(240 + write));
    // A large prompt is capped at the hard limit, as the watchdog caps it.
    assert_eq!(wait(None, None, 100_000), Some(600 + write));
    assert_eq!(wait(Some(60), Some(100), 100_000), Some(100 + write));
    // The hard limit never cuts under the silence limit.
    assert_eq!(wait(Some(300), Some(100), 1_000), Some(300 + write));
    // A hard limit of 0 sets no ceiling on the allowance.
    assert_eq!(wait(None, Some(0), 100_000), Some(180 + 1_500 + write));
    // Off for the model: no cap at all.
    assert_eq!(wait(Some(0), None, 4_000), None);
    assert_eq!(wait(Some(0), Some(300), 4_000), None);
    assert_eq!(
        summary_wait(&model::ModelSettings::default(), 0),
        Some(std::time::Duration::from_secs(180 + write))
    );
}

#[tokio::test]
async fn llm_compactor_redacts_summarizer_request() {
    let messages = vec![
        Message::user(format!("first secret {}", fake_anthropic_key())),
        Message::assistant_text("noted"),
        Message::user(format!("second secret {}", fake_password_assignment())),
        Message::assistant_text("still noted"),
        Message::user("tail one"),
        Message::assistant_text("tail two"),
        Message::user("tail three"),
        Message::assistant_text("tail four"),
    ];
    let model = Arc::new(RecordingSummaryModel {
        requests: Mutex::new(Vec::new()),
    });

    let mut called = None;
    let compacted = LlmSummaryCompactor
        .compact(messages, model.clone() as Arc<dyn Model>, &mut called)
        .await;
    assert!(called.is_some(), "the summary call is said");
    assert!(compacted[1].text_content().contains("Short safe summary"));

    let requests = model.requests.lock().recover_poisoned();
    assert_eq!(requests.len(), 1);
    let wire_text = requests[0]
        .messages
        .iter()
        .map(Message::text_content)
        .collect::<Vec<_>>()
        .join("\n");
    assert!(
        !wire_text.contains(&fake_anthropic_key()),
        "compaction summarizer request leaked API key"
    );
    assert!(
        !wire_text.contains("fixture-secret-value"),
        "compaction summarizer request leaked password"
    );
    assert!(
        wire_text.contains("[redacted:api_key]") && wire_text.contains("[redacted:generic_secret]"),
        "summarizer request should carry redaction markers: {wire_text}"
    );
}
