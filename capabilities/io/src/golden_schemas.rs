//! Golden snapshot of the model-facing schemas of this capability's migrated
//! tools: each tool's argument schema and its result schema, exactly as
//! `#[tool]` sends or describes them (`model::slim_schema`). The file
//! `tests/golden/io.json` is the snapshot, so a change to model-facing text
//! shows in the PR diff. Regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p capability-io golden_schemas` and review the diff.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use capabilities_core::ToolResponse;
use serde_json::{json, Value};

use crate::response::BashData;
use crate::BashArgs;

/// One tool's schema, as `#[tool]` builds it for the model.
fn slim<T: schemars::JsonSchema>() -> Value {
    model::slim_schema(serde_json::to_value(schemars::schema_for!(T)).expect("a schema serializes"))
}

/// `value` with every object's keys in sorted order. `serde_json` keeps the
/// insertion order only when a dependency turns on `preserve_order`, which a
/// workspace-wide build may do, so the snapshot sorts them itself.
fn sorted(value: Value) -> Value {
    match value {
        Value::Object(map) => {
            let sorted: BTreeMap<String, Value> = map
                .into_iter()
                .map(|(key, item)| (key, sorted(item)))
                .collect();
            sorted.into_iter().collect()
        }
        Value::Array(items) => items.into_iter().map(sorted).collect(),
        other => other,
    }
}

/// The snapshot, pretty-printed with a trailing newline.
fn generated() -> String {
    let snapshot = sorted(json!({
        "bash": {
            "arguments": slim::<BashArgs>(),
            "result": slim::<ToolResponse<BashData>>(),
        },
    }));
    let mut text = serde_json::to_string_pretty(&snapshot).expect("a snapshot serializes");
    text.push('\n');
    text
}

fn golden_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/io.json")
}

#[test]
fn golden_schemas_match_the_tools() {
    let generated = generated();
    let path = golden_path();
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        fs::write(&path, &generated).expect("write the golden snapshot");
        return;
    }
    let golden = fs::read_to_string(&path).unwrap_or_default();
    assert!(
        golden == generated,
        "{} is out of date: regenerate it with `UPDATE_GOLDEN=1 cargo test -p capability-io golden_schemas` and review the diff",
        path.display()
    );
}
