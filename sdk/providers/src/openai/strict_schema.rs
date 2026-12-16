//! `OpenAI` strict-mode JSON-Schema rewriting, extracted from `openai.rs`.
//! `build_tools` calls [`strictify_schema`]; the rest is private to this module.

use serde_json::{json, Value};

/// `format` values `OpenAI` strict mode accepts (all string-oriented). schemars
/// also emits integer formats (`int64`, `uint32`, …) that strict rejects and
/// that constrain nothing in strict mode anyway, so [`strictify_schema`] drops
/// any `format` not in this set.
const STRICT_SUPPORTED_FORMATS: &[&str] = &[
    "date-time",
    "date",
    "time",
    "duration",
    "email",
    "hostname",
    "ipv4",
    "ipv6",
    "uuid",
];

/// Rewrite a JSON-Schema in place to satisfy `OpenAI`'s `strict` function mode:
/// every object gets `additionalProperties: false` and lists ALL its
/// properties in `required`. Previously-optional fields (absent from the
/// original `required`) are made nullable via [`make_nullable`] so "may be
/// omitted" is preserved as "may be null". Keywords strict forbids that schemars
/// emits (`default`, integer `format`s) are stripped on every node. Recurses
/// through nested objects, array items, combinators (`anyOf`/`oneOf`/`allOf`),
/// and `$defs`/`definitions` so referenced subschemas conform too.
pub(crate) fn strictify_schema(schema: &mut Value) {
    let Some(map) = schema.as_object_mut() else {
        return;
    };

    // Strip keywords strict rejects, on every visited node. `default` is a hard
    // 400 (schemars emits it for every `#[serde(default)]` field); an integer
    // `format` (`int64`/`uint32`/…) isn't in strict's format allowlist and
    // constrains nothing in strict mode. `minimum`/`maximum` ARE supported and
    // carry real bounds, so they are deliberately kept.
    map.remove("default");
    let drop_format = map
        .get("format")
        .and_then(Value::as_str)
        .is_some_and(|format| !STRICT_SUPPORTED_FORMATS.contains(&format));
    if drop_format {
        map.remove("format");
    }

    // Recurse into single-subschema holders.
    for key in ["items", "additionalItems", "contains"] {
        if let Some(subschema) = map.get_mut(key) {
            strictify_schema(subschema);
        }
    }
    // Recurse into subschema arrays.
    for key in ["anyOf", "oneOf", "allOf", "prefixItems"] {
        if let Some(arr) = map.get_mut(key).and_then(Value::as_array_mut) {
            for subschema in arr.iter_mut() {
                strictify_schema(subschema);
            }
        }
    }
    // Recurse into named definitions.
    for key in ["$defs", "definitions"] {
        if let Some(defs) = map.get_mut(key).and_then(Value::as_object_mut) {
            for subschema in defs.values_mut() {
                strictify_schema(subschema);
            }
        }
    }

    // Object schemas: require every property and forbid extras.
    let Some(props) = map.get("properties").and_then(Value::as_object) else {
        return;
    };
    let all_keys: Vec<String> = props.keys().cloned().collect();
    let originally_required: std::collections::HashSet<String> = map
        .get("required")
        .and_then(Value::as_array)
        .map(|required| {
            required
                .iter()
                .filter_map(|name| name.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();

    if let Some(props_mut) = map.get_mut("properties").and_then(Value::as_object_mut) {
        for (key, property) in props_mut.iter_mut() {
            // Capture before strictify_schema strips `default`. A field with a
            // concrete serde default has a concrete (non-null) Rust type (e.g. a
            // `Vec<String>`), so advertising `null` would make the model send
            // null and fail decode. It still becomes `required` below; strict
            // then forces the model to send a concrete value. A `default` of
            // `null` is an `Option<T>` with `#[serde(default)]`: it stays nullable.
            let serde_defaulted = property
                .get("default")
                .is_some_and(|declared| !declared.is_null());
            strictify_schema(property);
            if !originally_required.contains(key) && !serde_defaulted {
                make_nullable(property);
            }
        }
    }

    map.insert("additionalProperties".into(), Value::Bool(false));
    map.insert(
        "required".into(),
        Value::Array(all_keys.into_iter().map(Value::String).collect()),
    );
}

/// Widen a property schema so it also accepts `null` — letting an optional
/// field be listed in `required` (as strict mode demands) while still modelling
/// "absent". Adds `"null"` to a `type`, or wraps a ref/combinator schema in an
/// `anyOf` with a null branch.
fn make_nullable(schema: &mut Value) {
    let Some(map) = schema.as_object_mut() else {
        return;
    };
    // A sibling `enum` is an independent constraint: widening `type` to allow
    // null isn't enough — `null` must also be a permitted enum member, or strict
    // rejects the schema.
    if let Some(Value::Array(en)) = map.get_mut("enum") {
        if !en.iter().any(Value::is_null) {
            en.push(Value::Null);
        }
    }
    match map.get_mut("type") {
        Some(Value::String(kind)) => {
            if kind != "null" {
                let widened = vec![Value::String(kind.clone()), Value::String("null".into())];
                map.insert("type".into(), Value::Array(widened));
            }
        }
        Some(Value::Array(types)) => {
            if !types.iter().any(|kind| kind.as_str() == Some("null")) {
                types.push(Value::String("null".into()));
            }
        }
        _ => {
            // No plain `type`. schemars renders `Option<Enum>` / `Option<Struct>`
            // as `anyOf: [{$ref}, {type:null}]`; add the null branch to that
            // existing combinator rather than nesting a second `anyOf` (which
            // strict may reject and which duplicates the null branch).
            if let Some(Value::Array(branches)) = map.get_mut("anyOf") {
                if !branches.iter().any(branch_is_null) {
                    branches.push(json!({ "type": "null" }));
                }
            } else {
                // Bare `$ref` (or other typeless, non-`anyOf` schema): wrap it.
                let original = Value::Object(std::mem::take(map));
                map.insert(
                    "anyOf".into(),
                    Value::Array(vec![original, json!({ "type": "null" })]),
                );
            }
        }
    }
}

/// Whether a subschema is the `{"type": "null"}` branch — used to avoid adding a
/// duplicate null option to an `anyOf`.
fn branch_is_null(branch: &Value) -> bool {
    branch.get("type").and_then(Value::as_str) == Some("null")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn make_nullable_merges_into_existing_anyof() {
        // schemars renders Option<Enum>/Option<Struct> as anyOf:[{$ref},{null}];
        // make_nullable must not nest a second anyOf or add a duplicate null.
        let mut schema = serde_json::json!({
            "anyOf": [ { "$ref": "#/$defs/Kind" }, { "type": "null" } ]
        });
        make_nullable(&mut schema);
        let branches = schema["anyOf"].as_array().unwrap();
        assert_eq!(branches.len(), 2, "no duplicate null branch");
        assert!(
            branches.iter().all(|branch| branch.get("anyOf").is_none()),
            "must not nest a second anyOf"
        );
    }

    /// Tool schemas are slimmed where they are written, so an optional field is
    /// a bare `integer`; strict mode must still list it as required and let it
    /// be null.
    #[test]
    fn a_slimmed_optional_field_becomes_required_and_nullable() {
        let mut schema = serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string" },
                "start_line": { "type": "integer" }
            },
            "required": ["path"]
        });
        strictify_schema(&mut schema);
        assert_eq!(
            schema["required"],
            serde_json::json!(["path", "start_line"])
        );
        assert_eq!(schema["additionalProperties"], false);
        assert_eq!(schema["properties"]["path"]["type"], "string");
        assert_eq!(
            schema["properties"]["start_line"]["type"],
            serde_json::json!(["integer", "null"])
        );
    }

    /// `#[serde(default)] Option<String>` has `default: null`; once its schema is
    /// slimmed it is a bare `string`, and strict mode must still let it be null.
    #[test]
    fn an_optional_field_with_a_null_default_stays_nullable() {
        let mut schema = serde_json::json!({
            "type": "object",
            "properties": {
                "prompt": { "type": "string", "default": null },
                "tags": { "type": "array", "items": { "type": "string" }, "default": [] }
            }
        });
        strictify_schema(&mut schema);
        assert_eq!(
            schema["properties"]["prompt"]["type"],
            serde_json::json!(["string", "null"])
        );
        assert_eq!(
            schema["properties"]["tags"]["type"], "array",
            "a concrete default is not nullable"
        );
    }

    #[test]
    fn make_nullable_adds_null_to_sibling_enum() {
        let mut schema = serde_json::json!({ "type": "string", "enum": ["a", "b"] });
        make_nullable(&mut schema);
        assert_eq!(schema["type"], serde_json::json!(["string", "null"]));
        assert_eq!(schema["enum"], serde_json::json!(["a", "b", null]));
    }
}
