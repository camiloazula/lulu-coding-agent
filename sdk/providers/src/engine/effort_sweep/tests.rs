//! The effort sweep's tests: the answers it reads, the recorded sweeps, and the sweep itself.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

mod reading;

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
        include_str!("../../../tests/fixtures/engines/sglang/chat-effort-none.json"),
        include_str!("../../../tests/fixtures/engines/sglang/chat-effort-minimal.json"),
        include_str!("../../../tests/fixtures/engines/sglang/chat-effort-low.json"),
        include_str!("../../../tests/fixtures/engines/sglang/chat-effort-medium.json"),
        include_str!("../../../tests/fixtures/engines/sglang/chat-effort-high.json"),
        include_str!("../../../tests/fixtures/engines/sglang/chat-effort-xhigh.json"),
        include_str!("../../../tests/fixtures/engines/sglang/chat-effort-max.json"),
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
                    "../../../tests/fixtures/engines/llamacpp/chat-effort-none-",
                    $model,
                    ".json"
                )),
                include_str!(concat!(
                    "../../../tests/fixtures/engines/llamacpp/chat-effort-minimal-",
                    $model,
                    ".json"
                )),
                include_str!(concat!(
                    "../../../tests/fixtures/engines/llamacpp/chat-effort-low-",
                    $model,
                    ".json"
                )),
                include_str!(concat!(
                    "../../../tests/fixtures/engines/llamacpp/chat-effort-medium-",
                    $model,
                    ".json"
                )),
                include_str!(concat!(
                    "../../../tests/fixtures/engines/llamacpp/chat-effort-high-",
                    $model,
                    ".json"
                )),
                include_str!(concat!(
                    "../../../tests/fixtures/engines/llamacpp/chat-effort-xhigh-",
                    $model,
                    ".json"
                )),
                include_str!(concat!(
                    "../../../tests/fixtures/engines/llamacpp/chat-effort-max-",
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
