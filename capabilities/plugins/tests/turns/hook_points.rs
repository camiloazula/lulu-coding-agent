//! The other hook points of a turn and a session: context, tools, results, start and end.

use super::*;

fn pid_of(path: &Path) -> u32 {
    std::fs::read_to_string(path)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

fn alive(pid: u32) -> bool {
    use nix::errno::Errno;
    use nix::sys::signal::kill;
    use nix::unistd::Pid;
    kill(Pid::from_raw(i32::try_from(pid).unwrap()), None) != Err(Errno::ESRCH)
}

async fn wait_for(path: &Path) {
    let start = Instant::now();
    while !path.exists() {
        assert!(
            start.elapsed() < Duration::from_secs(20),
            "{} never appeared",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

// ---------------------------------------------------------------------------
// before_request, after_tool, before_finish, before_turn
// ---------------------------------------------------------------------------

fn system_text(request: &CompletionRequest) -> String {
    let first: &Message = request.messages.first().unwrap();
    first.text_content()
}

#[tokio::test]
async fn a_plugins_system_context_follows_the_workspace_contexts() {
    let fixture = Fx::new();
    fixture.plugin(
        "context",
        &json!({ "before_request": entry(&["system_context", "PLUGIN-CONTEXT-MARK"]) }),
    );
    let model = ScriptedModel::new(vec![text("done")]);
    let requests = model.requests.clone();

    fixture
        .runner(
            model,
            vec![capability_workspace_context::register()],
            &fixture.capability(),
        )
        .run_request(fixture.context(), RunRequest::prompt("hello"))
        .await
        .unwrap();

    let system = system_text(&requests.lock().unwrap()[0]);
    let own = system
        .find("PLUGIN-CONTEXT-MARK")
        .expect("the plugin's text");
    let workspace = system
        .find("Working directory")
        .expect("the workspace context's text");
    assert!(workspace < own, "plugins register last: {system}");
}

#[tokio::test]
async fn a_plugin_can_drop_a_tool_from_one_request() {
    let fixture = Fx::new();
    fixture.plugin(
        "no-bash",
        &json!({ "before_request": entry(&["drop_tool", "bash"]) }),
    );
    let model = ScriptedModel::new(vec![text("done")]);
    let requests = model.requests.clone();

    fixture
        .runner(model, vec![], &fixture.capability())
        .run_request(fixture.context(), RunRequest::prompt("hello"))
        .await
        .unwrap();

    let tools: Vec<String> = requests.lock().unwrap()[0]
        .tools
        .iter()
        .map(|tool| tool.name.clone())
        .collect();
    assert!(!tools.contains(&"bash".to_owned()), "{tools:?}");
    assert!(tools.contains(&"read".to_owned()), "{tools:?}");
}

#[tokio::test]
async fn the_second_plugin_to_edit_a_result_sees_the_first_ones_edit() {
    let fixture = Fx::new();
    std::fs::write(fixture.file("notes.md"), "alpha\n").unwrap();
    fixture.plugin(
        "a-first",
        &json!({ "after_tool": entry(&["append_result", "[A]"]) }),
    );
    fixture.plugin(
        "b-second",
        &json!({ "after_tool": entry(&["append_result", "[B]"]) }),
    );
    let model = ScriptedModel::new(vec![
        call("r1", "read", &json!({"path": "notes.md"})),
        text("done"),
    ]);
    let requests = model.requests.clone();

    fixture
        .runner(model, vec![], &fixture.capability())
        .run_request(fixture.context(), RunRequest::prompt("read it"))
        .await
        .unwrap();

    // The second hook appends to the result it was told, so `[A][B]` means it
    // was told the first one's edit.
    let results = tool_results(&requests.lock().unwrap());
    assert!(results[0].contains("[A][B]"), "{}", results[0]);
}

#[tokio::test]
async fn a_before_finish_retry_stops_at_the_run_loops_budget() {
    let fixture = Fx::new();
    fixture.plugin(
        "picky",
        &json!({ "before_finish": entry(&["retry", "say more"]) }),
    );
    let model = ScriptedModel::new(
        ["a", "b", "c", "d", "e", "f"]
            .iter()
            .map(|reply| text(reply))
            .collect(),
    );
    let requests = model.requests.clone();

    let result = fixture
        .runner(model, vec![], &fixture.capability())
        .run_request(fixture.context(), RunRequest::prompt("go"))
        .await
        .unwrap();

    // The loop's budget is three retries: the fourth answer ends the turn
    // though the plugin would send it back again.
    assert_eq!(requests.lock().unwrap().len(), 4);
    assert_eq!(result.end, RunEnd::Output("d".into()));
}

#[tokio::test]
async fn a_before_turn_abort_ends_the_turn() {
    let fixture = Fx::new();
    fixture.plugin(
        "stopper",
        &json!({ "before_turn": entry(&["abort", "not today"]) }),
    );
    let model = ScriptedModel::new(vec![text("never")]);
    let requests = model.requests.clone();

    let result = fixture
        .runner(model, vec![], &fixture.capability())
        .run_request(fixture.context(), RunRequest::prompt("go"))
        .await;

    let Err(error) = result else {
        panic!("the turn must not run");
    };
    let error = error.to_string();
    assert!(
        error.contains("plugin stopper: not today"),
        "the plugin's reason: {error}"
    );
    assert!(requests.lock().unwrap().is_empty(), "no request was sent");
}

// ---------------------------------------------------------------------------
// after_turn, async hooks and the session boundaries
// ---------------------------------------------------------------------------

#[tokio::test]
async fn an_async_after_turn_hook_never_delays_the_turn_and_is_gone_after_shutdown() {
    let fixture = Fx::new();
    // Writes its pid to PLUGIN_DATA/slow.pid and sleeps two minutes.
    fixture.plugin(
        "slow",
        &json!({ "after_turn": entry_with(&["sleep", "slow"], &json!({"async": true})) }),
    );
    let plugins = fixture.capability();
    let model = ScriptedModel::new(vec![text("one"), text("two")]);
    let runner = fixture.runner(model, vec![], &plugins);

    let started = Instant::now();
    let result = runner
        .run_request(fixture.context(), RunRequest::prompt("go"))
        .await
        .unwrap();
    assert_eq!(result.end, RunEnd::Output("one".into()));
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the turn waited for a hook that sleeps for two minutes"
    );

    let pid_file = fixture.data("slow", "slow.pid");
    wait_for(&pid_file).await;
    let pid = pid_of(&pid_file);
    assert!(alive(pid), "the async hook runs after the turn ended");

    // The dispatcher's shutdown kills it.
    CapabilitySet::from(vec![plugins.clone() as Arc<dyn Capability>])
        .shutdown(agent::ShutdownBoundary::AgentShutdown)
        .await;
    let waited = Instant::now();
    while alive(pid) {
        assert!(waited.elapsed() < Duration::from_secs(10), "{pid} lives");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // Nothing starts after it.
    std::fs::remove_file(&pid_file).unwrap();
    runner
        .run_request(fixture.context(), RunRequest::prompt("again"))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!pid_file.exists(), "an async hook started after shutdown");
}

#[tokio::test]
async fn a_synchronous_after_turn_hook_runs_once_per_turn() {
    let fixture = Fx::new();
    fixture.plugin(
        "watch",
        &json!({ "after_turn": entry(&["record", "after_turn"]) }),
    );
    let model = ScriptedModel::new(vec![text("one")]);

    fixture
        .runner(model, vec![], &fixture.capability())
        .run_request(fixture.context(), RunRequest::prompt("go"))
        .await
        .unwrap();

    let seen = fixture.recorded("watch", "after_turn");
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0]["method"], "hook/after_turn");
    assert_eq!(seen[0]["params"]["session_id"], "turns");
}

#[tokio::test]
async fn session_start_sees_its_source_and_session_end_its_reason() {
    let fixture = Fx::new();
    fixture.plugin(
        "watch",
        &json!({
            "session_start": entry(&["record", "start"]),
            "session_end": entry(&["record", "end"]),
        }),
    );
    let plugins = fixture.capability();
    let set = CapabilitySet::from(vec![plugins.clone() as Arc<dyn Capability>]);

    set.reset_session(SessionSource::New).await;
    set.reset_session(SessionSource::Resume).await;
    set.shutdown(agent::ShutdownBoundary::BundleRebuild).await;
    // A second shutdown (the process's own, after a rebuild's) is not a
    // second session end.
    set.shutdown(agent::ShutdownBoundary::AgentShutdown).await;

    let starts = fixture.recorded("watch", "start");
    let sources: Vec<&Value> = starts
        .iter()
        .map(|line| &line["params"]["source"])
        .collect();
    assert_eq!(sources, ["new", "resume"]);
    assert_eq!(
        starts[1]["params"]["cwd"],
        fixture.workspace.path().to_string_lossy().as_ref()
    );
    let ends = fixture.recorded("watch", "end");
    assert_eq!(ends.len(), 1, "{ends:?}");
    assert_eq!(ends[0]["params"]["reason"], "bundle rebuild");
}

/// A capability shut down and configured again (a shared one a rebuild
/// retired, switched off and on again) opens again: its plugins start a
/// session before its next turn, and end it at the next shutdown.
#[tokio::test]
async fn a_capability_configured_after_its_shutdown_opens_again() {
    let fixture = Fx::new();
    fixture.plugin(
        "watch",
        &json!({
            "session_start": entry(&["record", "start"]),
            "session_end": entry(&["record", "end"]),
        }),
    );
    let plugins = fixture.capability();
    let set = CapabilitySet::from(vec![plugins.clone() as Arc<dyn Capability>]);
    set.reset_session(SessionSource::New).await;
    set.shutdown(agent::ShutdownBoundary::BundleRebuild).await;

    plugins.configure(&config::Config::default());
    let model = ScriptedModel::new(vec![text("one")]);
    fixture
        .runner(model, vec![], &plugins)
        .run_request(fixture.context(), RunRequest::prompt("go"))
        .await
        .unwrap();
    set.shutdown(agent::ShutdownBoundary::AgentShutdown).await;

    assert_eq!(fixture.recorded("watch", "start").len(), 2, "started again");
    let ends = fixture.recorded("watch", "end");
    let reasons: Vec<&Value> = ends.iter().map(|line| &line["params"]["reason"]).collect();
    assert_eq!(reasons, ["bundle rebuild", "agent shutdown"]);
}

#[tokio::test]
async fn an_async_session_end_is_waited_for_up_to_its_timeout_and_then_killed() {
    // One that ends on its own is waited for: what it does lands before
    // shutdown returns, though its reply is never read.
    let fixture = Fx::new();
    fixture.plugin(
        "tidy",
        &json!({ "session_end": entry_with(&["pause_record", "end", "400"], &json!({"async": true, "timeout_ms": 5000})) }),
    );
    let set = CapabilitySet::from(vec![fixture.capability() as Arc<dyn Capability>]);
    set.shutdown(agent::ShutdownBoundary::AgentShutdown).await;
    let ends = fixture.recorded("tidy", "end");
    assert_eq!(ends.len(), 1, "shutdown returned before the hook ended");
    assert_eq!(ends[0]["params"]["reason"], "agent shutdown");

    // One that never ends is killed at its timeout, with what it started,
    // and shutdown returns then: nothing outlives lulu. The timeout is one
    // the test runs past, long enough that the hook's first act (its pid
    // file) is done by then; the limits the test stays inside are far
    // shorter than the two minutes the hook would sleep.
    let fixture = Fx::new();
    fixture.plugin(
        "stuck",
        &json!({ "session_end": entry_with(&["sleep", "end"], &json!({"async": true, "timeout_ms": 5000})) }),
    );
    let set = CapabilitySet::from(vec![fixture.capability() as Arc<dyn Capability>]);
    let started = Instant::now();
    set.shutdown(agent::ShutdownBoundary::AgentShutdown).await;
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "shutdown waited past the hook's timeout: {:?}",
        started.elapsed()
    );
    let pid_file = fixture.data("stuck", "end.pid");
    assert!(pid_file.exists(), "the hook never ran");
    let pid = pid_of(&pid_file);
    let waited = Instant::now();
    while alive(pid) {
        assert!(
            waited.elapsed() < Duration::from_secs(2),
            "{pid} outlived the shutdown"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
