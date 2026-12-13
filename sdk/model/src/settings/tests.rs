//! Model settings: serializing, merging and round trips, and the watchdog's fields.

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

#[test]
fn empty_settings_serialize_to_empty_object() {
    // `skip_serializing_if` keeps unset keys out of the persisted config.
    let json = serde_json::to_value(ModelSettings::default()).unwrap();
    assert_eq!(json, serde_json::json!({}));
    assert!(ModelSettings::default().is_empty());
}

#[test]
fn round_trips_only_set_fields() {
    let s = ModelSettings {
        temperature: Some(0.2),
        max_tokens: Some(2048),
        ..ModelSettings::default()
    };
    let json = serde_json::to_value(&s).unwrap();
    assert_eq!(
        json,
        serde_json::json!({ "temperature": 0.2, "max_tokens": 2048 })
    );
    let back: ModelSettings = serde_json::from_value(json).unwrap();
    assert_eq!(back, s);
    assert!(!s.is_empty());
}

#[test]
fn merge_from_overlays_only_set_fields() {
    let mut base = ModelSettings {
        temperature: Some(0.5),
        max_tokens: Some(100),
        ..ModelSettings::default()
    };
    base.merge_from(ModelSettings {
        top_p: Some(0.9),
        max_tokens: Some(200),
        ..ModelSettings::default()
    });
    assert_eq!(base.temperature, Some(0.5), "untouched field kept");
    assert_eq!(base.max_tokens, Some(200), "overlay overrides set field");
    assert_eq!(base.top_p, Some(0.9), "overlay adds new field");
}

#[test]
fn watchdog_or_fills_unset_fields_only() {
    let model = StreamWatchdog {
        silence_secs: Some(0),
        hard_limit_secs: None,
    };
    let provider = StreamWatchdog {
        silence_secs: Some(90),
        hard_limit_secs: Some(300),
    };
    assert_eq!(
        model.or(provider),
        StreamWatchdog {
            silence_secs: Some(0),
            hard_limit_secs: Some(300),
        },
        "an explicit 0 is a set value and wins"
    );
    assert_eq!(
        StreamWatchdog::default().or(StreamWatchdog::default()),
        StreamWatchdog::default()
    );
}

#[test]
fn merge_from_overlays_the_watchdog_field_wise() {
    let mut base = ModelSettings {
        stream_watchdog: Some(StreamWatchdog {
            silence_secs: Some(60),
            hard_limit_secs: Some(400),
        }),
        ..ModelSettings::default()
    };
    base.merge_from(ModelSettings {
        stream_watchdog: Some(StreamWatchdog {
            silence_secs: Some(0),
            hard_limit_secs: None,
        }),
        ..ModelSettings::default()
    });
    assert_eq!(
        base.stream_watchdog,
        Some(StreamWatchdog {
            silence_secs: Some(0),
            hard_limit_secs: Some(400),
        })
    );
    base.merge_from(ModelSettings::default());
    assert!(base.stream_watchdog.is_some(), "unset overlay keeps it");
}

#[test]
fn watchdog_round_trips_and_is_skipped_when_unset() {
    assert_eq!(
        serde_json::to_value(ModelSettings::default()).unwrap(),
        serde_json::json!({})
    );
    let s: ModelSettings =
        serde_json::from_value(serde_json::json!({ "stream_watchdog": { "silence_secs": 0 } }))
            .unwrap();
    assert_eq!(
        s.stream_watchdog,
        Some(StreamWatchdog {
            silence_secs: Some(0),
            hard_limit_secs: None
        })
    );
    assert!(!s.is_empty());
    assert_eq!(
        serde_json::to_value(&s).unwrap(),
        serde_json::json!({ "stream_watchdog": { "silence_secs": 0 } })
    );
}

#[test]
fn watchdog_defaults_are_the_documented_ones() {
    assert_eq!(DEFAULT_SILENCE_SECS, 180);
    assert_eq!(DEFAULT_HARD_LIMIT_SECS, 600);
    assert_eq!(FIRST_OUTPUT_SECS_PER_1K_TOKENS, 15);
}
