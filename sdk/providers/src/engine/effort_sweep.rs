//! `lulu engine check --efforts`: the effort-level sweep (#356).
//!
//! One fixed prompt is sent at every level lulu could offer, one request each,
//! straight to the server (not through the backends, which would move or refuse
//! a level the model does not take: the point is to see what the server does
//! with each). Each answer is read for what it says about the level: accepted
//! (with the reasoning it did), or refused (with the server's own words). The
//! answers are kept as live fixtures, and a hint says whether the reasoning
//! changed with the level, which is how an engine that ignores the hint shows.
//!
//! This is a measurement of one model with one prompt: an engine-level answer
//! is recorded only after a second model with another template agrees
//! (`docs/design/engines.md`). It costs tokens, so it runs only when asked.

use std::time::{Duration, Instant};

use model::BackendProtocol;
use secrecy::SecretString;
use serde_json::{json, Value};

use super::adapter::{Exchange, Server};
use super::check::{EngineReport, Recorded};

/// Every effort level any protocol names, weakest first: what the sweep sends.
/// Not what lulu offers (that is `providers::effort_level_names`, per protocol
/// and per model): a probe list, so a level lulu does not offer is still
/// tried.
pub const SWEEP_LEVELS: [&str; 7] = ["none", "minimal", "low", "medium", "high", "xhigh", "max"];

/// The one prompt every level gets, so the tables of different engines
/// compare: a small problem that takes a model some reasoning to answer.
pub const SWEEP_PROMPT: &str = "A farmer has 17 sheep. All but 9 run away, then he buys twice as \
    many as ran away. How many sheep does he have now? Think it through, then answer with the \
    number.";

/// The tokens each probe may use in all (reasoning and answer).
const SWEEP_MAX_TOKENS: u32 = 4_096;

/// How long one probe may take. A probe that reaches it is recorded as having
/// had no answer, never waited on and never retried.
const PROBE_TIMEOUT: Duration = Duration::from_mins(5);

/// What one accepted probe's answer says it did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// The tokens the server reports for the reply, reasoning included.
    pub completion_tokens: Option<u64>,
    /// The part of them it reports as reasoning, when it reports one
    /// (`completion_tokens_details.reasoning_tokens`).
    pub reasoning_tokens: Option<u64>,
    /// The characters of reasoning in the answer (`reasoning`,
    /// `reasoning_content`, or Messages `thinking` blocks).
    pub reasoning_chars: usize,
    /// The characters of the answer itself.
    pub answer_chars: usize,
}

/// What the server did with one level.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EffortOutcome {
    Accepted(Reading),
    /// Refused, with the server's words.
    Rejected {
        status: u16,
        body: String,
    },
    /// No answer within the probe's time.
    NoAnswer,
}

/// One level's probe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffortProbe {
    pub level: &'static str,
    pub outcome: EffortOutcome,
    pub elapsed: Duration,
}

/// What the sweep found on one server for one model.
#[derive(Debug)]
pub struct EffortSweep {
    pub endpoint: String,
    pub model: String,
    pub engine: model::Engine,
    pub version: Option<String>,
    pub probes: Vec<EffortProbe>,
    /// Each answer worth keeping, under the fixture name it is saved as.
    pub recorded: Vec<Recorded>,
}

/// What the accepted probes say about the level changing the reasoning.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReasoningReading {
    /// Fewer than three levels were accepted: too few to compare.
    TooFew,
    /// No reasoning at all at any accepted level: the model may not think, or
    /// its thinking comes in a field lulu does not read.
    NoReasoning,
    /// The reasoning did not change with the level (largest within 1.5 times
    /// the smallest): the engine may ignore the hint.
    Unchanged,
    /// The reasoning changed with the level.
    Changed,
    /// No reasoning shows at any accepted level, but the length of the reply
    /// did change with it: the engine reads the level, and the thinking is not
    /// returned (a Messages model with thinking left off, say).
    ReplyChanged,
}

