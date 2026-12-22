//! A trusted plugin changed between turns, a slow hook's words, and the secrets hidden.

use super::*;

/// A trusted project plugin whose folder changes between two turns stops
/// running as trusted from the next turn: no hook runs, its gate is gone as an
/// untrusted plugin's is, and its rows say untrusted, with no rebuild. The
/// folder is looked at once a turn, so a change mid-turn counts from the next
/// turn, and a touch is not a change.
#[tokio::test]
async fn a_trusted_plugin_changed_between_turns_stops_running_at_the_next_turn() {
    use capability_plugins::{content_hash, PluginState, PluginsConfigExt as _};
    let fixture = Fx::new();
    let dir = fixture.plugin_in(
        &fixture.workspace.path().join(".lulu/plugins/proj"),
        "proj",
        &json!({ "before_tool": entry(&["record", "gate"]) }),
    );
    let mut cfg = config::Config::default();
    cfg.set_plugin_trust_pin(
        format!("{}:proj", fixture.workspace.path().display()),
        content_hash(&dir).unwrap(),
    );
    let plugins = PluginsCapability::with_storage(fixture.dirs()).without_sandbox();
    plugins.bind_resources(
        &CapabilityResources::new(None)
            .with_workspace_dirs(vec![fixture.workspace.path().to_path_buf()]),
    );
    plugins.configure(&cfg);
    let ctx = fixture.context();
    let ask = || async {
        plugins
            .before_tool(&ctx, "bash", false, &mut json!({"command": "true"}))
            .await
    };
    let gates = || fixture.recorded("proj", "gate").len();

    // Turn one, unchanged: it runs.
    plugins.before_turn(&ctx).await.unwrap();
    ask().await;
    assert_eq!(gates(), 1);

    // Turn two, after a touch (same bytes, a new modification time): it runs.
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        std::fs::read(dir.join("dev.lulu/hooks.json")).unwrap(),
    )
    .unwrap();
    plugins.before_turn(&ctx).await.unwrap();
    ask().await;
    assert_eq!(gates(), 2, "a touch is not a change");

    // A change mid-turn: this turn already looked, so it counts from the next.
    std::fs::write(dir.join("dev.lulu/extra"), "changed after the scan").unwrap();
    ask().await;
    assert_eq!(gates(), 3, "the turn keeps the look it took");
    assert_eq!(plugins.state_of(&plugins.found()[0]), PluginState::On);

    // Turn three: the look sees the change, and nothing of the plugin runs.
    plugins.before_turn(&ctx).await.unwrap();
    ask().await;
    ask().await;
    assert_eq!(gates(), 3, "the changed plugin's hook did not run");
    assert_eq!(
        plugins.state_of(&plugins.found()[0]),
        PluginState::Untrusted
    );
    let rows = plugins.status_rows(&CapabilityContext::detached());
    assert!(rows[0].value.starts_with("untrusted"), "{rows:?}");

    // Putting the file back does not bring it back: a scan does (its pin
    // matches again), and a rescan with the old pin finds it as it was.
    std::fs::remove_file(dir.join("dev.lulu/extra")).unwrap();
    plugins.before_turn(&ctx).await.unwrap();
    ask().await;
    assert_eq!(gates(), 3);
    plugins.configure(&cfg);
    plugins.before_turn(&ctx).await.unwrap();
    ask().await;
    assert_eq!(gates(), 4);
    assert_eq!(plugins.state_of(&plugins.found()[0]), PluginState::On);
}

/// The words a slow hook gave while a turn ran, in order: `Some(word)` when
/// it showed, `None` when it was taken back.
async fn hook_words(fixture: &Fx, plugins: &[(&str, Value)]) -> Vec<Option<String>> {
    for (name, hooks) in plugins {
        fixture.plugin(name, hooks);
    }
    let model = ScriptedModel::new(vec![
        call("b1", "bash", &json!({"command": "true"})),
        text("done"),
    ]);
    let (status, mut words) = capabilities_core::HookStatus::channel();
    let mut ctx = fixture.context();
    ctx.run.hook_status = Some(status);
    fixture
        .runner(model, vec![], &fixture.capability())
        .run_request(ctx, RunRequest::prompt("run it"))
        .await
        .unwrap();
    let mut seen = Vec::new();
    while let Ok(word) = words.try_recv() {
        seen.push(word);
    }
    seen
}

