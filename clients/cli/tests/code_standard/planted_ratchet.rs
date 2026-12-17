//! The ratchet's own planted cases: what grew and what shrank, a limit, and a held place.

use std::collections::BTreeMap;

use super::ratchet::{self, Files, Rows, BLESS};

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
    let clean: Rows = BTreeMap::from([row("long-file", "a.rs", 1)]);
    assert!(ratchet::over_limits(&clean).is_none());
    let over: Rows = BTreeMap::from([
        row("long-file", "a.rs", 1),
        row("string-error", "p/src/a.rs", 2),
    ]);
    let message = ratchet::over_limits(&over).expect("a row of a limit");
    assert!(message.contains("This rule has no rows: fix the code."));
    assert!(message.contains("string-error:\n    p/src/a.rs\t2"));
    assert!(!message.contains("a.rs\t1"));
}

#[test]
fn a_place_that_emptied_a_rule_takes_no_row_of_it() {
    let row = |rule: &str, key: &str, count: usize| ((rule.to_string(), key.to_string()), count);
    let (held, rules) = ratchet::HELD.first().expect("a held place");
    let rule = rules.first().expect("a held rule");
    let file = format!("{held}/src/a.rs");
    let part = format!("{held}::Shell");
    let beside = format!("{held}-other/src/a.rs");
    let fine: Rows = BTreeMap::from([row(rule, &beside, 1), row("bool-literals", &file, 2)]);
    assert!(ratchet::over_held(&fine).is_none());
    assert!(!ratchet::is_under(&beside, held));
    let over: Rows = BTreeMap::from([row(rule, &file, 1), row(rule, &part, 3)]);
    let message = ratchet::over_held(&over).expect("a held row");
    assert!(message.contains("This place has emptied this rule: fix the code."));
    assert!(message.contains(&format!("{file}\t1")) && message.contains(&format!("{part}\t3")));
    assert!(ratchet::is_under("clients/acp", "clients/acp"));
    assert!(ratchet::is_under("clients/acp/src/turn.rs", "clients/acp"));
    assert!(ratchet::is_under("clients/acp::AcpState", "clients/acp"));
    assert!(!ratchet::is_under(
        "clients/acp-other/src/a.rs",
        "clients/acp"
    ));
}