/// Send [`SWEEP_PROMPT`] at every level of [`SWEEP_LEVELS`] to `model` at
/// `base_url`, speaking `provider`'s protocol, in the order of the list. The
/// `report` (the engine check that ran just before) names the engine and its
/// version for the recording.
pub async fn sweep_effort_levels(
    provider: BackendProtocol,
    base_url: &str,
    api_key: impl Into<Option<&SecretString>>,
    model: &str,
    official_cloud: bool,
    report: &EngineReport,
) -> EffortSweep {
    let server = Server::new(provider, base_url, api_key.into()).recording();
    let mut probes = Vec::new();
    let mut recorded = Vec::new();
    for level in SWEEP_LEVELS {
        let (path, body) = request(provider, model, level, official_cloud);
        let started = Instant::now();
        let answer = server.post(path, &body, PROBE_TIMEOUT).await;
        let elapsed = started.elapsed();
        let outcome = match &answer {
            None => EffortOutcome::NoAnswer,
            Some((status, _, text)) if *status >= 400 => EffortOutcome::Rejected {
                status: *status,
                body: text.clone(),
            },
            Some((_, _, text)) => EffortOutcome::Accepted(read(provider, text)),
        };
        if let (Some(exchange), true) = (server.exchanges().last(), answer.is_some()) {
            recorded.push(Recorded {
                name: fixture_name(provider, level, exchange),
                exchange: exchange.clone(),
            });
        }
        probes.push(EffortProbe {
            level,
            outcome,
            elapsed,
        });
    }
    EffortSweep {
        endpoint: base_url.to_string(),
        model: model.to_string(),
        engine: report.engine,
        version: report.version.clone(),
        probes,
        recorded,
    }
}

/// The path and body of a probe at `level`. `OpenAI`'s own cloud takes its
/// reply limit as `max_completion_tokens` (its reasoning models refuse
/// `max_tokens`, which would read as every level refused); a server of
/// another make takes `max_tokens`, as a turn sends it.
fn request(
    provider: BackendProtocol,
    model: &str,
    level: &str,
    official_cloud: bool,
) -> (&'static str, Value) {
    let messages = json!([{ "role": "user", "content": SWEEP_PROMPT }]);
    match provider {
        BackendProtocol::Anthropic => (
            "v1/messages",
            json!({
                "model": model,
                "max_tokens": SWEEP_MAX_TOKENS,
                "messages": messages,
                "output_config": { "effort": level },
            }),
        ),
        BackendProtocol::OpenAi => {
            let mut body = json!({
                "model": model,
                "stream": false,
                "messages": messages,
                "reasoning_effort": level,
            });
            let limit = if official_cloud {
                "max_completion_tokens"
            } else {
                "max_tokens"
            };
            body[limit] = json!(SWEEP_MAX_TOKENS);
            ("v1/chat/completions", body)
        }
    }
}

/// What an accepted answer says it did.
fn read(provider: BackendProtocol, text: &str) -> Reading {
    let value: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let usage = value.get("usage");
    let number = |field: &str| {
        usage
            .and_then(|usage| usage.get(field))
            .and_then(Value::as_u64)
    };
    match provider {
        BackendProtocol::OpenAi => {
            let message = value
                .get("choices")
                .and_then(|choices| choices.get(0))
                .and_then(|choice| choice.get("message"));
            let chars = |field: &str| {
                message
                    .and_then(|message| message.get(field))
                    .and_then(Value::as_str)
                    .map_or(0, |text| text.chars().count())
            };
            Reading {
                completion_tokens: number("completion_tokens"),
                reasoning_tokens: usage
                    .and_then(|usage| usage.get("completion_tokens_details"))
                    .and_then(|details| details.get("reasoning_tokens"))
                    .and_then(Value::as_u64),
                reasoning_chars: chars("reasoning").max(chars("reasoning_content")),
                answer_chars: chars("content"),
            }
        }
        BackendProtocol::Anthropic => {
            let blocks = value
                .get("content")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let chars = |kind: &str, field: &str| -> usize {
                blocks
                    .iter()
                    .filter(|block| block.get("type").and_then(Value::as_str) == Some(kind))
                    .filter_map(|block| block.get(field).and_then(Value::as_str))
                    .map(|text| text.chars().count())
                    .sum()
            };
            Reading {
                completion_tokens: number("output_tokens"),
                reasoning_tokens: None,
                reasoning_chars: chars("thinking", "thinking"),
                answer_chars: chars("text", "text"),
            }
        }
    }
}

/// The fixture an answer at `level` is saved as: the body of an accepted one
/// under `chat-effort-<level>` (`messages-effort-<level>` over Messages), a
/// refusal under `error-effort-<level>`.
fn fixture_name(provider: BackendProtocol, level: &str, exchange: &Exchange) -> String {
    let stem = if exchange.status >= 400 {
        "error-effort"
    } else if provider == BackendProtocol::Anthropic {
        "messages-effort"
    } else {
        "chat-effort"
    };
    let extension = if serde_json::from_str::<Value>(&exchange.body).is_ok() {
        "json"
    } else {
        "txt"
    };
    format!("{stem}-{level}.{extension}")
}