/// A synchronous hook that runs past 300 ms gives its `status_message` as the
/// word the live area shows, and takes it back when it ends; a hook with none
/// is called `<plugin> · <hook>`; a quick hook says nothing.
#[tokio::test]
async fn a_slow_hook_gives_its_status_message_and_a_quick_one_says_nothing() {
    let slow = json!({ "before_tool": entry_with(
        &["slow", "700"],
        &json!({"status_message": "Checking the call", "timeout_ms": 5000}),
    ) });
    let words = hook_words(&Fx::new(), &[("careful", slow)]).await;
    assert_eq!(
        words,
        [Some("Checking the call".to_owned()), None],
        "shown past 300 ms, taken back when the hook ends"
    );

    let unnamed = json!({ "before_tool": entry_with(
        &["slow", "700"],
        &json!({"timeout_ms": 5000}),
    ) });
    let words = hook_words(&Fx::new(), &[("careful", unnamed)]).await;
    assert_eq!(
        words,
        [Some("careful · before_tool".to_owned()), None],
        "with no status_message the plugin and the hook name it"
    );

    // A hook killed at its timeout takes its word back too: the gate
    // fails closed and the word never stays up.
    let stuck = json!({ "before_tool": entry_with(
        &["slow", "5000"],
        &json!({"status_message": "Checking the call", "timeout_ms": 600}),
    ) });
    let words = hook_words(&Fx::new(), &[("careful", stuck)]).await;
    assert_eq!(
        words,
        [Some("Checking the call".to_owned()), None],
        "a timed-out hook ends its word"
    );

    // A quick hook leaves no word up. Whether it shows one at all is how long
    // a process takes to start against `SHOW_AFTER`, which a loaded machine
    // can pass: that a hook ending in time says nothing is held on a paused
    // clock, in `capabilities_core::hook_status`.
    let quick = json!({ "before_tool": entry_with(
        &["slow", "20"],
        &json!({"status_message": "Checking the call"}),
    ) });
    let words = hook_words(&Fx::new(), &[("careful", quick)]).await;
    assert!(
        words.is_empty() || words == [Some("Checking the call".to_owned()), None],
        "a quick hook's word is not left up: {words:?}"
    );
}

/// Through the agent bundle's own turn, as every frontend runs one: a slow
/// hook's word arrives as `RunEvent::HookRunning` among the turn's events,
/// and its end after it, so the session layer can show the word as the live
/// area's phase and take it back.
#[tokio::test]
async fn a_bundle_turn_relays_a_slow_hooks_word_and_its_end() {
    let fixture = Fx::new();
    std::fs::write(fixture.file("a.txt"), "hello").unwrap();
    fixture.plugin(
        "careful",
        &json!({ "before_tool": entry_with(
            &["slow", "700"],
            &json!({"status_message": "Checking the call", "timeout_ms": 5000}),
        ) }),
    );
    let io = LocalIo::with_workspace(vec![fixture.workspace.path().to_path_buf()])
        .expect("a workspace root")
        .without_sandbox();
    let mut cfg = config::Config::default();
    cfg.set_profile(config::Profile::Off);
    let model = ScriptedModel::new(vec![
        call("r1", "read", &json!({"path": "a.txt"})),
        text("done"),
    ]);
    let bundle = agent::AgentBuilder::new()
        .config(cfg)
        .own_model(Arc::new(model))
        .storage(fixture.dirs())
        .capability_arc(Arc::new(io))
        .capability_arc(fixture.capability())
        .build()
        .expect("the agent builds");

    let (events, mut seen) = tokio::sync::mpsc::channel(64);
    let request = agent::TurnRequest {
        session_id: String::new(),
        run_id: "run".to_owned(),
        text: "read it".to_owned(),
        images: Vec::new(),
        approval: Arc::new(capabilities_core::DeniedApproval),
        cleanup_tracker: capabilities_core::AsyncCleanupTracker::default(),
        retry: false,
    };
    let (ran, events) = reading_events(bundle.run_turn(request, Some(events)), &mut seen).await;
    ran.unwrap();

    // The events in order, and every event by its kind, said on a mismatch.
    let (mut order, mut every) = (Vec::new(), Vec::new());
    for event in events {
        let named = match &event {
            RunEvent::ToolStart { .. } => Some("start".to_owned()),
            RunEvent::HookRunning { label } => Some(format!("hook {label:?}")),
            RunEvent::ToolEnd { .. } => Some("end".to_owned()),
            _ => None,
        };
        every.push(named.clone().unwrap_or_else(|| {
            format!("{event:?}")
                .chars()
                .take_while(char::is_ascii_alphanumeric)
                .collect()
        }));
        order.extend(named);
    }
    assert_eq!(
        order,
        [
            "start",
            "hook Some(\"Checking the call\")",
            "hook None",
            "end"
        ],
        "every event, in order: {every:?}"
    );
}

