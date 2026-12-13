//! A history lookup: its kinds, its query, its cap and its spellings.

use super::*;

#[test]
fn a_lookup_past_its_item_limit_says_it_is_capped() {
    // Nine matches, eight listed: the lookup is capped. Eight matches exactly
    // list them all and are not capped: nothing was left out.
    let matching = |n: u32| {
        let mut event = HistoryEvent::new("s1", "r1", n, HistoryKind::UserRequest);
        event.summary = Some(format!("needle {n}"));
        event
    };
    let nine: Vec<HistoryEvent> = (1..=9).map(matching).collect();
    let needle = LookupQuery::Search("needle".into());
    let capped = lookup_result(&nine, &needle);
    assert!(capped.capped);
    assert_eq!(capped.text.lines().count(), 8, "{}", capped.text);
    assert_eq!(lookup(&nine, needle.clone()), capped.text);

    let eight: Vec<HistoryEvent> = (1..=8).map(matching).collect();
    let whole = lookup_result(&eight, &needle);
    assert!(!whole.capped);
    assert_eq!(whole.text.lines().count(), 8, "{}", whole.text);
}

fn bash_event(n: u32, command: &str, exit: i32) -> HistoryEvent {
    tool_event_from_result(
        "s1",
        "r1",
        n,
        "bash",
        &serde_json::json!({ "command": command }),
        &format!(r#"{{"data":{{"command":"{command}","exit_code":{exit}}}}}"#),
    )
}

#[test]
fn each_kind_of_lookup_answers_from_the_journal() {
    let events = vec![
        bash_event(1, "cargo test", 0),
        bash_event(2, "cargo check", 101),
        tool_event_from_result(
            "s1",
            "r1",
            3,
            "read",
            &serde_json::json!({"path":"src/lib.rs"}),
            r#"{"summary":"FILE src/lib.rs","data":{"path":"src/lib.rs"}}"#,
        ),
        bash_event(4, "cargo build", 0),
    ];
    let text = |query: LookupQuery| lookup(&events, query);
    // The newest of each: `cargo check` failed, `cargo build` passed.
    assert!(text(LookupQuery::LastFailedCommand).contains("cargo check"));
    assert!(text(LookupQuery::LastSuccessfulTest).contains("cargo build"));
    assert!(text(LookupQuery::File("src/lib.rs".into())).starts_with("read src/lib.rs"));
    // `search` reads the whole recorded event, in any case.
    assert!(text(LookupQuery::Search("CARGO TEST".into())).contains("cargo test"));
    assert_eq!(
        text(LookupQuery::Search("nothing like it".into())),
        "No matching history events recorded."
    );
    assert_eq!(
        lookup(&[], LookupQuery::LastFailedCommand),
        "No failed command recorded."
    );
    assert_eq!(
        lookup(&[], LookupQuery::LastSuccessfulTest),
        "No successful command recorded."
    );
}

#[test]
fn a_query_is_a_kind_and_a_value_and_only_file_and_search_need_one() {
    let query = |kind, value| LookupQuery::new(kind, value);
    assert_eq!(
        query(LookupKind::File, Some("  src/a.rs ")),
        Ok(LookupQuery::File("src/a.rs".into())),
        "the value is trimmed"
    );
    assert_eq!(
        query(LookupKind::Search, Some("boom")),
        Ok(LookupQuery::Search("boom".into()))
    );
    for kind in [LookupKind::File, LookupKind::Search] {
        assert_eq!(query(kind, None), Err(MissingValue(kind)));
        assert_eq!(query(kind, Some("  ")), Err(MissingValue(kind)), "empty");
        assert!(kind.takes_value());
    }
    // A value given to a kind that takes none is ignored.
    for (kind, expected) in [
        (
            LookupKind::LastFailedCommand,
            LookupQuery::LastFailedCommand,
        ),
        (
            LookupKind::LastSuccessfulTest,
            LookupQuery::LastSuccessfulTest,
        ),
    ] {
        assert_eq!(query(kind, Some("ignored")), Ok(expected.clone()));
        assert_eq!(expected.value(), None);
        assert!(!kind.takes_value());
    }
    assert_eq!(LookupQuery::File("a".into()).value(), Some("a"));
    assert_eq!(LookupQuery::Search("a".into()).kind(), LookupKind::Search);
}

/// A kind is read in any case, and `last_passed_command` is read as
/// `last_successful_test`; the schema still lists the four names only.
#[test]
fn a_kind_is_read_in_any_case_and_an_old_name_is_accepted() {
    let read = |text: &str| serde_json::from_value::<LookupKind>(serde_json::json!(text));
    assert_eq!(read("Search").unwrap(), LookupKind::Search);
    assert_eq!(read("FILE").unwrap(), LookupKind::File);
    assert_eq!(
        read(" Last_Failed_Command ").unwrap(),
        LookupKind::LastFailedCommand
    );
    assert_eq!(
        read("last_passed_command").unwrap(),
        LookupKind::LastSuccessfulTest
    );
    assert_eq!(LookupKind::parse("nonsense"), None);
    let schema = serde_json::to_value(schemars::schema_for!(LookupKind)).unwrap();
    assert!(
        !schema.to_string().contains("last_passed_command"),
        "{schema}"
    );
}

/// The kinds are one enum: the name a model sends, the name the echoed result
/// carries and the schema's `enum` are its serde names, which `as_str` spells.
#[test]
fn the_kinds_spell_the_same_in_serde_and_in_as_str() {
    for kind in LookupKind::ALL {
        assert_eq!(serde_json::to_value(kind).unwrap(), kind.as_str());
        assert_eq!(
            serde_json::from_value::<LookupKind>(serde_json::json!(kind.as_str())).unwrap(),
            kind
        );
    }
    // A kind this reader does not know is refused with the four names.
    let error = serde_json::from_value::<LookupKind>(serde_json::json!("query"))
        .unwrap_err()
        .to_string();
    for kind in LookupKind::ALL {
        assert!(error.contains(kind.as_str()), "{error}");
    }
    let schema = serde_json::to_value(schemars::schema_for!(LookupKind)).unwrap();
    assert_eq!(
        schema["enum"],
        serde_json::json!(LookupKind::ALL.map(LookupKind::as_str)),
        "{schema}"
    );
}
