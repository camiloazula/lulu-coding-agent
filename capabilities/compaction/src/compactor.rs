//! Compaction strategy: the swappable backend for shrinking the chat history
//! when it approaches the model's context limit.
//!
//! One implementation ships today:
//!
//! - [`LlmSummaryCompactor`] — calls the agent's own model to summarize the
//!   head of the conversation into a concise prose summary (target ~200-400
//!   words). On model failure or no-shrinkage, falls back to the mechanical
//!   version so compaction still makes progress when the API is flaky.
//!
//! This is the low-level *strategy*: it turns a conversation into a shorter one
//! (or returns it unchanged). The trigger, result-acceptance policy, and the
//! store read/write live one level up in
//! [`crate::maintainer::CompactionMaintainer`], which the agent triggers
//! through the [`capabilities_core::HistoryMaintainer`] contract.

use std::sync::Arc;

use capabilities_core::{CompactionEstimate, SummaryCall};
use model::{CompletionRequest, Message, Model, Part, Role};
use tracing::{warn, Instrument};

use crate::compact::{compact as mechanical_compact, SUMMARY_PROMPT};

/// The slowest generation rate, in tokens a second, the summary call allows
/// for: a local model on modest hardware. At 5 the 2,000 tokens a summary may
/// run to take 400 s.
const SLOW_FLOOR_TOKENS_PER_SEC: u64 = 5;

/// The cap on the WHOLE summary call, prefill and generation, which is stricter
/// than the stream watchdog (it watches silence between outputs, and
/// [`Model::complete`] on some providers is itself a stream, but nothing here
/// sees its events). It stops a server that is alive but stuck from holding
/// the turn for as long as the transport's safety net allows. It is the
/// first-output allowance for a prompt of `prompt_tokens` (the watchdog's own:
/// the silence limit plus [`model::FIRST_OUTPUT_SECS_PER_1K_TOKENS`] a started
/// 1,000 tokens, capped at the hard limit, [`model::DEFAULT_HARD_LIMIT_SECS`]
/// by default, and none when it is `0`), plus the time [`SUMMARY_MAX_TOKENS`]
/// take at [`SLOW_FLOOR_TOKENS_PER_SEC`]. `None` (no cap) when the model's
/// `silence_secs` is `0`: the watchdog is off for it.
fn summary_wait(
    settings: &model::ModelSettings,
    prompt_tokens: usize,
) -> Option<std::time::Duration> {
    let watchdog = settings.stream_watchdog.unwrap_or_default();
    let silence = watchdog.silence_secs.unwrap_or(model::DEFAULT_SILENCE_SECS);
    if silence == 0 {
        return None;
    }
    let hard = watchdog
        .hard_limit_secs
        .unwrap_or(model::DEFAULT_HARD_LIMIT_SECS);
    let thousands = u64::try_from(prompt_tokens.div_ceil(1000)).unwrap_or(u64::MAX);
    let mut first =
        silence.saturating_add(model::FIRST_OUTPUT_SECS_PER_1K_TOKENS.saturating_mul(thousands));
    if hard > 0 {
        first = first.min(hard.max(silence));
    }
    let generation = u64::from(SUMMARY_MAX_TOKENS).div_ceil(SLOW_FLOOR_TOKENS_PER_SEC);
    Some(std::time::Duration::from_secs(
        first.saturating_add(generation),
    ))
}

/// LLM-backed compaction strategy. Calls the supplied model to produce a concise
/// prose summary of the head of the conversation, then returns a
/// `[user(prompt), assistant_text(summary)] + tail` shape — the same envelope
/// the mechanical compactor produces.
///
/// Falls back to the mechanical [`crate::compact::compact`] when:
///   - the model call errors,
///   - the model returns empty text,
///   - the summarised result wouldn't actually shrink the history.
///
/// Stateless: the model is supplied per call (see [`Self::compact`]), so the
/// agent never has to rebuild the strategy on a `/model` swap.
pub(crate) struct LlmSummaryCompactor;

/// Threshold below which the LLM compactor doesn't even try — too few messages
/// to summarise meaningfully, and the mechanical version already passes them
/// through unchanged.
const LLM_MIN_MESSAGES: usize = 6;

/// Tool-result char cap for the summariser transcript. More generous than the
/// mechanical compactor's cap because the LLM reading it benefits from more
/// context.
const LLM_TOOL_RESULT_CAP: usize = 1200;

/// Max tokens the summariser is allowed to emit. ~2k tokens ≈ 1000 words ≈
/// 6000 chars — well over the 200-400 word target we ask for, generous so the
/// model doesn't get cut off mid-summary.
const SUMMARY_MAX_TOKENS: u32 = 2000;

/// What opens the summary the model wrote, as an assistant message.
const SUMMARY_HEADING: &str = "## Conversation Summary\n\n";

