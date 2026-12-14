//! How a sweep's answers are read: tokens or characters, the trend, a blank, a lone zero.

use super::*;

/// The probes for `amounts` of reasoning tokens, one per level of
/// [`SWEEP_LEVELS`] in order, as the sweep makes them.
fn series(amounts: &[u64]) -> Vec<EffortProbe> {
    SWEEP_LEVELS
        .iter()
        .zip(amounts)
        .map(|(level, amount)| accepted(level, *amount))
        .collect()
}

/// The probes for `chars` of reasoning text, one per level in order, from a
/// server that reports no reasoning tokens (oMLX's shape).
fn series_of_chars(chars: &[usize]) -> Vec<EffortProbe> {
    series_of_both(&[None; 7], chars)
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
const OMLX_MESSAGES_THINKING_CHARS: [usize; 7] = [3_195, 1_963, 2_877, 2_988, 2_073, 2_281, 2_513];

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
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/engines/omlx");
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
