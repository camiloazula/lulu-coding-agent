use std::path::Path;

use super::{
    above, ago, home, is_label, label, models, more, path, since, whole_seconds, Unset, SECRET_MASK,
};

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

/// A scrolled list's cues (§9.12) and the queue's overflow row (§7) take
/// the one `… N more` shape.
#[test]
fn hidden_rows_read_as_more_or_above() {
    assert_eq!(more(1), "… 1 more");
    assert_eq!(more(42), "… 42 more");
    assert_eq!(above(15), "… 15 above");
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
    assert_eq!(Unset::NoKeyNeeded.render(), "no key needed");
    assert_eq!(Unset::KeyringUnavailable.render(), "keyring unavailable");
    assert_eq!(Unset::Saving.render(), "saving…");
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

#[test]
fn a_folder_under_home_starts_with_a_tilde() {
    let home_dir = Path::new("/Users/me");
    assert_eq!(
        home(Path::new("/Users/me/Development/lulu"), Some(home_dir)),
        "~/Development/lulu"
    );
    assert_eq!(home(home_dir, Some(home_dir)), "~");
    assert_eq!(home(Path::new("/srv/work"), Some(home_dir)), "/srv/work");
    assert_eq!(home(Path::new("/srv/work"), None), "/srv/work");
}

/// The Lulu home is named like any folder: `~/.lulu` by default, `~/...` for
/// a sandbox under the home, its whole path elsewhere.
#[test]
fn the_lulu_home_is_named_with_a_tilde_under_the_real_home() {
    let real = Path::new("/Users/me");
    assert_eq!(home(Path::new("/Users/me/.lulu"), Some(real)), "~/.lulu");
    assert_eq!(
        home(Path::new("/Users/me/agents/one"), Some(real)),
        "~/agents/one"
    );
    assert_eq!(home(Path::new("/tmp/agent-1"), Some(real)), "/tmp/agent-1");
    // Without a home directory the default is relative, as the SDK has it.
    assert_eq!(home(Path::new("./.lulu"), None), "./.lulu");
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

/// The connection test counts a server's models in the singular too.
#[test]
fn models_are_counted_in_the_singular_and_the_plural() {
    assert_eq!(models(0), "0 models");
    assert_eq!(models(1), "1 model");
    assert_eq!(models(12), "12 models");
}
