//! The ratchet's own planted cases: what grew and what shrank, a limit and a kept row.

use std::collections::BTreeMap;

use super::ratchet::{self, Files, Rows, BLESS};
use super::tokens::STANDARD_LINTS;

#[test]
fn the_ratchet_names_what_grew_with_its_files_and_what_shrank() {
    let row = |rule: &str, key: &str, count: usize| ((rule.to_string(), key.to_string()), count);
    let baseline: Rows = BTreeMap::from([
        row("long-file", "a.rs", 1),
        row("long-file", "b.rs", 1),
        row("foreign-impl", "p::Shell", 1),
    ]);
    let files = Files::from([(
        ("foreign-impl".to_string(), "p::Shell".to_string()),
        vec!["p/src/keys.rs".to_string(), "p/src/draw.rs".to_string()],
    )]);
    assert!(ratchet::mismatch(&baseline, &baseline, &files).is_none());
    let observed: Rows = BTreeMap::from([
        row("long-file", "a.rs", 1),
        row("foreign-impl", "p::Shell", 2),
        row("audit-tag", "c.rs", 1),
    ]);
    let message = ratchet::mismatch(&baseline, &observed, &files).expect("a mismatch");
    let (grew, shrank) = message.split_once("Shrunk").expect("both sections");
    assert!(grew.contains("p::Shell\t2\t(baseline 1)\n      p/src/keys.rs\n      p/src/draw.rs"));
    assert!(grew.contains("c.rs\t1\t(new)") && !grew.contains(BLESS));
    assert!(shrank.contains("b.rs\t0\t(baseline 1: remove the row)") && shrank.contains(BLESS));
    assert_eq!(ratchet::parse(&ratchet::render(&observed)), Ok(observed));
    assert!(ratchet::parse("long-file\ta.rs\n").is_err());
}

#[test]
fn a_rule_held_at_zero_takes_no_row() {
    let row = |rule: &str, key: &str, count: usize| ((rule.to_string(), key.to_string()), count);
    // `word-collision` is the one ratchet: a row of it is no limit's.
    let clean: Rows = BTreeMap::from([row("word-collision", "agent", 3)]);
    assert!(ratchet::over_limits(&clean).is_none());
    let over: Rows = BTreeMap::from([
        row("word-collision", "agent", 3),
        row("string-error", "p/src/a.rs", 2),
        row("long-file", "q/src/b.rs", 1),
    ]);
    let message = ratchet::over_limits(&over).expect("a row of a limit");
    assert!(message.contains("This rule is a limit: fix the code."));
    assert!(message.contains("string-error:\n    p/src/a.rs\t2"));
    // A rule of shape is a limit anywhere, in every package.
    assert!(message.contains("long-file:\n    q/src/b.rs\t1"));
    assert!(!message.contains("agent\t3"));
    // Every rule but the glossary's is a limit, each exception of a lint too.
    assert!(!ratchet::LIMITS.contains(&ratchet::RATCHET));
    for lint in STANDARD_LINTS {
        let rule = format!("expect-{lint}");
        assert!(ratchet::LIMITS.contains(&rule.as_str()), "{rule}");
    }
}

#[test]
fn a_kept_row_passes_and_a_second_in_its_file_fails() {
    let row = |rule: &str, key: &str, count: usize| ((rule.to_string(), key.to_string()), count);
    let (rule, key, ceiling) = *ratchet::KEPT.first().expect("a kept row");
    let kept: Rows = BTreeMap::from([row(rule, key, ceiling)]);
    assert!(ratchet::over_limits(&kept).is_none(), "kept at its count");
    let under: Rows = BTreeMap::from([row(rule, key, ceiling - 1)]);
    assert!(
        ratchet::over_limits(&under).is_none(),
        "kept under its count"
    );
    let (file, _) = key.split_once(':').expect("a type's key");
    let second = format!("{file}:Other");
    let over: Rows = BTreeMap::from([row(rule, key, 29), row(rule, &second, 21)]);
    let message = ratchet::over_limits(&over).expect("a second wide struct");
    assert!(message.contains(&format!("{second}\t21")), "{message}");
    assert!(!message.contains(&format!("{key}\t")), "{message}");
}

#[test]
fn a_kept_row_past_its_count_or_under_another_rule_fails() {
    let row = |rule: &str, key: &str, count: usize| ((rule.to_string(), key.to_string()), count);
    let (rule, key, ceiling) = *ratchet::KEPT.first().expect("a kept row");
    assert_eq!(ceiling, 29, "`Tokens` is kept at its 29 fields");
    let grown: Rows = BTreeMap::from([row(rule, key, ceiling + 1)]);
    let message = ratchet::over_limits(&grown).expect("a kept row past its count");
    assert!(message.contains(&format!("{key}\t30")), "{message}");
    // The key is kept for its rule alone: under another limit it is held.
    let other = "expect-too_many_lines";
    assert_ne!(other, rule);
    assert!(ratchet::LIMITS.contains(&other));
    let beside: Rows = BTreeMap::from([row(rule, key, ceiling), row(other, key, 1)]);
    let message = ratchet::over_limits(&beside).expect("the key under another rule");
    assert!(
        message.contains(&format!("{other}:\n    {key}\t1")),
        "{message}"
    );
    assert!(!message.contains(&format!("{key}\t{ceiling}")), "{message}");
}

#[test]
fn a_rule_neither_a_limit_nor_the_ratchet_fails() {
    let row = |rule: &str, key: &str, count: usize| ((rule.to_string(), key.to_string()), count);
    let named: Rows = BTreeMap::from([
        row(ratchet::RATCHET, "agent", 3),
        row("long-file", "q/src/b.rs", 1),
    ]);
    assert!(ratchet::unnamed_rules(&named).is_none());
    let misspelt: Rows = BTreeMap::from([
        row(ratchet::RATCHET, "agent", 3),
        row("long-files", "q/src/b.rs", 1),
    ]);
    let message = ratchet::unnamed_rules(&misspelt).expect("a rule no list names");
    assert!(
        message.contains("long-files:\n    q/src/b.rs\t1"),
        "{message}"
    );
    assert!(!message.contains("agent\t3"), "{message}");
}
