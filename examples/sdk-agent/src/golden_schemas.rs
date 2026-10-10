//! Golden snapshot of the model-facing argument schema of this example's tool.
//! Its result is a bare number, which carries no metadata, so the snapshot
//! records the arguments only. The file `tests/golden/sdk_agent.json` is the
//! snapshot. Regenerate it with `UPDATE_GOLDEN=1 cargo test -p sdk-agent golden_schemas`
//! and review the diff.

use std::path::PathBuf;

use lulu_sdk::tool_expansion::{model::slim_schema, schemars, serde_json};

use crate::AddArgs;

fn generated() -> serde_json::Value {
    serde_json::json!({
        "add_to_tally": {
            "arguments": slim_schema(
                serde_json::to_value(schemars::schema_for!(AddArgs))
                    .unwrap_or_else(|_| serde_json::json!({ "type": "object" })),
            ),
        },
    })
}

/// Compared as parsed JSON, so the key order of the file does not matter.
#[test]
fn golden_schemas_match_the_tools() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/sdk_agent.json");
    if std::env::var("UPDATE_GOLDEN").is_ok_and(|value| value == "1") {
        let text = serde_json::to_string_pretty(&generated()).unwrap();
        std::fs::write(&path, format!("{text}\n")).unwrap();
        return;
    }
    let golden = std::fs::read_to_string(&path).unwrap_or_default();
    let golden: serde_json::Value = serde_json::from_str(&golden).unwrap();
    assert_eq!(golden, generated(), "{} is out of date", path.display());
}
