//! What the pins of the session's view (`tests.rs`) and of the window
//! (`shell/tests.rs`) share: settling the test platform's window, a scripted
//! session's facts, and a question the agent asks.

use agent::AgentEvent;
use gpui::TestAppContext;
use serde_json::json;

use crate::facts::Facts;

/// Run the window until it is parked, with what the runtime sent it
/// delivered (`bridge::settle`).
pub(super) fn settle(cx: &TestAppContext) {
    crate::bridge::settle(|| cx.run_until_parked());
}

/// What a scripted session knows of its model.
pub(super) fn facts() -> Facts {
    let model: agent::ModelRef = "omlx:nemotron-3.5-lightning".parse().unwrap();
    Facts::new(agent::Config::default(), Some(model))
}

/// A question about a `bash` call that runs `command`.
pub(super) fn question(approval_id: u64, command: &str) -> AgentEvent {
    AgentEvent::ApprovalRequest {
        approval_id,
        tool_name: "bash".to_string(),
        label: agent::capabilities_core::tool_label("bash", &json!({ "command": command })),
        args: json!({ "command": command }),
        call_id: "c1".to_string(),
        session_rule: None,
        findings: Vec::new(),
    }
}
