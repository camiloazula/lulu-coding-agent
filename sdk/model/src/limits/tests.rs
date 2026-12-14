//! A request's limits: no window, a better source winning, and merging.

use super::*;

#[test]
fn unknown_means_no_window() {
    assert_eq!(ModelLimits::UNKNOWN.window_tokens(), 0);
    assert_eq!(ModelLimits::default(), ModelLimits::UNKNOWN);
    assert_eq!(
        ModelLimits::with_window(8_192, LimitSource::Engine).window_tokens(),
        8_192
    );
}

/// The precedence order of the decisions table: configured > engine >
/// official-cloud facts > advertised > training maximum.
#[test]
fn a_limit_from_a_better_source_wins() {
    let order = LimitSource::ALL;
    for (better_at, better) in order.iter().enumerate() {
        for worse in &order[better_at + 1..] {
            let winner = Limit::new(1, *worse).or_better(Some(Limit::new(2, *better)));
            assert_eq!(winner.source, *better, "{better:?} over {worse:?}");
            let winner = Limit::new(2, *better).or_better(Some(Limit::new(1, *worse)));
            assert_eq!(winner.source, *better, "{better:?} over {worse:?}");
        }
    }
}

/// The training maximum is no limit and has no source to rank: a newer
/// reading's wins, and one reading's alone is kept.
#[test]
fn merging_carries_the_training_maximum() {
    let maximum = |tokens| ModelLimits {
        training_max: tokens,
        ..ModelLimits::UNKNOWN
    };
    assert_eq!(
        maximum(Some(8_192))
            .merged(maximum(Some(4_096)))
            .training_max,
        Some(8_192)
    );
    assert_eq!(
        maximum(None).merged(maximum(Some(4_096))).training_max,
        Some(4_096)
    );
    assert_eq!(
        maximum(Some(8_192)).merged(maximum(None)).training_max,
        Some(8_192)
    );
    assert_ne!(maximum(Some(1)), ModelLimits::UNKNOWN);
}

#[test]
fn merging_keeps_the_best_of_each_limit() {
    let configured = ModelLimits {
        output_cap: Some(Limit::new(4_096, LimitSource::Configured)),
        ..ModelLimits::with_window(32_768, LimitSource::Configured)
    };
    let engine = ModelLimits {
        input: Some(Limit::new(200_000, LimitSource::Engine)),
        ..ModelLimits::with_window(262_144, LimitSource::Engine)
    };
    let merged = engine.merged(configured);
    assert_eq!(
        merged.window,
        Some(Limit::new(32_768, LimitSource::Configured))
    );
    assert_eq!(merged.input, Some(Limit::new(200_000, LimitSource::Engine)));
    assert_eq!(
        merged.output_cap,
        Some(Limit::new(4_096, LimitSource::Configured))
    );
}

#[test]
fn every_source_has_a_name() {
    for source in LimitSource::ALL {
        assert!(!source.as_str().is_empty());
    }
}
