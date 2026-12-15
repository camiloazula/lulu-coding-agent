//! Golden snapshot of the model-facing schemas of this capability's tools: each
//! tool's argument schema and its result schema, exactly as `#[tool]` sends or
//! describes them. The file `tests/golden/io.json` is the snapshot, so a change
//! to model-facing text shows in the PR diff. Regenerate it with
//! `UPDATE_GOLDEN=1 cargo test -p capability-io golden_schemas` and review the diff.

use std::path::PathBuf;

use capabilities_core::{check_golden, model_schema, render_golden, ToolResponse};
use serde_json::json;

use crate::response::{BashData, EditData, ReadData, WriteData};
use crate::tools::args::{BashArgs, EditArgs, NoArgs, ReadArgs, TextSearchArgs, WriteArgs};
use crate::tools::text_search::TextSearchData;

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
        "stop": {
            "arguments": model_schema::<NoArgs>(),
            "result": model_schema::<ToolResponse<BashData>>(),
        },
        "read": {
            "arguments": model_schema::<ReadArgs>(),
            "result": model_schema::<ToolResponse<ReadData>>(),
        },
        "text_search": {
            "arguments": model_schema::<TextSearchArgs>(),
            "result": model_schema::<ToolResponse<TextSearchData>>(),
        },
        "wait": {
            "arguments": model_schema::<NoArgs>(),
            "result": model_schema::<ToolResponse<BashData>>(),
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

/// The model's `bash` takes a command and `background` and no `timeout`: a
/// timeout would mean three things (how long to wait, when to kill, how long a
/// `wait` blocks), and its default was the trap. How long a call stays on a
/// command is the harness's, a setting and a limit, not an argument.
#[test]
fn bash_has_background_and_no_timeout() {
    let schema = model_schema::<BashArgs>();
    let properties = schema["properties"].as_object().expect("an object schema");
    let mut names: Vec<&str> = properties.keys().map(String::as_str).collect();
    names.sort_unstable();
    assert_eq!(names, ["background", "command"]);
    assert_eq!(schema["required"], json!(["command"]));
    // The tools that act on the job take nothing.
    assert!(
        model_schema::<NoArgs>().get("properties").is_none(),
        "`wait` and `stop` take no arguments"
    );
}