/// The most words the prompt asks the summary to run to, and the bytes a word
/// of prose takes: the size an estimate gives a summary not yet written.
const SUMMARY_WORDS_AT_MOST: usize = 400;
const SUMMARY_BYTES_PER_WORD: usize = 6;

const SUMMARY_SYSTEM: &str = "\
You are a conversation compactor for a coding agent. Your job is to read a long \
transcript and produce a concise prose summary that a fresh agent could pick up \
the work from.\n\
\n\
Cover, in 200-400 words:\n\
1. The user's task or overall goal.\n\
2. Files inspected or modified, with key findings (one short clause each).\n\
3. Decisions made and constraints discovered.\n\
4. Anything still in progress, open questions, or next steps.\n\
\n\
Do NOT quote large code blocks. Do NOT reproduce verbose tool output. Focus on \
what's been learned and decided, in a form that helps the agent continue without \
re-doing the work. Output the summary text only — no preamble, no commentary, no \
JSON.\
";

impl LlmSummaryCompactor {
    /// What [`Self::compact`] would fold of `messages` and how large the
    /// summary would be, without calling the model: the same split (the last
    /// [`crate::compact::TAIL_KEEP`] messages stay, a tool result is never
    /// parted from its call), and a summary at the top of the length the
    /// prompt asks for. `None` when it would leave `messages` alone.
    pub(crate) fn estimate(&self, messages: &[Message]) -> Option<CompactionEstimate> {
        if messages.len() < LLM_MIN_MESSAGES {
            return None;
        }
        let split = messages.len().saturating_sub(crate::compact::TAIL_KEEP);
        let split = crate::compact::split_keeping_tool_pairs(messages, split);
        let head = &messages[..split];
        if head.is_empty() {
            return None;
        }
        let folded_tokens = model::estimate::history_tokens(head);
        let summary = vec![
            Message::user(SUMMARY_PROMPT.to_string()),
            Message::assistant_text(format!(
                "{SUMMARY_HEADING}{}",
                "x".repeat(SUMMARY_WORDS_AT_MOST * SUMMARY_BYTES_PER_WORD)
            )),
        ];
        Some(CompactionEstimate {
            folded_messages: head.len(),
            folded_turns: head
                .iter()
                .filter(|message| {
                    message.role == Role::User
                        && !message
                            .parts
                            .iter()
                            .any(|part| matches!(part, Part::ToolResult { .. }))
                })
                .count(),
            folded_tokens,
            summary_tokens: model::estimate::history_tokens(&summary).min(folded_tokens),
        })
    }