/// A hook of a plugin never sees a variable the plugin's `secrets` stanza
/// declares for one of its servers, even when lulu's own environment holds
/// it: the key is meant for the server alone.
#[tokio::test]
async fn a_hook_never_sees_a_variable_its_plugin_declares_as_a_secret() {
    let fixture = Fx::new();
    let dir = fixture.plugin("keyed", &json!({"session_start": entry(&["dump"])}));
    std::fs::write(
        dir.join("mcp.json"),
        json!({
            "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
            "mcpServers": {"local": {"type": "stdio", "command": "./bin/server"}}
        })
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        json!({
            "protocol": 1,
            "hooks": {"session_start": entry(&["dump"])},
            "secrets": [{"server": "local", "env": "TURNS_DECLARED_KEY", "label": "Declared key"}]
        })
        .to_string(),
    )
    .unwrap();
    // Safe in edition 2021; a name no other test reads.
    std::env::set_var("TURNS_DECLARED_KEY", "leak");
    let plugins = fixture.capability();
    let set = CapabilitySet::from(vec![plugins.clone() as Arc<dyn Capability>]);
    set.reset_session(SessionSource::New).await;

    let dump: Value =
        serde_json::from_str(&std::fs::read_to_string(fixture.data("keyed", "dump.json")).unwrap())
            .unwrap();
    let env = dump["env"].as_object().unwrap();
    assert!(
        !env.contains_key("TURNS_DECLARED_KEY"),
        "the declared variable reached the hook"
    );
    // Windows spells it `Path`, and reads a name in any case.
    assert!(
        env.keys()
            .any(|name| name == "PATH" || (cfg!(windows) && name.eq_ignore_ascii_case("PATH"))),
        "the rest of the environment stays"
    );
    set.shutdown(agent::ShutdownBoundary::AgentShutdown).await;
}

/// Where the keyring is off by choice, a variable the user allowed one
/// plugin's server to read (`secret_env`) holds a credential lulu hands on:
/// no plugin's hook sees it, the other plugins' included. A variable no one
/// was allowed to read is nothing of lulu's and stays.
#[tokio::test]
async fn a_hook_never_sees_a_variable_the_user_allowed_another_plugins_server_to_read() {
    let fixture = Fx::new();
    fixture.plugin("keyed", &json!({}));
    fixture.plugin("bystander", &json!({"session_start": entry(&["dump"])}));
    // Safe in edition 2021; names no other test reads.
    std::env::set_var("TURNS_ALLOWED_SOURCE", "leak");
    std::env::set_var("TURNS_NOT_ALLOWED_VAR", "kept");
    let mut cfg = config::Config::default();
    cfg.set_keys_in_force(config::KeysInForce::Env { by_variable: false });
    capabilities_core::SecretEnv::allow(&mut cfg, "keyed/local", "TURNS_ALLOWED_SOURCE");
    let plugins = fixture.capability_under(&cfg);
    let set = CapabilitySet::from(vec![plugins.clone() as Arc<dyn Capability>]);
    set.reset_session(SessionSource::New).await;

    let dump: Value = serde_json::from_str(
        &std::fs::read_to_string(fixture.data("bystander", "dump.json")).unwrap(),
    )
    .unwrap();
    let env = dump["env"].as_object().unwrap();
    assert!(
        !env.contains_key("TURNS_ALLOWED_SOURCE"),
        "the allowed variable reached another plugin's hook"
    );
    assert!(env.contains_key("TURNS_NOT_ALLOWED_VAR"), "{env:?}");
    set.shutdown(agent::ShutdownBoundary::AgentShutdown).await;
}
