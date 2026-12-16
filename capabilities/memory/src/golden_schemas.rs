//! Golden snapshot of the model-facing schemas of this capability's tools: each
//! tool's argument schema and its result schema, exactly as the tool sends or
//! describes them. The file `tests/golden/memory.json` is the snapshot, so a
//! change to model-facing text shows in the PR diff. Regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p capability-memory golden_schemas` and review the diff.
//!
//! It also holds the envelope of a line of a session's trace record
//! (`capabilities_core::TraceLine`), which memory writes beside the transcript:
//! a change to what is on disk shows in the diff too. What a turn's body holds
//! is the agent's: a checked-in record pins it
//! (`sdk/agent/tests/golden/trace-record.jsonl`, written and read back by the
//! agent's tests).

use std::path::PathBuf;

use capabilities_core::{check_golden, model_schema, render_golden, ToolResponse, TraceLine};
use serde_json::json;

use crate::tools::history_lookup::{HistoryLookupArgs, HistoryLookupData};

/// The snapshot, rendered the way every capability's snapshot is.
fn generated() -> String {
    render_golden(json!({
        "history_lookup": {
            "arguments": model_schema::<HistoryLookupArgs>(),
            "result": model_schema::<ToolResponse<HistoryLookupData>>(),
        },
        "trace_record": {
            "line": serde_json::to_value(schemars::schema_for!(TraceLine)).unwrap_or_default(),
        },
    }))
}

#[test]
fn golden_schemas_match_the_tools() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/memory.json");
    check_golden(&path, &generated()).unwrap();
}
