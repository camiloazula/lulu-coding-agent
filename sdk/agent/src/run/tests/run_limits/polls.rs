//! Run-limit tests of polls: the same body gets the nudge, a changed one comes whole.

use super::*;

/// An envelope that is over the redundant-result guard's size floor.
fn big_ok(summary: &str) -> String {
    serde_json::json!({
        "code": "ok",
        "summary": summary,
        "data": { "output": "line of output\n".repeat(60) },
    })
    .to_string()
}

/// A poll of a running job returns the same output twice with nothing changed
/// between (a `bash` line that only prints is no change): the second body is
/// replaced with a nudge that says nothing changed and, for a `bash` call, to
/// `wait` for it. The call ran, and a poll whose body differs is delivered
/// whole.
#[tokio::test]
async fn the_same_poll_returning_the_same_body_with_no_change_gets_the_nudge() {
    use std::sync::atomic::AtomicU32;
    let polled = Arc::new(AtomicU32::new(0));
    let poll = fixed_tool(
        "bash",
        false,
        big_ok("exit=0: still running"),
        polled.clone(),
    );
    let poll_call = r#"{"command":"sleep 1; tail -n 5 job.log"}"#;
    let model = ScriptedModel::new(vec![
        call_turn("c1", "bash", poll_call),
        call_turn("c2", "bash", poll_call),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(poll)
            .capabilities(vec![Arc::new(AllowEverything) as Arc<dyn Capability>])
            .max_iterations(20)
            .build()
            .expect("test agent has a model"),
    );

    let result = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("poll"))
        .await
        .expect("the run ends");
    assert_eq!(result.output().map(String::as_str), Some("done"));
    assert_eq!(
        polled.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the nudge replaces a result; the call still runs"
    );
    let requests = requests.lock().unwrap();
    let results = tool_results_of(requests.last().expect("a last request"));
    let polls: Vec<&String> = results
        .iter()
        .filter(|body| body.contains("still running") || body.contains("unchanged result"))
        .collect();
    assert_eq!(polls.len(), 2, "{results:?}");
    assert!(polls[0].contains("still running"), "the first is whole");
    assert!(polls[1].contains("unchanged result"), "{}", polls[1]);
    assert!(
        polls[1].contains("call `wait` for it") && !polls[1].contains("job_wait"),
        "{}",
        polls[1]
    );
}

/// The same body after a change of the workspace is not "nothing changed": a
/// check that fails the same way after an edit keeps its result, its code
/// included, and says it is the same output as before the change.
#[tokio::test]
async fn the_same_failing_result_after_a_change_keeps_its_code_and_gets_a_note() {
    use std::sync::atomic::AtomicU32;
    let failing = serde_json::json!({
        "code": "error",
        "summary": "exit=101: test failed",
        "error": "exit 101",
        "data": { "exit": 101, "output": "test result: FAILED\n".repeat(60) },
    })
    .to_string();
    let check = fixed_tool("bash", false, failing, Arc::default());
    let edit = fixed_tool(
        "build",
        false,
        r#"{"code":"ok","summary":"BUILT"}"#.into(),
        Arc::new(AtomicU32::new(0)),
    );
    let check_call = r#"{"command":"cargo test"}"#;
    let model = ScriptedModel::new(vec![
        call_turn("c1", "bash", check_call),
        call_turn("c2", "build", "{}"),
        call_turn("c3", "bash", check_call),
        call_turn("c4", "build", "{}"),
        call_turn("c5", "bash", check_call),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(check)
            .tool(edit)
            .capabilities(vec![Arc::new(AllowEverything) as Arc<dyn Capability>])
            .max_iterations(20)
            .build()
            .expect("test agent has a model"),
    );
    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("fix it"))
        .await
        .expect("the run ends");
    let requests = requests.lock().unwrap();
    // The request after each check: its result is the last the model reads.
    for (request, first) in [(1, true), (3, false), (5, false)] {
        let results = tool_results_of(&requests[request]);
        let last = results
            .iter()
            .rev()
            .find(|body| body.contains("test result: FAILED"))
            .unwrap_or_else(|| panic!("the failure is whole in request {request}: {results:?}"));
        assert!(!results.iter().any(|body| body.contains("unchanged result")));
        let envelope: serde_json::Value = serde_json::from_str(last).expect("an envelope");
        assert_eq!(envelope["code"], "error", "{last}");
        assert_eq!(envelope["data"]["exit"], 101, "{last}");
        if first {
            assert!(envelope.get("note").is_none(), "{last}");
        } else {
            assert_eq!(envelope["note"], "same output as before your last change");
        }
    }
}

