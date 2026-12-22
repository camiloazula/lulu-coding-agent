use std::path::{Path, PathBuf};

use super::{above, home, is_label, label, more, path, whole_seconds, Unset};
use agent::present::SECRET_MASK;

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

/// A scrolled list's cues and the queue's overflow row take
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

/// `path`, written from the root, as an absolute path of this platform.
fn at(path: &str) -> PathBuf {
    PathBuf::from(if cfg!(windows) { "C:" } else { "" }.to_string() + path)
}

/// `words` with the separator this platform names a folder with.
fn shown(words: &str) -> String {
    if cfg!(windows) {
        words.replace('/', "\\")
    } else {
        words.to_string()
    }
}

/// A folder outside the home as it is named: whole.
fn whole(path: &str) -> String {
    shown(&at(path).to_string_lossy())
}

#[test]
fn a_folder_under_home_starts_with_a_tilde() {
    let home_dir = at("/Users/me");
    assert_eq!(
        home(&at("/Users/me/Development/lulu"), Some(&home_dir)),
        shown("~/Development/lulu")
    );
    assert_eq!(home(&home_dir, Some(&home_dir)), "~");
    assert_eq!(home(&at("/srv/work"), Some(&home_dir)), whole("/srv/work"));
    assert_eq!(home(&at("/srv/work"), None), whole("/srv/work"));
}

/// The Lulu home is named like any folder: `~/.lulu` by default, `~/...` for
/// a sandbox under the home, its whole path elsewhere.
#[test]
fn the_lulu_home_is_named_with_a_tilde_under_the_real_home() {
    let real = at("/Users/me");
    assert_eq!(home(&at("/Users/me/.lulu"), Some(&real)), shown("~/.lulu"));
    assert_eq!(
        home(&at("/Users/me/agents/one"), Some(&real)),
        shown("~/agents/one")
    );
    assert_eq!(
        home(&at("/tmp/agent-1"), Some(&real)),
        whole("/tmp/agent-1")
    );
    // Without a home directory the default is relative, as the SDK has it.
    assert_eq!(home(Path::new("./.lulu"), None), shown("./.lulu"));
}
