//! A typed tool's argument check, and none for a tool with its own handler.

use super::{Tool, ToolDef};
use serde_json::json;

#[derive(serde::Deserialize)]
struct Args {
    command: String,
    #[serde(default)]
    timeout: Option<u32>,
}

fn typed() -> Tool<()> {
    let def = ToolDef::new(
        "run",
        "runs",
        json!({
            "type": "object",
            "properties": {
                "command": { "type": "string" },
                "timeout": { "type": ["integer", "null"] },
            },
            "required": ["command"],
        }),
    );
    Tool::typed(def, |(), args: Args| async move {
        Ok::<_, String>(format!("{}:{:?}", args.command, args.timeout))
    })
}

/// The check decodes as the handler does: the same message for the same
/// arguments, and the loose literals the handler accepts pass.
#[tokio::test]
async fn a_typed_tool_checks_its_arguments_as_its_handler_decodes_them() {
    let tool = typed();
    assert!(tool.check_args(&json!({"command": "ls"})).is_ok());
    assert!(tool
        .check_args(&json!({"command": "ls", "timeout": "None"}))
        .is_ok());
    for bad in [json!({}), json!({"command": 5}), json!("ls"), json!(null)] {
        let checked = tool
            .check_args(&bad)
            .expect_err("does not decode")
            .to_string();
        assert!(
            checked.starts_with("tool argument decode failed:"),
            "{checked}"
        );
        let ran = (tool.handler)((), bad.clone())
            .await
            .expect_err("the handler refuses it too")
            .to_string();
        assert_eq!(checked, ran, "{bad}");
    }
}

/// A tool that decodes inside its own handler has nothing to check
/// ahead of it: it answers `Ok` and its handler judges the call.
#[test]
fn a_tool_with_its_own_handler_has_no_check() {
    let def = ToolDef::new("raw", "raw", json!({"type": "object"}));
    let tool = Tool::from_def(def, |(): (), _args: serde_json::Value| async {
        Ok::<_, String>(String::new())
    });
    assert!(tool.check_args(&json!(null)).is_ok());
}