/// The accepted probes' answers.
fn accepted_readings(probes: &[EffortProbe]) -> Vec<&Reading> {
    probes
        .iter()
        .filter_map(|probe| match &probe.outcome {
            EffortOutcome::Accepted(reading) => Some(reading),
            _ => None,
        })
        .collect()
}

/// Whether `amounts` all sit within 1.5 times of the smallest (and the smallest
/// is not zero). Widened, so a server's huge number cannot overflow it.
fn within_one_and_a_half(amounts: &[u64]) -> bool {
    let min = amounts.iter().copied().min().unwrap_or(0);
    let max = amounts.iter().copied().max().unwrap_or(0);
    min > 0 && u128::from(max) * 2 <= u128::from(min) * 3
}

/// The reasoning each accepted probe did, as one number to compare: the tokens
/// the server reports as reasoning where every accepted probe reports them and
/// at least one is not zero, else the characters of reasoning in the answers (a
/// server that reports 0 tokens may still return reasoning text).
fn reasoning_amounts(readings: &[&Reading]) -> Vec<u64> {
    let tokens: Vec<u64> = readings
        .iter()
        .filter_map(|reading| reading.reasoning_tokens)
        .collect();
    if tokens.len() == readings.len() && tokens.iter().any(|n| *n > 0) {
        tokens
    } else {
        readings
            .iter()
            .map(|reading| reading.reasoning_chars as u64)
            .collect()
    }
}

/// What the accepted probes say about the level changing the reasoning.
#[must_use]
pub fn reasoning_reading(probes: &[EffortProbe]) -> ReasoningReading {
    let readings = accepted_readings(probes);
    if readings.len() < 3 {
        return ReasoningReading::TooFew;
    }
    let amounts = reasoning_amounts(&readings);
    if amounts.iter().all(|n| *n == 0) {
        // No reasoning shows anywhere. Over Messages a model only returns
        // thinking blocks when thinking is on, which the sweep leaves to the
        // model, so the length of the reply is what is left to compare.
        let replies: Vec<u64> = readings
            .iter()
            .filter_map(|reading| reading.completion_tokens)
            .collect();
        return if replies.len() == readings.len() && !within_one_and_a_half(&replies) {
            ReasoningReading::ReplyChanged
        } else {
            ReasoningReading::NoReasoning
        };
    }
    if within_one_and_a_half(&amounts) {
        ReasoningReading::Unchanged
    } else {
        ReasoningReading::Changed
    }
}

