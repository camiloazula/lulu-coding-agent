//! `lulu engine check --efforts`: the effort-level sweep (#356).
//!
//! One fixed prompt is sent at every level lulu could offer, one request each,
//! straight to the server (not through the backends, which would move or refuse
//! a level the model does not take: the point is to see what the server does
//! with each). Each answer is read for what it says about the level: accepted
//! (with the reasoning it did), or refused (with the server's own words). The
//! answers are kept as live fixtures, and a hint says whether the reasoning
//! followed the level, which is how an engine that ignores the hint shows. With
//! one sample per level a spread is not a response: only a trend or a clear
//! step through the levels is (`reasoning_reading`, #367).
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
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

    /// The probes for `amounts` of reasoning tokens, one per level of
    /// [`SWEEP_LEVELS`] in order, as the sweep makes them.
    fn series(amounts: &[u64]) -> Vec<EffortProbe> {
        SWEEP_LEVELS
            .iter()
            .zip(amounts)
            .map(|(level, amount)| accepted(level, *amount))
            .collect()
    }

    #[test]
    fn the_reasoning_tokens_are_read_where_sglang_reports_them() {
        let top_level = serde_json::json!({
            "choices": [{"message": {"content": "27", "reasoning_content": "abc"}}],
            "usage": {"completion_tokens": 333, "reasoning_tokens": 198}
        });
        assert_eq!(
            read(BackendProtocol::OpenAi, &top_level.to_string()).reasoning_tokens,
            Some(198)
        );
        // Where a server sends both, the detailed count wins.
        let both = serde_json::json!({
            "choices": [{"message": {"content": "27"}}],
            "usage": {
                "completion_tokens": 333,
                "reasoning_tokens": 198,
                "completion_tokens_details": {"reasoning_tokens": 31}
            }
        });
        assert_eq!(
            read(BackendProtocol::OpenAi, &both.to_string()).reasoning_tokens,
            Some(31)
        );
    }

    #[test]
    fn the_off_switch_shape_is_named_but_not_read_from_one_sweep() {
        // `none` did least, and the other six did the same: the shape of a switch.
        let switch = series_of_both(
            &[
                Some(0),
                Some(198),
                Some(198),
                Some(198),
                Some(198),
                Some(198),
                Some(198),
            ],
            &[0, 532, 532, 532, 532, 532, 532],
        );
        assert!(shows_off_switch_shape(&switch));
        // The reading stays `Inconclusive`: one sample of `none` cannot tell a
        // switch from a model that sometimes thinks less (see
        // `a_lone_zero_at_none_is_not_a_switch`).
        assert_eq!(reasoning_reading(&switch), ReasoningReading::Inconclusive);
        // The others not all the same: not the shape.
        let spread = series_of_both(
            &[
                Some(0),
                Some(198),
                Some(200),
                Some(198),
                Some(198),
                Some(198),
                Some(198),
            ],
            &[0, 532, 540, 532, 532, 532, 532],
        );
        assert!(!shows_off_switch_shape(&spread));
        // The lowest level did more than the rest: not the shape.
        let inverse = series_of_both(
            &[
                Some(198),
                Some(0),
                Some(0),
                Some(0),
                Some(0),
                Some(0),
                Some(0),
            ],
            &[532, 0, 0, 0, 0, 0, 0],
        );
        assert!(!shows_off_switch_shape(&inverse));
        // Fewer than four accepted levels are too few to name a shape.
        assert!(!shows_off_switch_shape(&switch[..3]));
        // A lowest amount under the token floor (5 under 8) counts as none, so
        // against 198 above it is the shape, and against the same 5 it is a tie.
        let below_floor = series_of_both(
            &[
                Some(5),
                Some(198),
                Some(198),
                Some(198),
                Some(198),
                Some(198),
                Some(198),
            ],
            &[0; 7],
        );
        assert!(shows_off_switch_shape(&below_floor));
        let tie = series_of_both(
            &[
                Some(5),
                Some(5),
                Some(5),
                Some(5),
                Some(5),
                Some(5),
                Some(5),
            ],
            &[0; 7],
        );
        assert!(!shows_off_switch_shape(&tie));
    }

    /// `SGLang` on one model (#224): `none` gave no reasoning, and the six other
    /// levels gave the same 198 tokens each, read from the recorded answers.
    #[test]
    fn the_recorded_sglang_sweep_has_the_off_switch_shape() {
        let answers = [
            include_str!("../../tests/fixtures/engines/sglang/chat-effort-none.json"),
            include_str!("../../tests/fixtures/engines/sglang/chat-effort-minimal.json"),
            include_str!("../../tests/fixtures/engines/sglang/chat-effort-low.json"),
            include_str!("../../tests/fixtures/engines/sglang/chat-effort-medium.json"),
            include_str!("../../tests/fixtures/engines/sglang/chat-effort-high.json"),
            include_str!("../../tests/fixtures/engines/sglang/chat-effort-xhigh.json"),
            include_str!("../../tests/fixtures/engines/sglang/chat-effort-max.json"),
        ];
        let probes: Vec<EffortProbe> = SWEEP_LEVELS
            .iter()
            .zip(answers)
            .map(|(level, text)| EffortProbe {
                level,
                outcome: EffortOutcome::Accepted(read(BackendProtocol::OpenAi, text)),
                elapsed: Duration::ZERO,
            })
            .collect();
        assert!(shows_off_switch_shape(&probes));
        assert_eq!(reasoning_reading(&probes), ReasoningReading::Inconclusive);
        // SGLang reports the count at the top level: the reply to `minimal` had 198.
        assert!(matches!(
            &probes[1].outcome,
            EffortOutcome::Accepted(reading) if reading.reasoning_tokens == Some(198)
        ));
    }

    /// llama.cpp on two templates (#221): `none` gave no reasoning on the
    /// Qwen-style one, whose template reads `enable_thinking`, and reasoned on
    /// gpt-oss's harmony one, which does not; neither reads as a response to
    /// the level from one sample each. Read from the recorded answers.
    #[test]
    fn the_recorded_llamacpp_sweeps_turn_thinking_off_with_none_on_one_template_only() {
        let sweep = |answers: [&str; 7]| -> Vec<EffortProbe> {
            SWEEP_LEVELS
                .iter()
                .zip(answers)
                .map(|(level, text)| EffortProbe {
                    level,
                    outcome: EffortOutcome::Accepted(read(BackendProtocol::OpenAi, text)),
                    elapsed: Duration::ZERO,
                })
                .collect()
        };
        macro_rules! recorded {
            ($model:literal) => {
                [
                    include_str!(concat!(
                        "../../tests/fixtures/engines/llamacpp/chat-effort-none-",
                        $model,
                        ".json"
                    )),
                    include_str!(concat!(
                        "../../tests/fixtures/engines/llamacpp/chat-effort-minimal-",
                        $model,
                        ".json"
                    )),
                    include_str!(concat!(
                        "../../tests/fixtures/engines/llamacpp/chat-effort-low-",
                        $model,
                        ".json"
                    )),
                    include_str!(concat!(
                        "../../tests/fixtures/engines/llamacpp/chat-effort-medium-",
                        $model,
                        ".json"
                    )),
                    include_str!(concat!(
                        "../../tests/fixtures/engines/llamacpp/chat-effort-high-",
                        $model,
                        ".json"
                    )),
                    include_str!(concat!(
                        "../../tests/fixtures/engines/llamacpp/chat-effort-xhigh-",
                        $model,
                        ".json"
                    )),
                    include_str!(concat!(
                        "../../tests/fixtures/engines/llamacpp/chat-effort-max-",
                        $model,
                        ".json"
                    )),
                ]
            };
        }
        let chars = |probes: &[EffortProbe]| -> Vec<u64> {
            probes
                .iter()
                .map(|probe| match &probe.outcome {
                    EffortOutcome::Accepted(reading) => {
                        u64::try_from(reading.reasoning_chars).expect("a length fits")
                    }
                    other => panic!("{other:?}"),
                })
                .collect()
        };
        let ornith = sweep(recorded!("ornith"));
        let reasoned = chars(&ornith);
        assert_eq!(reasoned[0], 0, "none: no reasoning");
        assert!(
            reasoned[1..].iter().all(|&c| c > REASONING_CHAR_FLOOR),
            "{reasoned:?}"
        );
        assert_eq!(reasoning_reading(&ornith), ReasoningReading::Inconclusive);
        let gpt_oss = sweep(recorded!("gpt-oss"));
        let reasoned = chars(&gpt_oss);
        assert!(
            reasoned.iter().all(|&c| c > REASONING_CHAR_FLOOR),
            "{reasoned:?}"
        );
        assert_eq!(reasoning_reading(&gpt_oss), ReasoningReading::Inconclusive);
    }

    /// The probes for `chars` of reasoning text, one per level in order, from a
    /// server that reports no reasoning tokens (oMLX's shape).
    fn series_of_chars(chars: &[usize]) -> Vec<EffortProbe> {
        series_of_both(&[None; 7], chars)
    }

    /// The probes for reasoning `tokens` (where the server reports them) and
    /// `chars` of reasoning text, one per level in order, with a reply of the
    /// same length at every level so only the reasoning varies.
    fn series_of_both(tokens: &[Option<u64>], chars: &[usize]) -> Vec<EffortProbe> {
        SWEEP_LEVELS
            .iter()
            .zip(tokens.iter().zip(chars))
            .map(|(level, (tokens, chars))| EffortProbe {
                level,
                outcome: EffortOutcome::Accepted(Reading {
                    completion_tokens: Some(900),
                    reasoning_tokens: *tokens,
                    reasoning_chars: *chars,
                    answer_chars: 10,
                }),
                elapsed: Duration::ZERO,
            })
            .collect()
    }

    #[test]
    fn the_reasoning_reading_tells_a_changing_level_from_an_ignored_one() {
        let ignored = series(&[100, 110, 95, 105, 98, 102, 108]);
        assert_eq!(reasoning_reading(&ignored), ReasoningReading::Unchanged);
        let changing = series(&[100, 400, 1_500, 2_000]);
        assert_eq!(reasoning_reading(&changing), ReasoningReading::Changed);
        let none = series(&[0, 0, 0, 0]);
        assert_eq!(reasoning_reading(&none), ReasoningReading::NoReasoning);
        // Three accepted levels are too few: one order in three rises by chance.
        assert_eq!(reasoning_reading(&changing[..3]), ReasoningReading::TooFew);
        // A refusal is not an accepted probe.
        let mut with_refusal = changing[..3].to_vec();
        with_refusal.push(EffortProbe {
            level: "max",
            outcome: EffortOutcome::Rejected {
                status: 400,
                body: "no".into(),
            },
            elapsed: Duration::ZERO,
        });
        assert_eq!(reasoning_reading(&with_refusal), ReasoningReading::TooFew);
    }

    /// A real effect still reads as one: reasoning that climbs with the level
    /// (smoothly, so no clear step), reasoning that switches on above `none`
    /// and `minimal` (flat, so a weak rank correlation), and one that falls.
    #[test]
    fn a_real_response_to_the_level_is_still_changed() {
        for (name, amounts) in [
            ("climbs", [0, 120, 300, 520, 900, 1_400, 2_100]),
            ("climbs slowly", [100, 150, 225, 337, 506, 759, 1_139]),
            ("switches on", [0, 0, 1_000, 1_100, 900, 1_200, 1_000]),
            ("switches on flat", [0, 0, 100, 100, 100, 100, 100]),
            ("falls", [2_100, 1_400, 900, 520, 300, 120, 0]),
        ] {
            assert_eq!(
                reasoning_reading(&series(&amounts)),
                ReasoningReading::Changed,
                "{name}"
            );
        }
        // Four accepted levels are enough for a clear one.
        assert_eq!(
            reasoning_reading(&series(&[50, 400, 1_500, 3_000])),
            ReasoningReading::Changed
        );
    }

    /// A spread with no order in it is the model's own: it is neither read as
    /// the engine honouring the level nor, past 1.5 times, as ignoring it.
    #[test]
    fn a_spread_with_no_trend_is_inconclusive() {
        for amounts in [
            [900, 400, 1_500, 600, 1_200, 500, 1_000],
            [400, 1_500, 600, 1_200, 500, 1_000, 900],
            [1_000, 400, 1_300, 500, 1_100, 450, 1_250],
        ] {
            assert_eq!(
                reasoning_reading(&series(&amounts)),
                ReasoningReading::Inconclusive,
                "{amounts:?}"
            );
        }
        // One level that happens to be far off is not a step: the levels on
        // either side of any cut overlap.
        assert_eq!(
            reasoning_reading(&series(&[100, 110, 100, 900, 105, 95, 100])),
            ReasoningReading::Inconclusive
        );
    }

    /// The trend threshold (0.7) is pinned from both sides, at seven levels.
    /// There are 21 pairs, and with no ties tau is (21 - 2k) / 21 for k pairs
    /// out of order. Three out of order is 15/21 = 0.714, a trend; four is
    /// 13/21 = 0.619, not one. So a threshold at 0.5 or 0.6 (5 or 4 pairs
    /// allowed) calls the second a trend, and one at 0.8 or 0.9 (2 or 1 pairs)
    /// refuses the first.
    #[test]
    fn the_trend_threshold_sits_between_three_and_four_pairs_out_of_order() {
        // Swaps (1,2), (3,4), (5,6) of 1..=7 are three pairs out of order.
        let three = [200, 100, 400, 300, 600, 500, 700];
        // Swaps (1,2), (3,4), and 7 before 5 and 6 are four: (2,1), (4,3), (7,5), (7,6).
        let four = [200, 100, 400, 300, 700, 500, 600];
        for (name, mut amounts, trend, reading) in [
            ("three, rising", three, true, ReasoningReading::Changed),
            ("four, rising", four, false, ReasoningReading::Inconclusive),
        ] {
            assert_eq!(rises_or_falls_with_level(&amounts), trend, "{name}");
            // No step either: the reading is the trend's alone.
            assert!(!steps_between_levels(&amounts), "{name}");
            assert_eq!(reasoning_reading(&series(&amounts)), reading, "{name}");
            // Falling is the same order read the other way.
            amounts.reverse();
            assert_eq!(
                rises_or_falls_with_level(&amounts),
                trend,
                "{name}, reversed"
            );
            assert_eq!(
                reasoning_reading(&series(&amounts)),
                reading,
                "{name}, reversed"
            );
        }
    }

    /// A series that climbs within 1.5 times is a real rise, and reads
    /// `Unchanged` all the same: the check for 1.5 times runs first, by
    /// decision (`reasoning_reading`). The trend would call it one.
    #[test]
    fn a_small_real_rise_reads_unchanged() {
        for amounts in [
            &[1_000, 1_100, 1_200, 1_300, 1_400][..],
            &[1_000, 1_080, 1_160, 1_240, 1_320, 1_400, 1_450][..],
        ] {
            assert!(rises_or_falls_with_level(amounts), "{amounts:?}");
            assert_eq!(
                reasoning_reading(&series(amounts)),
                ReasoningReading::Unchanged,
                "{amounts:?}"
            );
        }
    }

    /// A blank is not thinking: an amount under its unit's floor counts as
    /// none, so one character (or a token or two) at `xhigh` and `max`, as from
    /// a server with thinking off, is not a step. The floor itself is thinking.
    #[test]
    fn a_blank_under_the_floor_is_not_a_response() {
        let tokens_with_tail = |tail: u64| -> Vec<EffortProbe> {
            let tokens = [0, 0, 0, 0, 0, tail, tail].map(Some);
            series_of_both(&tokens, &[0; 7])
        };
        let chars_with_tail = |tail: u64| {
            let tail = usize::try_from(tail).expect("a small number");
            series_of_chars(&[0, 0, 0, 0, 0, tail, tail])
        };
        for tail in [1, 2, 5, REASONING_TOKEN_FLOOR - 1] {
            assert_eq!(
                reasoning_reading(&tokens_with_tail(tail)),
                ReasoningReading::NoReasoning,
                "{tail} tokens"
            );
        }
        for tail in [1, 2, 17, REASONING_CHAR_FLOOR - 1] {
            assert_eq!(
                reasoning_reading(&chars_with_tail(tail)),
                ReasoningReading::NoReasoning,
                "{tail} characters"
            );
        }
        // Each floor itself is thinking.
        assert_eq!(
            reasoning_reading(&tokens_with_tail(REASONING_TOKEN_FLOOR)),
            ReasoningReading::Changed
        );
        assert_eq!(
            reasoning_reading(&chars_with_tail(REASONING_CHAR_FLOOR)),
            ReasoningReading::Changed
        );
        // A blank among real thinking changes nothing: it was none already.
        let among = [0, 1, 500, 520, 510, 505, 495].map(Some);
        assert_eq!(
            reasoning_reading(&series_of_both(&among, &[0; 7])),
            ReasoningReading::Changed
        );
    }

    /// The tokens are read only when some level reaches the token floor, and
    /// the characters otherwise, the same whether the server reports zeros or
    /// a blank's token or two: it is not a different reading for a 1 than a 0.
    #[test]
    fn tokens_of_a_blank_fall_back_to_the_characters_like_zeros() {
        let chars = [800, 1_000, 1_300, 1_700, 2_100, 2_400, 2_600];
        for tokens in [0, 1, REASONING_TOKEN_FLOOR - 1] {
            assert_eq!(
                reasoning_reading(&series_of_both(&[Some(tokens); 7], &chars)),
                ReasoningReading::Changed,
                "{tokens} tokens"
            );
        }
        // At the token floor the tokens are the amounts: all alike, unchanged.
        assert_eq!(
            reasoning_reading(&series_of_both(&[Some(REASONING_TOKEN_FLOOR); 7], &chars)),
            ReasoningReading::Unchanged
        );
    }

    /// A brief real thought on a server that reports its reasoning tokens is
    /// not none: the recorded vLLM answer (Qwen3.8, 22 reasoning tokens, 73
    /// characters) read at every level is unchanged, not "no reasoning".
    #[test]
    fn a_brief_recorded_thought_is_not_read_as_none() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/engines/vllm/chat-reasoning.json");
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        let reading = read(BackendProtocol::OpenAi, &text);
        assert_eq!(reading.reasoning_tokens, Some(22));
        assert!(reading.reasoning_chars > 0);
        let probes: Vec<EffortProbe> = SWEEP_LEVELS
            .iter()
            .map(|level| EffortProbe {
                level,
                outcome: EffortOutcome::Accepted(reading.clone()),
                elapsed: Duration::ZERO,
            })
            .collect();
        assert_eq!(reasoning_reading(&probes), ReasoningReading::Unchanged);
        // The 22 tokens count on their own too, with no reasoning text to
        // fall back on (a server that counts its thinking and hides it).
        let hidden = series_of_both(&[Some(22); 7], &[0; 7]);
        assert_eq!(reasoning_reading(&hidden), ReasoningReading::Unchanged);
    }

    /// Only `none` thinking nothing is one sample: it reads `Inconclusive`,
    /// like any lone level far from the rest (a step takes two levels a side).
    /// A model that sometimes answers without thinking looks the same, and one
    /// more level at zero (`minimal`) is a switch.
    #[test]
    fn a_lone_zero_at_none_is_not_a_switch() {
        for amounts in [
            [0, 500, 500, 500, 500, 500, 500],
            [0, 500, 520, 510, 505, 495, 500],
            [500, 500, 500, 500, 500, 500, 0],
        ] {
            assert_eq!(
                reasoning_reading(&series(&amounts)),
                ReasoningReading::Inconclusive,
                "{amounts:?}"
            );
        }
        assert_eq!(
            reasoning_reading(&series(&[0, 0, 500, 500, 500, 500, 500])),
            ReasoningReading::Changed
        );
    }

    /// The reasoning characters oMLX returned for the sweep of Nemotron 3.5
    /// Lightning (0.7.0), `none` to `max`. The engine ignores the level (five
    /// runs per setting had the same mean), and one sample per level spread
    /// 2.15 times and 1.63 times: a 1.5 times rule called both a response.
    const OMLX_CHAT_REASONING_CHARS: [usize; 7] = [2_276, 1_936, 3_233, 1_503, 2_008, 2_988, 2_497];
    const OMLX_MESSAGES_THINKING_CHARS: [usize; 7] =
        [3_195, 1_963, 2_877, 2_988, 2_073, 2_281, 2_513];

    #[test]
    fn the_recorded_omlx_numbers_are_not_a_response_to_the_level() {
        for (api, chars) in [
            ("chat completions", OMLX_CHAT_REASONING_CHARS),
            ("messages", OMLX_MESSAGES_THINKING_CHARS),
        ] {
            let reading = reasoning_reading(&series_of_chars(&chars));
            assert_ne!(reading, ReasoningReading::Changed, "{api}");
            assert_eq!(reading, ReasoningReading::Inconclusive, "{api}");
        }
    }

    /// The same numbers, read from the answers `lulu engine check --efforts`
    /// recorded for oMLX by the code that reads a live answer.
    #[test]
    fn the_recorded_omlx_answers_are_not_a_response_to_the_level() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/engines/omlx");
        for (stem, provider, expected) in [
            ("chat", BackendProtocol::OpenAi, OMLX_CHAT_REASONING_CHARS),
            (
                "messages",
                BackendProtocol::Anthropic,
                OMLX_MESSAGES_THINKING_CHARS,
            ),
        ] {
            let probes: Vec<EffortProbe> = SWEEP_LEVELS
                .iter()
                .map(|level| {
                    let path = dir.join(format!("{stem}-effort-{level}.json"));
                    let text = std::fs::read_to_string(&path)
                        .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
                    EffortProbe {
                        level,
                        outcome: EffortOutcome::Accepted(read(provider, &text)),
                        elapsed: Duration::ZERO,
                    }
                })
                .collect();
            let chars: Vec<usize> = accepted_readings(&probes)
                .iter()
                .map(|reading| reading.reasoning_chars)
                .collect();
            assert_eq!(chars, expected, "{stem}: the numbers the issue records");
            let reading = reasoning_reading(&probes);
            assert_ne!(reading, ReasoningReading::Changed, "{stem}");
            assert_eq!(reading, ReasoningReading::Inconclusive, "{stem}");
        }
    }

    #[test]
    fn the_trend_and_the_step_are_read_from_the_order_only() {
        // One answer far above the rest does not make a trend.
        assert!(!rises_or_falls_with_level(&[1, 2, 1, 1_000_000, 1, 2, 1]));
        // Two or three pairs out of order still make a trend over seven levels.
        assert!(rises_or_falls_with_level(&[1, 3, 2, 4, 5, 7, 6]));
        assert!(!rises_or_falls_with_level(&[1, 5, 2, 6, 3, 7, 4]));
        // A step needs two levels a side and a gap wider than either spread.
        assert!(steps_between_levels(&[0, 10, 500, 520, 510]));
        assert!(!steps_between_levels(&[0, 500, 520, 510, 530]));
        assert!(!steps_between_levels(&[0, 400, 300, 500, 450]));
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
            reply("none", 40, 0),
            reply("minimal", 50, 100),
            reply("low", 80, 400),
            reply("medium", 120, 900),
        ];
        assert_eq!(reasoning_reading(&by_text), ReasoningReading::Changed);

        let reply_only = [
            reply("none", 50, 0),
            reply("minimal", 200, 0),
            reply("low", 900, 0),
            reply("medium", 1_500, 0),
        ];
        assert_eq!(
            reasoning_reading(&reply_only),
            ReasoningReading::ReplyChanged
        );

        // A reply that varies with no order in it is not a response either.
        let noisy_reply = [
            reply("none", 900, 0),
            reply("minimal", 300, 0),
            reply("low", 800, 0),
            reply("medium", 350, 0),
            reply("high", 700, 0),
            reply("xhigh", 400, 0),
            reply("max", 850, 0),
        ];
        assert_eq!(
            reasoning_reading(&noisy_reply),
            ReasoningReading::NoReasoning
        );

        let nothing = [
            reply("none", 50, 0),
            reply("minimal", 55, 0),
            reply("low", 60, 0),
            reply("medium", 52, 0),
        ];
        assert_eq!(reasoning_reading(&nothing), ReasoningReading::NoReasoning);

        let huge = [
            accepted("none", u64::MAX - 100),
            accepted("minimal", u64::MAX - 100),
            accepted("low", (u64::MAX - 100) / 2),
            accepted("medium", (u64::MAX - 100) / 2),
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
