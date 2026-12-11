//! Tests of durations, token counts, ages, the footer and short model names.

use super::{ago, approx_tokens, context_used, duration, footer, models, since, tokens};

#[test]
fn durations_read_in_milliseconds_seconds_then_minutes() {
    let cases = [
        (0, "0ms"),
        (12, "12ms"),
        (999, "999ms"),
        (1_000, "1s"),
        (1_234, "1.2s"),
        (1_299, "1.2s"),
        (6_200, "6.2s"),
        (14_000, "14s"),
        (59_999, "59.9s"),
        (60_000, "1m 00s"),
        (125_000, "2m 05s"),
        (125_999, "2m 05s"),
        (3_600_000, "60m 00s"),
    ];
    for (ms, shown) in cases {
        assert_eq!(duration(ms), shown, "{ms}ms");
    }
}

#[test]
fn token_counts_read_as_units_then_thousands_then_millions() {
    let cases = [
        (0, "0"),
        (312, "312"),
        (999, "999"),
        (1_000, "1k"),
        (1_850, "1.8k"),
        (9_999, "9.9k"),
        (10_000, "10k"),
        (38_400, "38k"),
        (999_999, "999k"),
        (1_000_000, "1M"),
        (1_250_000, "1.2M"),
        (38_000_000, "38M"),
    ];
    for (n, shown) in cases {
        assert_eq!(tokens(n), shown, "{n}");
    }
}

/// The footer is the time, then the tokens in and out (§8).
#[test]
fn the_footer_reads_time_then_tokens_in_and_out() {
    assert_eq!(footer(5_400, 1_850, 312), "5.4s · 1.8k in · 312 out");
    assert_eq!(footer(800, 0, 0), "800ms");
}

/// The footer of a turn that ran steps says them and the lines its edits
/// changed before its time and tokens, its time once; one that ran none is
/// the footer as it was.
#[test]
fn a_footer_says_the_work_before_the_time_and_the_tokens() {
    use crate::turn::Tally;
    let work = |steps, added, removed| Tally {
        steps,
        added,
        removed,
    };
    assert_eq!(
        super::work_footer(work(6, 3, 3), 24_800, 6_100, 412),
        "6 steps · +3 −3 · 24.8s · 6.1k in · 412 out"
    );
    assert_eq!(
        super::work_footer(work(1, 0, 0), 5_400, 1_850, 312),
        "1 step · 5.4s · 1.8k in · 312 out"
    );
    assert_eq!(
        super::work_footer(Tally::default(), 5_400, 1_850, 312),
        footer(5_400, 1_850, 312)
    );
    assert_eq!(
        super::work_footer(work(2, 0, 0), 800, 0, 0),
        "2 steps · 800ms"
    );
}

/// The connection test counts a server's models in the singular too.
#[test]
fn models_are_counted_in_the_singular_and_the_plural() {
    assert_eq!(models(0), "0 models");
    assert_eq!(models(1), "1 model");
    assert_eq!(models(12), "12 models");
}

#[test]
fn ages_round_down_to_the_unit_a_person_says() {
    assert_eq!(ago(0), "just now");
    assert_eq!(ago(59), "just now");
    assert_eq!(ago(60), "1m ago");
    assert_eq!(ago(3_599), "59m ago");
    assert_eq!(ago(2 * 3_600 + 59), "2h ago");
    assert_eq!(ago(86_400), "yesterday");
    assert_eq!(ago(3 * 86_400 + 5), "3 days ago");
}

#[test]
fn a_saved_timestamp_reads_as_an_age() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-09-29T12:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    assert_eq!(
        since("2026-09-29T10:00:00Z", now).as_deref(),
        Some("2h ago")
    );
    assert_eq!(
        since("2026-09-28T11:00:00+00:00", now).as_deref(),
        Some("yesterday")
    );
    assert_eq!(
        since("2026-09-29T13:00:00Z", now).as_deref(),
        Some("just now"),
        "a clock ahead is not the future"
    );
    assert_eq!(since("not a time", now), None);
}

/// The context meter's card: one decimal below a hundred of a unit, `~` on
/// an estimate, the window after a slash, the used count alone when the
/// window is unknown.
#[test]
fn the_meter_card_reads_approximate_counts_of_the_window() {
    for (n, shown) in [
        (840, "~840"),
        (1_400, "~1.4K"),
        (7_000, "~7K"),
        (39_149, "~39.1K"),
        (99_999, "~99.9K"),
        (262_144, "~262K"),
        (1_250_000, "~1.2M"),
    ] {
        assert_eq!(approx_tokens(n), shown, "{n}");
    }
    assert_eq!(context_used(39_100, 262_144), "~39.1K / 262K");
    assert_eq!(context_used(39_100, 0), "~39.1K");
}

#[test]
fn the_short_model_name_is_the_ids_first_word() {
    use super::short_model_name;
    assert_eq!(short_model_name("nemotron-3.5-lightning"), "nemotron");
    assert_eq!(short_model_name("mlx-community/Qwen3-30B"), "Qwen3");
    assert_eq!(short_model_name("llama3:8b"), "llama3");
    assert_eq!(short_model_name("o3"), "o3");
    assert_eq!(short_model_name("-odd"), "odd");
}
