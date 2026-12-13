//! Golden snapshot of the model-facing schemas of this capability's tools: each
//! tool's argument schema and its result schema, exactly as `#[tool]` sends or
//! describes them. The file `tests/golden/tool_search.json` is the snapshot, so a
//! change to model-facing text shows in the PR diff. Regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p capability-tool-search golden_schemas` and review the diff.

use std::path::PathBuf;

use capabilities_core::{check_golden, model_schema, render_golden, ToolResponse};
use serde_json::json;

use crate::tools::tool_search::{SearchToolsArgs, SearchToolsData};

/// The snapshot, rendered the way every capability's snapshot is.
fn generated() -> String {
    render_golden(json!({
        "search_tools": {
            "arguments": model_schema::<SearchToolsArgs>(),
            "result": model_schema::<ToolResponse<SearchToolsData>>(),
        },
    }))
}

#[test]
fn golden_schemas_match_the_tools() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/tool_search.json");
    check_golden(&path, &generated()).unwrap();
}
