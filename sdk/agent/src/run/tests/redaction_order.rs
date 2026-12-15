//! Pins why `lulu` registers `redaction` before `grounding`: `after_tool` is a
//! pipeline over one working copy of the result, so grounding records what
//! the capabilities registered ahead of it left. With redaction first, the
//! evidence grounding keeps, and later quotes back to the model in a repair
//! message, holds the masked secret, never the raw one. The request-boundary
//! pass masks what is sent to the provider either way; the repair message is
//! also appended to the run's history, where only this order keeps it clean.
//! `clients/cli/src/registration.rs` pins the order itself.

use super::*;

/// A `cargo test` that failed with a secret in its output, shaped like the io
/// capability's `bash` result.
fn failing_test_run() -> Tool<CapabilityContext> {
    Tool::from_def(
        ToolDef::new(
            "bash",
            "runs a command",
            serde_json::json!({"type":"object","properties":{"command":{"type":"string"}}}),
        ),
        |_ctx: CapabilityContext, _args: serde_json::Value| async move {
            let line = format!("error: login rejected for key {}", fake_anthropic_key());
            Ok::<String, String>(
                serde_json::json!({
                    "code": "ok",
                    "data": {"exit": 101, "output": line}
                })
                .to_string(),
            )
        },
    )
    .read_only()
}

/// Run a turn where the model runs the failing test and then claims success, so
/// grounding (the unverified-change rule) bounces it with the test's
/// diagnostic. Returns the text of every message the run appended.
async fn claimed_success_after_a_failing_run(
    capabilities: Vec<Arc<dyn Capability>>,
) -> Vec<String> {
    let model = ScriptedModel::new(vec![
        call_turn("c1", "bash", r#"{"command":"cargo test"}"#),
        text_turn("All tests pass."),
        text_turn("The test run fails: the login is rejected."),
    ]);
    let runner = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(failing_test_run())
            .capabilities(capabilities)
            .build()
            .expect("test agent has a model"),
    );
    let result = runner
        .run_request(
            CapabilityContext::detached(),
            RunRequest::prompt("run the tests"),
        )
        .await
        .expect("the run ends");
    assert_eq!(
        result.end,
        RunEnd::Output("The test run fails: the login is rejected.".into())
    );
    result
        .new_messages
        .iter()
        .map(|message| serde_json::to_string(message).expect("message serializes"))
        .collect()
}

fn repair_message(messages: &[String]) -> &String {
    messages
        .iter()
        .find(|message| message.contains("Diagnostic:"))
        .unwrap_or_else(|| panic!("grounding sent no repair message: {messages:#?}"))
}

#[tokio::test]
async fn grounding_registered_after_redaction_records_the_masked_result() {
    let messages = claimed_success_after_a_failing_run(vec![
        capability_redaction::register(),
        capability_grounding::register(),
    ])
    .await;
    let repair = repair_message(&messages);
    assert!(
        repair.contains("[redacted:api_key]"),
        "grounding must quote the masked diagnostic: {repair}"
    );
    for message in &messages {
        assert!(
            !message.contains("sk-ant-"),
            "raw key in history: {message}"
        );
    }
}

/// The counterfactual: registered the other way round, grounding records the
/// raw result and quotes the secret back into the run's history. This is the
/// failure the registration order prevents.
#[tokio::test]
async fn grounding_registered_before_redaction_would_record_the_raw_secret() {
    let messages = claimed_success_after_a_failing_run(vec![
        capability_grounding::register(),
        capability_redaction::register(),
    ])
    .await;
    let repair = repair_message(&messages);
    assert!(
        repair.contains(&fake_anthropic_key()),
        "expected the raw key when grounding runs first: {repair}"
    );
}