    /// Summarize `messages` using `model`, returning a shorter conversation or
    /// the input unchanged (too short to summarize, or the summary wouldn't
    /// shrink it). Never returns an empty conversation. Its caller
    /// ([`crate::maintainer::CompactionMaintainer`]) owns the accept/reject
    /// decision on the result. `called` is set to the model call it made,
    /// when the model answered (its summary may still be set aside).
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) async fn compact(
        &self,
        messages: Vec<Message>,
        model: Arc<dyn Model>,
        called: &mut Option<SummaryCall>,
    ) -> Vec<Message> {
        // Don't even try for trivially short histories.
        if messages.len() < LLM_MIN_MESSAGES {
            return messages;
        }

        // Split head / tail: preserve the last few messages verbatim and
        // summarise everything before them.
        let split = messages.len().saturating_sub(crate::compact::TAIL_KEEP);
        let split = crate::compact::split_keeping_tool_pairs(&messages, split);
        let (head, tail) = (&messages[..split], &messages[split..]);

        if head.is_empty() {
            return messages;
        }

        let transcript = crate::compact::render_transcript(head, LLM_TOOL_RESULT_CAP, true);
        let user_msg = build_summary_user_message(&transcript);

        let mut request = CompletionRequest {
            messages: vec![
                Message::system(SUMMARY_SYSTEM.to_string()),
                Message::user(user_msg),
            ],
            tools: Vec::new(),
            reasoning: None,
            max_tokens: Some(SUMMARY_MAX_TOKENS),
            tool_choice: model::ToolChoice::Auto,
        };
        let redaction_hits = redaction::scrub_messages(&mut request.messages);
        if redaction_hits > 0 {
            tracing::debug!(
                pattern_kinds = redaction_hits,
                "redacted secrets from compaction summarizer request"
            );
        }

        let span = tracing::info_span!(
            "context.compact.summarize",
            compact.head_messages = head.len() as i64,
            compact.transcript_chars = transcript.len() as i64,
            compact.tail_messages = tail.len() as i64,
        );

        let asked = std::time::Instant::now();
        let prompt_tokens = model::estimate::history_tokens(&request.messages);
        let call = model.complete(request).instrument(span.clone());
        let limit = summary_wait(&model.settings(), prompt_tokens);
        let answered = match limit {
            Some(limit) => tokio::time::timeout(limit, call).await.ok(),
            None => Some(call.await),
        };
        let Some(response) = answered else {
            warn!(
                waited_secs = limit.map(|limit| limit.as_secs()),
                "LLM compactor got no answer in time; falling back to mechanical"
            );
            return mechanical_compact(messages);
        };
        let response = match response {
            Ok(r) => r,
            Err(e) => {
                warn!(error = %e, "LLM compactor failed; falling back to mechanical");
                return mechanical_compact(messages);
            }
        };
        // The model answered: its call is the session's, whatever becomes of
        // the summary.
        *called = Some(SummaryCall {
            model: model.name().to_string(),
            input_tokens: response.usage.input_tokens,
            output_tokens: response.usage.output_tokens,
            took_ms: u64::try_from(asked.elapsed().as_millis()).unwrap_or(u64::MAX),
        });

        let summary = response.message.text_content().trim().to_string();
        if summary.is_empty() {
            warn!("LLM compactor returned empty summary; falling back to mechanical");
            return mechanical_compact(messages);
        }

        // Build the result in the same envelope the mechanical compactor uses:
        // a synthetic `user → assistant_text` pair carrying the summary,
        // followed by the tail verbatim.
        let mut result = Vec::with_capacity(2 + tail.len());
        result.push(Message::user(SUMMARY_PROMPT.to_string()));
        result.push(Message::assistant_text(format!(
            "{SUMMARY_HEADING}{summary}"
        )));
        result.extend_from_slice(tail);

        // The tail can begin with an assistant message (a tool-call pulled in
        // by `split_keeping_tool_pairs`), landing it right after the assistant
        // summary — two consecutive same-role messages, which the API rejects
        // (HTTP 400). Coalesce to restore strict alternation, same as the
        // mechanical path (H6).
        let result = crate::compact::coalesce_consecutive_roles(result);

        // Sanity: compare ESTIMATED TOKEN size, not message count — an LLM
        // summary's length is unbounded (only capped by SUMMARY_MAX_TOKENS,
        // a generation limit, not a shrink guarantee), so a verbose-tail
        // history with few but huge messages could pass a count-only check
        // ("6 messages is fewer than 24!") while barely reducing, or even
        // growing, actual context usage. Fall back to the mechanical
        // compactor, which guarantees a no-op-or-shrink over threshold by
        // construction (its summary text is deterministically truncated, not
        // model-generated).
        if model::estimate::history_tokens(&result) >= model::estimate::history_tokens(&messages) {
            return mechanical_compact(messages);
        }

        result
    }
}

fn build_summary_user_message(transcript: &str) -> String {
    format!("Transcript to summarise:\n\n{transcript}")
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;
    use crate::compact::render_transcript;
    use model::{CompletionResponse, ModelError, Part, Role, StopReason, Usage};
    use std::sync::{Mutex, PoisonError};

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
        let msgs = vec![
            Message::system("system instructions"),
            Message::user("hello"),
            Message::assistant_text("hi"),
        ];
        let t = render_for_summary(&msgs);
        assert!(!t.contains("system instructions"));
        assert!(t.contains("USER: hello"));
        assert!(t.contains("ASSISTANT: hi"));
    }

    #[test]
    fn render_transcript_truncates_long_tool_results() {
        let huge = "x".repeat(5000);
        let msg = Message::new(
            Role::Assistant,
            vec![Part::ToolResult {
                call_id: "c1".into(),
                content: huge.into(),
            }],
        );
        let t = render_for_summary(&[msg]);
        assert!(t.contains("TOOL[c1]"));
        assert!(t.ends_with('…'));
        // 1200 chars + ellipsis + "TOOL[c1] → " prefix
        assert!(t.len() < 1500);
    }

    struct RecordingSummaryModel {
        requests: Mutex<Vec<CompletionRequest>>,
    }

    #[async_trait::async_trait]
    impl Model for RecordingSummaryModel {
        fn name(&self) -> &'static str {
            "summary-mock"
        }

        async fn complete(&self, req: CompletionRequest) -> Result<CompletionResponse, ModelError> {
            self.requests
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(req);
            Ok(CompletionResponse {
                message: Message::assistant_text("Short safe summary."),
                usage: Usage::default(),
                stop_reason: StopReason::EndTurn,
            })
        }

        fn stream(&self, _req: CompletionRequest) -> model::BoxStream {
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
            _req: CompletionRequest,
        ) -> Result<CompletionResponse, ModelError> {
            std::future::pending().await
        }

        fn stream(&self, _req: CompletionRequest) -> model::BoxStream {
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

        let requests = model
            .requests
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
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
            wire_text.contains("[redacted:api_key]")
                && wire_text.contains("[redacted:generic_secret]"),
            "summarizer request should carry redaction markers: {wire_text}"
        );
    }
}
