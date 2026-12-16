//! The `history_lookup` tool: truncation, the echo, a missing value, and its schema.

use capabilities_core::history::{Lookup, LookupKind, LookupQuery, MissingValue};
use capabilities_core::{model_schema, ToolCode};
use serde_json::json;

use super::{lookup_envelope, missing_value, HistoryLookupArgs};

fn found(capped: bool) -> Lookup {
    Lookup {
        text: "search x".to_string(),
        capped,
    }
}

#[test]
fn a_lookup_that_lists_fewer_than_it_matched_is_truncated() {
    let query = LookupQuery::Search("x".into());
    let capped = lookup_envelope(&query, found(true));
    assert_eq!(capped.code, ToolCode::Truncated);
    let next = capped
        .next
        .clone()
        .expect("a capped lookup says what to do next");
    // The older matches cannot be paged, and the call to make names the
    // arguments of the tool as they are now.
    assert!(next.contains("cannot be paged"), "{next}");
    assert!(next.contains("`history_lookup`"), "{next}");
    assert!(next.contains(r#"`kind` "search""#), "{next}");
    assert!(next.contains("`value`"), "{next}");
    assert!(next.contains(r#"`kind` "file""#), "{next}");
    assert!(!next.contains("`query`"), "{next}");
    assert_eq!(capped.data.expect("data").result, "search x");
    let whole = lookup_envelope(&query, found(false));
    assert_eq!(whole.code, ToolCode::Ok);
}

/// The result says what was looked up, in the arguments' own words: the
/// kind, and the value when the kind took one.
#[test]
fn the_result_echoes_the_kind_and_the_value() {
    let file = lookup_envelope(&LookupQuery::File("src/a.rs".into()), found(false));
    let value = serde_json::to_value(&file).unwrap();
    assert_eq!(value["data"]["kind"], "file");
    assert_eq!(value["data"]["value"], "src/a.rs");
    assert!(value["data"].get("query").is_none(), "{value}");

    let failed = lookup_envelope(&LookupQuery::LastFailedCommand, found(false));
    let value = serde_json::to_value(&failed).unwrap();
    assert_eq!(value["data"]["kind"], "last_failed_command");
    assert!(value["data"].get("value").is_none(), "{value}");
}

#[test]
fn a_missing_value_names_the_argument_to_add_with_an_example() {
    for (kind, example) in [
        (
            LookupKind::File,
            r#"{"kind": "file", "value": "src/main.rs"}"#,
        ),
        (
            LookupKind::Search,
            r#"{"kind": "search", "value": "cargo test"}"#,
        ),
    ] {
        let response = missing_value(MissingValue(kind));
        assert_eq!(response.code, ToolCode::Error);
        assert!(response.data.is_none());
        let error = response.error.expect("an error");
        assert!(error.contains("`value`"), "{error}");
        assert!(error.contains(kind.as_str()), "{error}");
        assert!(error.contains(example), "{error}");
    }
}

#[test]
fn the_schema_carries_the_kinds_as_an_enum_and_the_value_as_optional() {
    let schema = model_schema::<HistoryLookupArgs>();
    assert_eq!(
        schema["properties"]["kind"]["enum"],
        json!([
            "last_failed_command",
            "last_successful_test",
            "file",
            "search"
        ]),
        "{schema}"
    );
    assert_eq!(schema["properties"]["kind"]["type"], "string", "{schema}");
    assert_eq!(schema["required"], json!(["kind"]), "{schema}");
    // `value` is plain text in the schema, not required. Its empty
    // default is what keeps argument coercion from reading "None" as
    // null (see the field).
    assert_eq!(
        schema["properties"]["value"],
        json!({
            "type": "string",
            "default": "",
            "description": "The file path for `file`, or the exact text for `search`. Leave it out for the other two."
        }),
        "{schema}"
    );
    assert!(
        schema["properties"].get("query").is_none(),
        "the old argument is gone: {schema}"
    );
    assert_eq!(
        schema["properties"]["kind"]["description"],
        "What to look up."
    );
    assert_eq!(
        schema["properties"]["value"]["description"],
        "The file path for `file`, or the exact text for `search`. Leave it out for the other two."
    );
}