/// The files a sweep's recording writes, relative to the fixtures directory:
/// each answer under `<engine>/` and its `.provenance` sidecar (`live`, the
/// engine's version, the request that got it and the day it was recorded),
/// as an engine check's recording does.
#[must_use]
pub fn sweep_recording_files(sweep: &EffortSweep, date: &str) -> Vec<(String, String)> {
    super::check::recorded_files(
        &sweep.recorded,
        sweep.engine,
        &sweep.endpoint,
        sweep.version.as_deref(),
        &sweep.model,
        date,
        "lulu engine check --efforts",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepted(level: &'static str, reasoning: u64) -> EffortProbe {
        EffortProbe {
            level,
            outcome: EffortOutcome::Accepted(Reading {
                completion_tokens: Some(reasoning + 20),
                reasoning_tokens: Some(reasoning),
                reasoning_chars: 0,
                answer_chars: 10,
            }),
            elapsed: Duration::from_secs(1),
        }
    }

    #[test]
    fn an_openai_answer_is_read_for_its_reasoning() {
        let body = json!({
            "choices": [{"message": {"content": "27", "reasoning": "let me think"}}],
            "usage": {
                "completion_tokens": 40,
                "completion_tokens_details": {"reasoning_tokens": 31}
            }
        })
        .to_string();
        assert_eq!(
            read(BackendProtocol::OpenAi, &body),
            Reading {
                completion_tokens: Some(40),
                reasoning_tokens: Some(31),
                reasoning_chars: 12,
                answer_chars: 2,
            }
        );
        // `reasoning_content`, and no token detail.
        let body = json!({
            "choices": [{"message": {"content": "27", "reasoning_content": "abc"}}],
            "usage": {"completion_tokens": 9}
        })
        .to_string();
        let reading = read(BackendProtocol::OpenAi, &body);
        assert_eq!(reading.reasoning_tokens, None);
        assert_eq!(reading.reasoning_chars, 3);
    }

    #[test]
    fn a_messages_answer_is_read_for_its_thinking_blocks() {
        let body = json!({
            "content": [
                {"type": "thinking", "thinking": "hmm ok"},
                {"type": "text", "text": "27"}
            ],
            "usage": {"output_tokens": 18}
        })
        .to_string();
        assert_eq!(
            read(BackendProtocol::Anthropic, &body),
            Reading {
                completion_tokens: Some(18),
                reasoning_tokens: None,
                reasoning_chars: 6,
                answer_chars: 2,
            }
        );
    }

    #[test]
    fn the_request_names_the_level_in_the_protocols_own_field() {
        let (path, body) = request(BackendProtocol::OpenAi, "m", "xhigh", false);
        assert_eq!(path, "v1/chat/completions");
        assert_eq!(body["reasoning_effort"], "xhigh");
        assert_eq!(body["messages"][0]["content"], SWEEP_PROMPT);
        let (path, body) = request(BackendProtocol::Anthropic, "m", "max", false);
        assert_eq!(path, "v1/messages");
        assert_eq!(body["output_config"]["effort"], "max");
    }

    #[test]
    fn the_reasoning_reading_tells_a_changing_level_from_an_ignored_one() {
        let ignored = [
            accepted("low", 100),
            accepted("medium", 110),
            accepted("high", 95),
        ];
        assert_eq!(reasoning_reading(&ignored), ReasoningReading::Unchanged);
        let changing = [
            accepted("low", 100),
            accepted("medium", 400),
            accepted("high", 1_500),
        ];
        assert_eq!(reasoning_reading(&changing), ReasoningReading::Changed);
        let none = [
            accepted("low", 0),
            accepted("medium", 0),
            accepted("high", 0),
        ];
        assert_eq!(reasoning_reading(&none), ReasoningReading::NoReasoning);
        assert_eq!(reasoning_reading(&changing[..2]), ReasoningReading::TooFew);
        // A refusal is not an accepted probe.
        let mut with_refusal = changing.to_vec();
        with_refusal.push(EffortProbe {
            level: "max",
            outcome: EffortOutcome::Rejected {
                status: 400,
                body: "no".into(),
            },
            elapsed: Duration::ZERO,
        });
        assert_eq!(reasoning_reading(&with_refusal), ReasoningReading::Changed);
    }

    /// The sweep against a scripted server: every level is sent in order, a
    /// refusal is kept with the server's words, the accepted answers are read,
    /// and the recording names each answer with a `live` sidecar.
    #[tokio::test]
    async fn the_sweep_sends_every_level_and_keeps_what_each_answered() {
        use crate::engine::check::{CountCheck, EngineFound, OverflowCheck};
        let ok = |reasoning: u64| {
            (
                200,
                "application/json",
                json!({
                    "choices": [{"message": {"content": "27"}}],
                    "usage": {
                        "completion_tokens": reasoning + 5,
                        "completion_tokens_details": {"reasoning_tokens": reasoning}
                    }
                })
                .to_string(),
            )
        };
        let refused = (
            400,
            "application/json",
            json!({"error": {"message": "Unexpected reasoning effort"}}).to_string(),
        );
        // none, minimal, low, medium, high, xhigh, max
        let (root, mut seen) = crate::http::serve_scripted(vec![
            ok(100),
            refused.clone(),
            ok(100),
            ok(120),
            ok(90),
            ok(110),
            refused,
        ])
        .await;
        let report = EngineReport {
            endpoint: format!("{root}/v1"),
            model: "m".into(),
            engine: model::Engine::Vllm,
            how: EngineFound::Configured,
            version: Some("0.31.0".into()),
            limits: None,
            count: CountCheck::NoEndpoint,
            overflow: OverflowCheck::Skipped("test"),
            recorded: Vec::new(),
        };
        let sweep = sweep_effort_levels(
            BackendProtocol::OpenAi,
            &format!("{root}/v1"),
            None,
            "m",
            false,
            &report,
        )
        .await;

        let sent: Vec<String> = std::iter::from_fn(|| seen.try_recv().ok())
            .map(|body| {
                serde_json::from_str::<Value>(&body).expect("json")["reasoning_effort"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()
            })
            .collect();
        assert_eq!(sent, SWEEP_LEVELS);

        let outcome = |level: &str| {
            sweep
                .probes
                .iter()
                .find(|probe| probe.level == level)
                .map(|probe| probe.outcome.clone())
                .expect("probed")
        };
        assert!(matches!(
            outcome("minimal"),
            EffortOutcome::Rejected { status: 400, ref body } if body.contains("Unexpected")
        ));
        assert!(matches!(outcome("max"), EffortOutcome::Rejected { .. }));
        assert!(matches!(
            outcome("low"),
            EffortOutcome::Accepted(Reading {
                reasoning_tokens: Some(100),
                ..
            })
        ));
        // Five accepted, 90 to 120 tokens: the level changed nothing.
        assert_eq!(
            reasoning_reading(&sweep.probes),
            ReasoningReading::Unchanged
        );

        let files: std::collections::BTreeMap<_, _> = sweep_recording_files(&sweep, "2026-10-08")
            .into_iter()
            .collect();
        assert!(files.contains_key("vllm/chat-effort-low.json"));
        assert!(files.contains_key("vllm/error-effort-minimal.json"));
        let sidecar = &files["vllm/error-effort-max.json.provenance"];
        assert!(sidecar.starts_with("provenance: live (lulu engine check --efforts)"));
        assert!(sidecar.contains("version: 0.31.0"), "{sidecar}");
        assert!(
            sidecar.contains("(HTTP 400), model m, on 2026-10-08"),
            "{sidecar}"
        );
    }
    /// `OpenAI`'s own cloud refuses `max_tokens` on its reasoning models, so the
    /// sweep would read every level as refused for the wrong reason.
    #[test]
    fn the_official_openai_cloud_gets_max_completion_tokens() {
        let (_, own) = request(BackendProtocol::OpenAi, "m", "low", true);
        assert_eq!(own["max_completion_tokens"], SWEEP_MAX_TOKENS);
        assert!(own.get("max_tokens").is_none());
        let (_, other) = request(BackendProtocol::OpenAi, "m", "low", false);
        assert_eq!(other["max_tokens"], SWEEP_MAX_TOKENS);
        assert!(other.get("max_completion_tokens").is_none());
    }

    fn reply(level: &'static str, completion: u64, reasoning_chars: usize) -> EffortProbe {
        EffortProbe {
            level,
            outcome: EffortOutcome::Accepted(Reading {
                completion_tokens: Some(completion),
                reasoning_tokens: Some(0),
                reasoning_chars,
                answer_chars: 2,
            }),
            elapsed: Duration::ZERO,
        }
    }

    /// A server that reports 0 reasoning tokens but returns reasoning text is
    /// read by the text; with no reasoning anywhere, the reply length is what is
    /// left (a Messages model with thinking off); a huge number cannot overflow.
    #[test]
    fn the_reading_falls_back_from_zero_tokens_to_text_and_then_to_the_reply() {
        let by_text = [
            reply("low", 50, 100),
            reply("medium", 80, 400),
            reply("high", 120, 900),
        ];
        assert_eq!(reasoning_reading(&by_text), ReasoningReading::Changed);

        let reply_only = [
            reply("low", 50, 0),
            reply("medium", 200, 0),
            reply("high", 900, 0),
        ];
        assert_eq!(
            reasoning_reading(&reply_only),
            ReasoningReading::ReplyChanged
        );

        let nothing = [
            reply("low", 50, 0),
            reply("medium", 55, 0),
            reply("high", 60, 0),
        ];
        assert_eq!(reasoning_reading(&nothing), ReasoningReading::NoReasoning);

        let huge = [
            accepted("low", u64::MAX - 100),
            accepted("medium", u64::MAX - 100),
            accepted("high", (u64::MAX - 100) / 2),
        ];
        assert_eq!(reasoning_reading(&huge), ReasoningReading::Changed);
    }

    #[test]
    fn the_names_keep_accepted_and_refused_answers_apart() {
        let exchange = |status| Exchange {
            method: "POST",
            path: "v1/chat/completions".to_string(),
            status,
            body: "{}".to_string(),
        };
        assert_eq!(
            fixture_name(BackendProtocol::OpenAi, "low", &exchange(200)),
            "chat-effort-low.json"
        );
        assert_eq!(
            fixture_name(BackendProtocol::Anthropic, "max", &exchange(200)),
            "messages-effort-max.json"
        );
        assert_eq!(
            fixture_name(BackendProtocol::OpenAi, "high", &exchange(400)),
            "error-effort-high.json"
        );
    }
}
