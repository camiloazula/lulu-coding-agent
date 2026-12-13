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
                .call
                .progress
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
            RunEvent::ToolProgress { call_id, chunk, .. } => {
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

/// What a tool reports while it runs is scrubbed before it leaves the run, as
/// its result is: a secret a command prints mid-run never shows raw, and the
/// characters a terminal would obey are gone.
#[tokio::test]
async fn a_tools_progress_is_redacted_before_it_leaves_the_run() {
    let key = fake_anthropic_key();
    let printed = format!("token {key}\n\x1b[31mred\x1b[0m\n");
    let tool = Tool::from_def(
        ToolDef::new(
            "chatty",
            "prints a secret",
            serde_json::json!({"type":"object","properties":{}}),
        ),
        move |ctx: CapabilityContext, _args: serde_json::Value| {
            let printed = printed.clone();
            async move {
                ctx.call.progress.expect("progress").report_spent(printed);
                Ok::<String, String>("{}".to_string())
            }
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
    let mut shown = String::new();
    let mut spent = false;
    while let Some(event) = rx.recv().await {
        if let RunEvent::ToolProgress {
            chunk, spent: last, ..
        } = event
        {
            shown.push_str(&chunk);
            spent |= last;
        }
    }
    handle.await.expect("joins").expect("run succeeds");
    assert!(!shown.contains("sk-ant-"), "{shown}");
    assert!(shown.contains("[redacted:api_key]"), "{shown}");
    assert!(!shown.contains('\x1b'), "{shown:?}");
    assert!(spent, "the tool's budget being spent is carried");
}
