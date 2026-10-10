//! Golden snapshot of the model-facing schemas of this capability's tools: each
//! tool's argument schema and its result schema, exactly as `#[tool]` sends or
//! describes them. The file `tests/golden/browser.json` is the snapshot, so a
//! change to model-facing text shows in the PR diff. Regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p capability-browser golden_schemas` and review the diff.

use std::path::PathBuf;

use capabilities_core::{check_golden, model_schema, render_golden, ToolResponse};
use serde_json::json;

use crate::tools::{
    ActionData, ClickArgs, NavigateArgs, NavigateData, ScreenshotArgs, ScreenshotData,
    SnapshotArgs, SnapshotData, TypeArgs,
};

/// The snapshot, rendered the way every capability's snapshot is.
fn generated() -> String {
    render_golden(json!({
        "browser_click": {
            "arguments": model_schema::<ClickArgs>(),
            "result": model_schema::<ToolResponse<ActionData>>(),
        },
        "browser_navigate": {
            "arguments": model_schema::<NavigateArgs>(),
            "result": model_schema::<ToolResponse<NavigateData>>(),
        },
        "browser_screenshot": {
            "arguments": model_schema::<ScreenshotArgs>(),
            "result": model_schema::<ToolResponse<ScreenshotData>>(),
        },
        "browser_snapshot": {
            "arguments": model_schema::<SnapshotArgs>(),
            "result": model_schema::<ToolResponse<SnapshotData>>(),
        },
        "browser_type": {
            "arguments": model_schema::<TypeArgs>(),
            "result": model_schema::<ToolResponse<ActionData>>(),
        },
    }))
}

#[test]
fn golden_schemas_match_the_tools() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/browser.json");
    check_golden(&path, &generated()).unwrap();
}
