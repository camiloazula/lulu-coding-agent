//! `lulu engine check --efforts`: the effort-level sweep.
//!
//! One fixed prompt is sent at every level lulu could offer, one request each,
//! straight to the server (not through the backends, which would move or refuse
//! a level the model does not take: the point is to see what the server does
//! with each). Each answer is read for what it says about the level: accepted
//! (with the reasoning it did), or refused (with the server's own words). The
//! answers are kept as live fixtures, and a hint says whether the reasoning
//! followed the level, which is how an engine that ignores the hint shows. With
//! one sample per level a spread is not a response: only a trend or a clear
//! step through the levels is (`reasoning_reading`).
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
/// Not what lulu offers (that is `providers::engine::effort_levels_of`, per model):
/// a probe list, so a level lulu does not offer is still tried.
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
    /// (`completion_tokens_details.reasoning_tokens`, or `SGLang`'s top-level
    /// `usage.reasoning_tokens`).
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
    /// Fewer than [`MIN_LEVELS_TO_COMPARE`] levels were accepted: too few to
    /// compare, since with three the chance of a rising or a falling order
    /// alone is 1 in 3.
    TooFew,
    /// No reasoning at all at any accepted level (nothing at or above
    /// [`REASONING_CHAR_FLOOR`] characters, or [`REASONING_TOKEN_FLOOR`] tokens
    /// where the server counts them): the model may not think, or its thinking
    /// comes in a field lulu does not read.
    NoReasoning,
    /// The reasoning did not change with the level (largest within 1.5 times
    /// the smallest): the engine may ignore the hint. This check runs before
    /// the trend and the step, so a real rise or fall that small (a series
    /// that climbs from 1,000 to 1,400) reads here too, by decision: see
    /// [`reasoning_reading`].
    Unchanged,
    /// The reasoning rose or fell with the level (a trend through the level
    /// order, or a clear step between its lower and upper levels): the engine
    /// reads it.
    Changed,
    /// The amounts differ by more than 1.5 times, but with no trend through the
    /// level order and no clear step: one sample per level cannot tell the
    /// model's own spread from a response to the level.
    Inconclusive,
    /// No reasoning shows at any accepted level, but the length of the reply
    /// did change with it (by the same rule as `Changed`): the engine reads the
    /// level, and the thinking is not returned (a Messages model with thinking
    /// left off, say).
    ReplyChanged,
}

/// The accepted levels the sweep needs before it compares them. One sample per
/// level is noisy: at three levels one pure-noise ordering in three rises or
/// falls, so no rule over three can tell a response from chance.
pub const MIN_LEVELS_TO_COMPARE: usize = 4;

/// The characters of reasoning below which a level counts as having done none:
/// 32. A server that thinks nothing can still return a blank: a newline or two
/// in `reasoning_content`, or the empty tags of a template (`<think>\n\n</think>`
/// is 17 characters). Read as an amount, one character at `xhigh` and `max`
/// against nothing before them is a clean step (`[0, 0, 0, 0, 0, 1, 1]`): the
/// step rule would read it as the engine honouring the level, and it is a
/// blank. 32 sits above those and below thinking on purpose (a one-line thought
/// is about 70). Tokens have their own floor, [`REASONING_TOKEN_FLOOR`]: a token
/// is about four characters. It applies to the reasoning compared
/// (`reasoning_amounts`), not to the length of the reply, which is never near
/// zero.
pub const REASONING_CHAR_FLOOR: u64 = 32;

/// The reasoning tokens below which a level counts as having done none: 8. An
/// empty think pair is 3 to 5 tokens; a recorded vLLM answer that reasoned
/// briefly ("We need to respond to user... Final: Hi.", 73 characters) reports
/// 22, so 8 keeps real thinking, and a server whose tokens never reach it is
/// read by the characters of reasoning instead (see `reasoning_amounts`).
pub const REASONING_TOKEN_FLOOR: u64 = 8;

