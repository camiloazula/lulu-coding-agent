//! Golden snapshot of the model-facing schemas of this capability's tools: each
//! tool's argument schema and its result schema, exactly as `#[tool]` sends or
//! describes them. The file `tests/golden/io.json` is the snapshot, so a change
//! to model-facing text shows in the PR diff. Regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p capability-io golden_schemas` and review the diff.

use std::path::PathBuf;

use capabilities_core::{check_golden, model_schema, render_golden, ToolResponse};
use serde_json::{json, Value};

use crate::response::{BashData, EditData, ReadData, WriteData};
use crate::tools::bash::{DEFAULT_BASH_TIMEOUT_SECS, MAX_BASH_TIMEOUT_SECS, MIN_BASH_TIMEOUT_SECS};
use crate::tools::text_search::TextSearchData;
use crate::{BashArgs, EditArgs, ReadArgs, TextSearchArgs, WriteArgs};

/// The snapshot, rendered the way every capability's snapshot is.
fn generated() -> String {
    render_golden(json!({
        "bash": {
            "arguments": model_schema::<BashArgs>(),
            "result": model_schema::<ToolResponse<BashData>>(),
        },
        "edit": {
            "arguments": model_schema::<EditArgs>(),
            "result": model_schema::<ToolResponse<EditData>>(),
        },
        "read": {
            "arguments": model_schema::<ReadArgs>(),
            "result": model_schema::<ToolResponse<ReadData>>(),
        },
        "text_search": {
            "arguments": model_schema::<TextSearchArgs>(),
            "result": model_schema::<ToolResponse<TextSearchData>>(),
        },
        "write": {
            "arguments": model_schema::<WriteArgs>(),
            "result": model_schema::<ToolResponse<WriteData>>(),
        },
    }))
}

#[test]
fn golden_schemas_match_the_tools() {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/io.json");
    check_golden(&path, &generated()).unwrap();
}

/// The timeout's bounds come from the constants the clamp uses, so they
/// cannot drift apart: the schema's `default`, `minimum` and `maximum` are the
/// constants themselves. They are said there once: the description, sent on
/// every request, does not repeat them.
#[test]
fn the_timeout_bounds_are_the_constants_said_once() {
    let schema = model_schema::<BashArgs>();
    let timeout: &Value = &schema["properties"]["timeout"];
    assert_eq!(timeout["default"], json!(DEFAULT_BASH_TIMEOUT_SECS));
    assert_eq!(timeout["maximum"], json!(MAX_BASH_TIMEOUT_SECS));
    assert_eq!(timeout["minimum"], json!(MIN_BASH_TIMEOUT_SECS));
    let description = timeout["description"].as_str().unwrap();
    for bound in [DEFAULT_BASH_TIMEOUT_SECS, MAX_BASH_TIMEOUT_SECS] {
        assert!(
            !description.contains(&bound.to_string()),
            "the schema states {bound}; the description repeats it: {description}"
        );
    }
}
