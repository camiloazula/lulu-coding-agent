//! A schema slimmed for the model: what goes, what stays, unions and defaults.

use super::slim_schema;
use serde_json::json;

/// A schemars 1 schema for `struct ReadArgs { path: String, start_line:
/// Option<i64> }`, as printed on 2026-10-03.
fn read_args() -> serde_json::Value {
    json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "description": "Arguments for `read`.",
        "properties": {
            "path": { "description": "File path.", "type": "string" },
            "start_line": {
                "description": "First line.",
                "format": "int64",
                "type": ["integer", "null"]
            }
        },
        "required": ["path"],
        "title": "ReadArgs",
        "type": "object"
    })
}

#[test]
fn rust_metadata_goes_and_what_the_model_reads_stays() {
    assert_eq!(
        slim_schema(read_args()),
        json!({
            "properties": {
                "path": { "description": "File path.", "type": "string" },
                "start_line": { "description": "First line.", "type": "integer" }
            },
            "required": ["path"],
            "type": "object"
        })
    );
}

#[test]
fn a_property_named_title_is_kept_and_nested_definitions_are_slimmed() {
    let slim = slim_schema(json!({
        "title": "Args",
        "properties": {
            "title": { "type": "string", "title": "Title" },
            "limit": { "type": ["number", "null"], "format": "double" },
            "kind": { "$ref": "#/$defs/Kind" },
            "tags": { "type": "array", "items": { "type": "string", "title": "Tag" } }
        },
        "$defs": { "Kind": { "title": "Kind", "type": "string", "enum": ["a", "b"] } },
        "type": "object"
    }));
    assert!(slim["properties"].get("title").is_some(), "{slim}");
    assert!(slim["properties"]["title"].get("title").is_none(), "{slim}");
    assert_eq!(slim["properties"]["limit"], json!({ "type": "number" }));
    assert!(slim["properties"]["tags"]["items"].get("title").is_none());
    assert_eq!(
        slim["$defs"]["Kind"],
        json!({ "type": "string", "enum": ["a", "b"] })
    );
    assert_eq!(
        slim["properties"]["kind"],
        json!({ "$ref": "#/$defs/Kind" })
    );
}

#[test]
fn a_union_that_is_more_than_optional_is_left_alone() {
    let kept = json!({ "type": ["string", "integer", "null"] });
    assert_eq!(slim_schema(kept.clone()), kept);
    let branches = json!({ "anyOf": [ { "type": "string" }, { "type": "null" } ] });
    assert_eq!(slim_schema(branches.clone()), branches);
}

#[test]
fn defaults_survive_because_strict_mode_reads_them() {
    let slim = slim_schema(json!({
        "properties": {
            "prompt": { "type": ["string", "null"], "default": null },
            "regex": { "type": "boolean", "default": false }
        },
        "type": "object"
    }));
    assert_eq!(slim["properties"]["prompt"]["default"], json!(null));
    assert_eq!(slim["properties"]["regex"]["default"], json!(false));
}

#[test]
fn an_optional_enum_loses_its_null_member_with_its_null_type() {
    let slim = slim_schema(json!({
        "type": ["string", "null"],
        "enum": ["a", "b", null]
    }));
    assert_eq!(slim, json!({ "type": "string", "enum": ["a", "b"] }));
}
