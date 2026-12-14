//! Coercion against a slimmed schema: an optional field's none, text and defaults.

use super::{coerce_loose_args, slim_schema, with_object_properties};
use serde_json::json;

#[test]
fn a_no_argument_object_schema_gains_an_empty_properties_map() {
    assert_eq!(
        with_object_properties(json!({ "type": "object" })),
        json!({ "type": "object", "properties": {} })
    );
    let kept = json!({ "type": "object", "properties": { "a": { "type": "string" } } });
    assert_eq!(with_object_properties(kept.clone()), kept);
    assert_eq!(
        with_object_properties(json!({ "type": "string" })),
        json!({ "type": "string" })
    );
}

/// The schema of `struct { path: String, limit: Option<i64>, prompt:
/// #[serde(default)] Option<String>, tags: #[serde(default)] Vec<String> }`
/// after slimming.
fn slimmed() -> serde_json::Value {
    slim_schema(json!({
        "$schema": "https://json-schema.org/draft/2020-12/schema",
        "title": "Args",
        "type": "object",
        "properties": {
            "path": { "type": "string" },
            "limit": { "type": ["integer", "null"], "format": "int64" },
            "prompt": { "type": ["string", "null"], "default": null },
            "tags": { "type": "array", "items": { "type": "string" }, "default": [] }
        },
        "required": ["path"]
    }))
}

/// The repair a weak model needs: it writes the word for "nothing" where an
/// optional argument goes. It must still work on the slimmed schema, where an
/// `Option` no longer says `null` in its type.
#[test]
fn a_string_none_for_an_optional_field_still_becomes_null() {
    let args = coerce_loose_args(
        json!({ "path": "a", "limit": "None", "prompt": "null" }),
        &slimmed(),
    );
    assert_eq!(args["limit"], json!(null));
    assert_eq!(args["prompt"], json!(null));
    assert_eq!(args["path"], "a");
}

/// A required field never takes the word, and a field with a concrete
/// default has its stray `null` dropped so the default applies.
#[test]
fn a_required_field_and_a_concrete_default_are_not_nullable() {
    let args = coerce_loose_args(json!({ "path": "None", "tags": null }), &slimmed());
    assert_eq!(args["path"], "None");
    assert!(args.get("tags").is_none(), "{args}");
}

/// An explicit null for an `Option` stays a null (or is dropped, which
/// decodes the same); a number written as text is still a number.
#[test]
fn an_optional_number_written_as_text_is_still_a_number() {
    let args = coerce_loose_args(json!({ "path": "a", "limit": "30" }), &slimmed());
    assert_eq!(args["limit"], 30);
}