/// A body that differs from the call's last one is delivered whole.
#[tokio::test]
async fn a_poll_whose_body_changed_is_delivered_whole() {
    use std::sync::atomic::{AtomicU32, Ordering};
    let n = Arc::new(AtomicU32::new(0));
    let counter = n.clone();
    let poll = Tool::from_def(
        ToolDef::new("poll", "test tool", serde_json::json!({"type": "object"})),
        move |_ctx: CapabilityContext, _args| {
            let step = counter.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move { Ok::<_, String>(big_ok(&format!("progress {step}"))) })
        },
    );
    let build = fixed_tool(
        "build",
        false,
        r#"{"code":"ok","summary":"BUILT"}"#.into(),
        Arc::default(),
    );
    let model = ScriptedModel::new(vec![
        call_turn("c1", "poll", "{}"),
        call_turn("c2", "build", "{}"),
        call_turn("c3", "poll", "{}"),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(poll)
            .tool(build)
            .capabilities(vec![Arc::new(AllowEverything) as Arc<dyn Capability>])
            .build()
            .expect("test agent has a model"),
    );
    agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("poll"))
        .await
        .expect("the run ends");
    let requests = requests.lock().unwrap();
    let results = tool_results_of(requests.last().expect("a last request"));
    assert!(results.iter().any(|body| body.contains("progress 0")));
    assert!(results.iter().any(|body| body.contains("progress 1")));
    assert!(!results.iter().any(|body| body.contains("unchanged result")));
}

/// A `bash` line that only prints runs after a read: the work ledger still
/// lists the read on the next request. A line that builds wipes it.
#[tokio::test]
async fn a_line_that_only_prints_does_not_wipe_the_work_ledger() {
    async fn ledger_after(command: &str) -> bool {
        let read = fixed_tool(
            "noop",
            true,
            r#"{"code":"ok","summary":"noop ran"}"#.into(),
            Arc::default(),
        );
        let bash = fixed_tool(
            "bash",
            false,
            r#"{"code":"ok","summary":"exit=0: ok"}"#.into(),
            Arc::default(),
        );
        let model = ScriptedModel::new(vec![
            call_turn("c1", "noop", "{}"),
            call_turn(
                "c2",
                "bash",
                &serde_json::json!({ "command": command }).to_string(),
            ),
            text_turn("done"),
        ]);
        let requests = model.requests.clone();
        let agent = Arc::new(
            Runner::<CapabilityContext, String>::builder()
                .model_arc(Arc::new(model))
                .system_prompt("sys")
                .tool(read)
                .tool(bash)
                .capabilities(vec![Arc::new(AllowEverything) as Arc<dyn Capability>])
                .build()
                .expect("test agent has a model"),
        );
        agent
            .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
            .await
            .expect("the run ends");
        let requests = requests.lock().unwrap();
        let last = requests.last().expect("a last request");
        last.messages
            .iter()
            .map(Message::text_content)
            .any(|text| text.contains("noop -> noop ran"))
    }
    assert!(ledger_after("echo '== poll =='; sleep 5; tail -n 5 job.log").await);
    assert!(!ledger_after("cargo build").await);
}
