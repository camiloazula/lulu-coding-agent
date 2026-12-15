//! Golden snapshot of the model-facing schemas of this capability's tools: each
//! tool's argument schema and its result schema, exactly as `#[tool]` sends or
//! describes them. The file `tests/golden/skills.json` is the snapshot, so a
//! change to model-facing text shows in the PR diff. Regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p capability-skills golden_schemas` and review the diff.

use std::path::PathBuf;

use capabilities_core::{check_golden, model_schema, render_golden, ToolResponse};
use serde_json::json;

use crate::tools::use_skill::{UseSkillArgs, UseSkillData};

/// The snapshot, rendered the way every capability's snapshot is.
fn generated() -> String {
    render_golden(json!({
        "use_skill": {
            "arguments": model_schema::<UseSkillArgs>(),
            "result": model_schema::<ToolResponse<UseSkillData>>(),
        },
    }))
}

#[test]
fn golden_schemas_match_the_tools() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/skills.json");
    check_golden(&path, &generated()).unwrap();
}
