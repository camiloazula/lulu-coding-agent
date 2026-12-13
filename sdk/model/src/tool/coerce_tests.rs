//! Loose arguments coerced to their schema: booleans, nulls, numbers and arrays.

use super::coerce_loose_args;
use serde_json::json;

fn schema() -> serde_json::Value {
    // Mirrors what schemars emits for `Option<bool>` / `Option<Vec<_>>` /
    // `Option<usize>` plus a required string.
    json!({
        "type": "object",
        "properties": {
            "pattern": { "type": "string" },
            "regex": { "type": ["boolean", "null"] },
            "languages": { "type": ["array", "null"], "items": { "type": "string" } },
            "limit": { "type": ["integer", "null"] },
            "score": { "type": ["number", "null"] },
            // Non-nullable Vec with #[serde(default)] — mirrors repo_map's
            // `languages: Vec<String>` (the field that broke in practice),
            // which schemars gives a concrete `default`.
            "tags": { "type": "array", "items": { "type": "string" }, "default": [] },
        },
        "required": ["pattern"],
    })
}

#[test]
fn coerces_string_false_to_bool() {
    let out = coerce_loose_args(json!({ "pattern": "x", "regex": "False" }), &schema());
    assert_eq!(out["regex"], json!(false));
}

#[test]
fn coerces_string_none_to_null_for_array_and_int() {
    let out = coerce_loose_args(
        json!({ "pattern": "x", "languages": "None", "limit": "none" }),
        &schema(),
    );
    assert_eq!(out["languages"], json!(null));
    assert_eq!(out["limit"], json!(null));
}

#[test]
fn coerces_numeric_string_to_integer() {
    let out = coerce_loose_args(json!({ "pattern": "x", "limit": "25" }), &schema());
    assert_eq!(out["limit"], json!(25));
}

#[test]
fn coerces_decimal_string_to_number() {
    // A weak model sends "0.5" for a `number` field; the i64 parse fails, so
    // the f64 fallback applies.
    let out = coerce_loose_args(json!({ "pattern": "x", "score": "0.5" }), &schema());
    assert_eq!(out["score"], json!(0.5));
}

#[test]
fn integer_field_rejects_decimal_string() {
    // "0.5" is not an integer; an `integer`-only field must NOT silently
    // floor it — it stays a string so the strict decode surfaces the real
    // mismatch rather than us fabricating a value.
    let out = coerce_loose_args(json!({ "pattern": "x", "limit": "0.5" }), &schema());
    assert_eq!(out["limit"], json!("0.5"));
}

#[test]
fn drops_null_for_non_nullable_field_so_default_applies() {
    // A weak model pads an optional Vec arg with explicit null (the repo_map
    // `languages: null` failure). Its type doesn't allow null, so the key is
    // dropped — the field's #[serde(default)] then yields the empty default.
    let out = coerce_loose_args(json!({ "pattern": "x", "tags": null }), &schema());
    assert!(
        out.as_object().unwrap().get("tags").is_none(),
        "null for a non-nullable field must be dropped so serde default applies"
    );
    // The required string field's value is untouched.
    assert_eq!(out["pattern"], json!("x"));
}

#[test]
fn keeps_null_for_nullable_field() {
    // `languages` is ["array","null"] (an Option) — null is valid and must
    // survive so it decodes to None.
    let out = coerce_loose_args(json!({ "pattern": "x", "languages": null }), &schema());
    assert_eq!(out["languages"], json!(null));
}

#[test]
fn never_coerces_a_string_typed_field() {
    // The crucial safety property: a legitimate text argument whose VALUE
    // happens to be "None"/"false" must pass through untouched, because the
    // field's schema type is `string`.
    let out = coerce_loose_args(json!({ "pattern": "None", "regex": "false" }), &schema());
    assert_eq!(out["pattern"], json!("None"));
    assert_eq!(out["regex"], json!(false));
}

#[test]
fn well_formed_args_are_unchanged() {
    let input = json!({ "pattern": "x", "regex": true, "languages": ["rust"], "limit": 10 });
    assert_eq!(coerce_loose_args(input.clone(), &schema()), input);
}

#[test]
fn coerces_stringified_array_to_array() {
    // A weak model stringifies a nested array (`"[...]"`); coerce it to a real
    // array for the declared array field.
    let out = coerce_loose_args(
        json!({ "pattern": "x", "languages": "[\"rust\", \"go\"]" }),
        &schema(),
    );
    assert_eq!(out["languages"], json!(["rust", "go"]));
}

#[test]
fn leaves_non_json_string_for_array_field_alone() {
    // A string that doesn't parse as a JSON array is left as-is, so a strict
    // decode still surfaces the real mismatch rather than us guessing.
    let out = coerce_loose_args(
        json!({ "pattern": "x", "languages": "rust, go" }),
        &schema(),
    );
    assert_eq!(out["languages"], json!("rust, go"));
}
