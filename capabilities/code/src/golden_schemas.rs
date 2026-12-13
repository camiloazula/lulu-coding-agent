//! Golden snapshot of the model-facing schemas of this capability's tools: each
//! tool's argument schema, exactly as `#[tool]` sends it, and its result entry,
//! which documents the envelope `capability-io` serializes for the backend to
//! return (`#[tool]` does not send results; the result entries are the io
//! backend's). The file `tests/golden/code.json` is the snapshot, so a
//! change to model-facing text shows in the PR diff. Regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p capability-code golden_schemas` and review the diff.

use std::path::PathBuf;

use capabilities_core::{check_golden, model_schema, render_golden, ToolResponse};
use capability_io::{AstSearchData, LanguagesData, RepoMapData};
use serde_json::json;

use crate::tools::{AstSearchArgs, DetectLanguagesArgs, RepoMapArgs};

/// The snapshot, rendered the way every capability's snapshot is. The results
/// are the envelopes `capability-io` serializes for the backend to return.
fn generated() -> String {
    render_golden(json!({
        "ast_search": {
            "arguments": model_schema::<AstSearchArgs>(),
            "result": model_schema::<ToolResponse<AstSearchData>>(),
        },
        "detect_languages": {
            "arguments": model_schema::<DetectLanguagesArgs>(),
            "result": model_schema::<ToolResponse<LanguagesData>>(),
        },
        "repo_map": {
            "arguments": model_schema::<RepoMapArgs>(),
            "result": model_schema::<ToolResponse<RepoMapData>>(),
        },
    }))
}

#[test]
fn golden_schemas_match_the_tools() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/code.json");
    check_golden(&path, &generated()).unwrap();
}
