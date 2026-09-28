use std::path::Path;

use super::{
    duration, is_label, label, path, tokens, whole_seconds, Unset, FACT_SEPARATOR, SECRET_MASK,
};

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

/// A once-a-second counter stays in seconds from its first tick.
#[test]
fn whole_seconds_start_at_zero_seconds_never_milliseconds() {
    let cases = [
        (0, "0s"),
        (1, "1s"),
        (14, "14s"),
        (59, "59s"),
        (125, "2m 05s"),
    ];
    for (secs, shown) in cases {
        assert_eq!(whole_seconds(secs), shown, "{secs}s");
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

#[test]
fn a_footer_joins_its_facts_with_the_fact_separator() {
    let footer = [
        duration(5_400),
        format!("{} in", tokens(1_800)),
        format!("{} out", tokens(312)),
    ]
    .join(FACT_SEPARATOR);
    assert_eq!(footer, "5.4s · 1.8k in · 312 out");
}

#[test]
fn paths_are_relative_to_the_workspace_and_shortened_from_the_left() {
    let root = Path::new("/work/lulu");
    assert_eq!(
        path("/work/lulu/clients/cli/src/main.rs", Some(root), 80),
        "clients/cli/src/main.rs"
    );
    assert_eq!(path("./README.md", Some(root), 80), "README.md");
    assert_eq!(path("/etc/hosts", Some(root), 80), "/etc/hosts");
    assert_eq!(path("/work/lulu", Some(root), 80), "/work/lulu");
    assert_eq!(path("src/lib.rs", None, 80), "src/lib.rs");
    assert_eq!(
        path("clients/cli/src/slash/status.rs", Some(root), 20),
        "…/slash/status.rs"
    );
    let shortened = path("clients/cli/src/slash/status.rs", Some(root), 12);
    assert_eq!(shortened, "…/status.rs");
    assert_eq!(path("a/averyveryverylongname.rs", None, 10), "…ngname.rs");
    assert_eq!(path("a/b.rs", None, 6), "a/b.rs");
}

#[test]
fn an_empty_value_is_default_not_set_or_a_set_secret() {
    assert_eq!(Unset::Default(None).render(), "default");
    assert_eq!(
        Unset::Default(Some("60 seconds")).render(),
        "60 seconds  default"
    );
    assert_eq!(Unset::NotSet.render(), "not set");
    assert_eq!(Unset::Secret.render(), "••••••••  set");
    assert_eq!(SECRET_MASK.chars().count(), 8);
}

#[test]
fn labels_are_sentence_case_without_colons_or_snake_case() {
    assert_eq!(label("context_window"), "Context window");
    assert_eq!(label("Max results per search:"), "Max results per search");
    assert_eq!(label("top_p"), "Top p");
    assert_eq!(label("Experiment ID"), "Experiment ID");
    assert_eq!(label(""), "");
    for good in [
        "Context window",
        "Experiment ID",
        "Use DuckDuckGo",
        "Enabled",
    ] {
        assert!(is_label(good), "{good}");
    }
    for bad in [
        "context_window",
        "Endpoint:",
        "enabled",
        "Capture Payloads",
        "Two  spaces",
    ] {
        assert!(!is_label(bad), "{bad}");
    }
}
