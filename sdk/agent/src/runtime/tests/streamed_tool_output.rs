use super::*;
use capabilities_core::CapabilityContext;

/// A tool that reports lines while it runs reaches the run's events between
/// its start and its end, in the order it reported them, and the tool's own
/// result is still the one the model gets.
#[tokio::test]
async fn a_tools_progress_arrives_between_its_start_and_its_end_in_order() {
    let tool = Tool::from_def(
        ToolDef::new(
            "chatty",
            "reports lines as it goes",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        |ctx: CapabilityContext, _args: serde_json::Value| async move {
            let progress = ctx
                .tool_progress
                .expect("the run gives a call its progress");
            progress.report("one\n");
            tokio::task::yield_now().await;
            progress.report("two\n");
            Ok::<String, String>("{}".to_string())
        },
    )
    .read_only();
    let model = ScriptedModel::new(vec![call_turn("c1", "chatty", "{}"), text_turn("done")]);
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(tool)
            .capabilities(Vec::new())
            .build()
            .expect("test agent has a model"),
    );

    let (mut rx, handle) = agent.run_stream(CapabilityContext::detached(), "go", vec![]);
    let mut seen = Vec::new();
    while let Some(event) = rx.recv().await {
        match event {
            RunEvent::ToolStart { call_id, .. } => seen.push(format!("start {call_id}")),
            RunEvent::ToolProgress { call_id, chunk } => {
                seen.push(format!("progress {call_id} {chunk:?}"));
            }
            RunEvent::ToolEnd { call_id, .. } => seen.push(format!("end {call_id}")),
            _ => {}
        }
    }
    handle.await.expect("joins").expect("run succeeds");
    assert_eq!(
        seen,
        [
            "start c1",
            "progress c1 \"one\\n\"",
            "progress c1 \"two\\n\"",
            "end c1"
        ]
    );
}