/// Send [`SWEEP_PROMPT`] at every level of [`SWEEP_LEVELS`] to `model` at
/// `base_url`, speaking `protocol`, in the order of the list. The
/// `report` (the engine check that ran just before) names the engine and its
/// version for the recording.
pub async fn sweep_effort_levels(
    protocol: BackendProtocol,
    base_url: &str,
    api_key: impl Into<Option<&SecretString>>,
    model: &str,
    official_cloud: bool,
    report: &EngineReport,
) -> EffortSweep {
    let server = Server::new(protocol, base_url, api_key.into()).recording();
    let mut probes = Vec::new();
    let mut recorded = Vec::new();
    for level in SWEEP_LEVELS {
        let (path, body) = request(protocol, model, level, official_cloud);
        let started = Instant::now();
        let answer = server.post(path, &body, PROBE_TIMEOUT).await;
        let elapsed = started.elapsed();
        let outcome = match &answer {
            None => EffortOutcome::NoAnswer,
            Some((status, _, text)) if *status >= 400 => EffortOutcome::Rejected {
                status: *status,
                body: text.clone(),
            },
            Some((_, _, text)) => EffortOutcome::Accepted(read(protocol, text)),
        };
        if let (Some(exchange), true) = (server.exchanges().last(), answer.is_some()) {
            recorded.push(Recorded {
                name: fixture_name(protocol, level, exchange),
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
    protocol: BackendProtocol,
    model: &str,
    level: &str,
    official_cloud: bool,
) -> (&'static str, Value) {
    let messages = json!([{ "role": "user", "content": SWEEP_PROMPT }]);
    match protocol {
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
fn read(protocol: BackendProtocol, text: &str) -> Reading {
    let value: Value = serde_json::from_str(text).unwrap_or(Value::Null);
    let usage = value.get("usage");
    let number = |field: &str| {
        usage
            .and_then(|usage| usage.get(field))
            .and_then(Value::as_u64)
    };
    match protocol {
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
                // SGLang reports the count at the top level of `usage`; a server
                // that sends both gets the detailed one.
                reasoning_tokens: usage
                    .and_then(|usage| usage.get("completion_tokens_details"))
                    .and_then(|details| details.get("reasoning_tokens"))
                    .and_then(Value::as_u64)
                    .or_else(|| number("reasoning_tokens")),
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
fn fixture_name(protocol: BackendProtocol, level: &str, exchange: &Exchange) -> String {
    let stem = if exchange.status >= 400 {
        "error-effort"
    } else if protocol == BackendProtocol::Anthropic {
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

/// Whether `amounts`, in the order of the levels, rise or fall with the level:
/// Kendall's rank correlation over every pair of levels (a pair that ties
/// counts for neither side) is at least 0.7 in size. Only the order is read, so
/// one huge answer cannot make a trend. Seven levels have 21 pairs, so tau is
/// (21 - 2k) / 21 with k pairs out of order and no ties: k = 3 is 15/21 = 0.714
/// (a trend), k = 4 is 13/21 = 0.619 (not). Pure noise passes about 3% of
/// seven-level series, or one in thirty-three (the tests pin both sides of 0.7).
fn rises_or_falls_with_level(amounts: &[u64]) -> bool {
    let mut rising = 0_usize;
    let mut falling = 0_usize;
    for (at, earlier) in amounts.iter().enumerate() {
        for later in &amounts[at + 1..] {
            match later.cmp(earlier) {
                std::cmp::Ordering::Greater => rising += 1,
                std::cmp::Ordering::Less => falling += 1,
                std::cmp::Ordering::Equal => {}
            }
        }
    }
    let pairs = amounts.len() * (amounts.len() - 1) / 2;
    10 * rising.abs_diff(falling) >= 7 * pairs
}

/// Whether the levels split into a lower and an upper part, at least two levels
/// each, whose amounts do not overlap and sit further apart than the widest
/// spread inside either part: a switch the level makes (`none` thinking about
/// nothing while the rest think), which a rank correlation under-reads when the
/// parts are flat. Seven levels of pure noise pass it alone about 1 series in 70
/// to 90 (1.2 to 1.4%, the same at 20, 30 and 40% spread; normal draws give 1 in
/// 85, lognormal 1 in 72 to 79); with the trend, the whole reading passes 3 to
/// 4%.
fn steps_between_levels(amounts: &[u64]) -> bool {
    (2..=amounts.len().saturating_sub(2)).any(|cut| {
        let (lower, upper) = amounts.split_at(cut);
        let bounds = |part: &[u64]| {
            (
                part.iter().copied().min().unwrap_or(0),
                part.iter().copied().max().unwrap_or(0),
            )
        };
        let ((lower_min, lower_max), (upper_min, upper_max)) = (bounds(lower), bounds(upper));
        let gap = if upper_min > lower_max {
            upper_min - lower_max
        } else if lower_min > upper_max {
            lower_min - upper_max
        } else {
            return false;
        };
        gap > (lower_max - lower_min).max(upper_max - upper_min)
    })
}

/// Whether `amounts` more than 1.5 times apart answer to the level: a trend
/// through the order of the levels, or a clear step in it. Anything else is a
/// spread one sample per level cannot tell from the model's own noise.
fn answers_to_level(amounts: &[u64]) -> bool {
    rises_or_falls_with_level(amounts) || steps_between_levels(amounts)
}

/// The reasoning each accepted probe did, as one number to compare: the tokens
/// the server reports as reasoning where every accepted probe reports them and
/// at least one reaches [`REASONING_TOKEN_FLOOR`], else the characters of
/// reasoning in the answers (a server that reports no tokens, or only a blank's,
/// may still return reasoning text). An amount under its unit's floor counts as
/// zero: a blank is not thinking.
fn reasoning_amounts(readings: &[&Reading]) -> Vec<u64> {
    let tokens: Vec<u64> = readings
        .iter()
        .filter_map(|reading| reading.reasoning_tokens)
        .collect();
    let (amounts, floor) =
        if tokens.len() == readings.len() && tokens.iter().any(|n| *n >= REASONING_TOKEN_FLOOR) {
            (tokens, REASONING_TOKEN_FLOOR)
        } else {
            let chars = readings
                .iter()
                .map(|reading| reading.reasoning_chars as u64)
                .collect();
            (chars, REASONING_CHAR_FLOOR)
        };
    amounts
        .into_iter()
        .map(|amount| if amount < floor { 0 } else { amount })
        .collect()
}

/// What the accepted probes say about the level changing the reasoning. The
/// probes are in the order of [`SWEEP_LEVELS`], as the sweep makes them: the
/// order is what a trend is read against. Each level has one sample at the
/// model's default temperature, so a spread alone is not a response; see
/// [`rises_or_falls_with_level`] and [`steps_between_levels`] for what is.
///
/// The check for "within 1.5 times" runs before the trend and the step, on
/// purpose: a real rise or fall that small (a strictly rising `[1000, 1100,
/// 1200, 1300, 1400]`) reads `Unchanged`, not `Changed`. One sample per level
/// moves by 20 to 40% on its own, so a series inside 1.5 times is the band noise
/// fills, and a trend there is no evidence: judged on pure noise (400,000
/// series per row, 20 to 40% spread) dropping the check would raise the false
/// `Changed` at four levels from 7 to 14% to 15% (double, at the low end of the
/// spread) and by up to a point at seven (3.0 to 3.9% with it, 3.9% without).
/// `Unchanged` only says the engine "may" ignore the hint, and an effect under
/// 1.5 times is not one a level choice can be relied on for.
#[must_use]
pub fn reasoning_reading(probes: &[EffortProbe]) -> ReasoningReading {
    let readings = accepted_readings(probes);
    if readings.len() < MIN_LEVELS_TO_COMPARE {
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
        return if replies.len() == readings.len()
            && !within_one_and_a_half(&replies)
            && answers_to_level(&replies)
        {
            ReasoningReading::ReplyChanged
        } else {
            ReasoningReading::NoReasoning
        };
    }
    if within_one_and_a_half(&amounts) {
        ReasoningReading::Unchanged
    } else if answers_to_level(&amounts) {
        ReasoningReading::Changed
    } else {
        ReasoningReading::Inconclusive
    }
}

/// Whether the lowest level did less reasoning than every other accepted level,
/// and those all did the same: the shape of an off switch. One sweep cannot
/// tell that from a model that sometimes thinks less (see
/// `a_lone_zero_at_none_is_not_a_switch`), so [`reasoning_reading`] stays
/// `Inconclusive` for it; the printed reading says what the shape is.
#[must_use]
pub fn shows_off_switch_shape(probes: &[EffortProbe]) -> bool {
    let readings = accepted_readings(probes);
    if readings.len() < MIN_LEVELS_TO_COMPARE {
        return false;
    }
    let amounts = reasoning_amounts(&readings);
    let Some((lowest, rest)) = amounts.split_first() else {
        return false;
    };
    let Some(top) = rest.first() else {
        return false;
    };
    rest.iter().all(|amount| amount == top) && lowest < top
}

/// The files a sweep's recording writes, relative to the fixtures directory:
/// each answer under `<engine>/` and its `.provenance` sidecar (`live`, the
/// engine's version, the request that got it and the day it was recorded),
/// as an engine check's recording does.
#[must_use]
pub fn sweep_recording_files(sweep: &EffortSweep, date: &str) -> Vec<(String, String)> {
    super::check::recorded_files(
        &sweep.recorded,
        &super::check::RecordedRun {
            engine: sweep.engine,
            endpoint: &sweep.endpoint,
            version: sweep.version.as_deref(),
            model: &sweep.model,
            date,
            command: "lulu engine check --efforts",
        },
    )
}

#[cfg(test)]
mod tests;
