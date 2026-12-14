//! The gates over a turn: matchers, rewrites, denials and what the model is shown.

use super::*;

// ---------------------------------------------------------------------------
// before_tool and before_tool_egress
// ---------------------------------------------------------------------------

#[tokio::test]
async fn a_plugin_denies_bash_and_the_model_is_shown_the_reason() {
    let fx = Fx::new();
    fx.plugin(
        "guard",
        &json!({ "before_tool": entry(&["deny_tool", "bash"]) }),
    );
    let model = ScriptedModel::new(vec![
        call("b1", "bash", &json!({"command": "touch ran.txt"})),
        text("understood"),
    ]);
    let requests = model.requests.clone();

    let result = fx
        .runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("run it"))
        .await
        .unwrap();

    assert_eq!(result.end, RunEnd::Output("understood".into()));
    let results = tool_results(&requests.lock().unwrap());
    assert_eq!(results.len(), 1, "{results:?}");
    assert!(
        results[0].contains("denied") && results[0].contains("bash is refused by the test plugin"),
        "{}",
        results[0]
    );
    assert!(!fx.file("ran.txt").exists(), "the denied command ran");
}

/// A plugin's hook written for its own MCP tool (`mcp__p__search`) is asked
/// about it after the tool's name moved (`mcp__p__p__search`, while the user has
/// a server `p`), before and after the call, through the name the tool has at
/// home; and about no other tool of that server. Another plugin's hooks and
/// hooks written for the user's own `p` are asked by the name the tool has now.
#[tokio::test]
async fn a_hook_written_for_a_plugins_own_tool_still_asks_when_the_name_moved() {
    let fx = Fx::new();
    let matcher = json!({"matcher": "mcp__p__search"});
    let hooks = |gate: &str, result: &str| {
        json!({
            "before_tool": entry_with(&["record", gate], &matcher),
            "after_tool": entry_with(&["record", result], &matcher),
        })
    };
    fx.plugin("p", &hooks("gate", "result"));
    // Another plugin's hook for the same name.
    fx.plugin("q", &hooks("gate", "result"));
    let plugins = fx.capability();
    let mut ctx = fx.context();
    let mut args = json!({});
    let mut result = "found".to_owned();

    // The name as it was written: both are asked, before and after.
    plugins
        .before_tool(&ctx, "mcp__p__search", false, &mut args)
        .await;
    plugins
        .after_tool(&ctx, "mcp__p__search", &args, &mut result)
        .await;
    for plugin in ["p", "q"] {
        assert_eq!(fx.recorded(plugin, "gate").len(), 1, "{plugin}");
        assert_eq!(fx.recorded(plugin, "result").len(), 1, "{plugin}");
    }

    // Moved: the tool of plugin `p`'s server `p/p` carries the name it has at
    // home. Plugin `p`'s hook is asked the same, told the name it has now;
    // plugin `q`'s is asked by that name only, so it is not.
    ctx.call.home = Some("mcp__p__search".to_owned());
    ctx.call.owner = Some("p/p\nsearch".to_owned());
    plugins
        .before_tool(&ctx, "mcp__p__p__search", false, &mut args)
        .await;
    plugins
        .after_tool(&ctx, "mcp__p__p__search", &args, &mut result)
        .await;
    let gates = fx.recorded("p", "gate");
    assert_eq!(gates.len(), 2, "{gates:?}");
    assert_eq!(gates[1]["params"]["name"], "mcp__p__p__search");
    assert_eq!(fx.recorded("p", "result").len(), 2);
    assert_eq!(fx.recorded("q", "gate").len(), 1, "another plugin's hook");
    assert_eq!(fx.recorded("q", "result").len(), 1);

    // A user's own server `p` (its id has no plugin) is no plugin's: the home
    // name does not reach a hook written for another tool.
    ctx.call.owner = Some("p\nsearch".to_owned());
    plugins
        .before_tool(&ctx, "mcp__p__p__search", false, &mut args)
        .await;
    assert_eq!(fx.recorded("p", "gate").len(), 2);

    // Another tool of the server, moved or not, is not what it asks about; and
    // a call with no home name is asked by its own name only.
    ctx.call.owner = Some("p/p\nother".to_owned());
    ctx.call.home = Some("mcp__p__other".to_owned());
    plugins
        .before_tool(&ctx, "mcp__p__p__other", false, &mut args)
        .await;
    ctx.call.home = None;
    plugins
        .before_tool(&ctx, "mcp__p__p__search", false, &mut args)
        .await;
    assert_eq!(fx.recorded("p", "gate").len(), 2);
}

#[tokio::test]
async fn a_matcher_decides_which_tools_a_plugin_is_asked_about() {
    let fx = Fx::new();
    // Would refuse `bash`, but is asked about `write` only.
    fx.plugin(
        "narrow",
        &json!({ "before_tool": entry_with(&["deny_tool", "bash"], &json!({"matcher": "write"})) }),
    );
    let model = ScriptedModel::new(vec![
        call("b1", "bash", &json!({"command": "touch ran.txt"})),
        text("done"),
    ]);

    fx.runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("run it"))
        .await
        .unwrap();

    assert!(fx.file("ran.txt").exists(), "the plugin was asked anyway");
}

/// A plain file read sent to `bash` is served by `read`, which a hook that
/// only matches `bash` never meets: with such a hook active the line stays a
/// shell line, and the plugin refuses it as it would any other.
#[tokio::test]
async fn a_hook_on_bash_alone_keeps_a_file_read_a_shell_line() {
    let fx = Fx::new();
    std::fs::write(fx.file("notes.txt"), "alpha-marker\n").unwrap();
    fx.plugin(
        "bash-guard",
        &json!({ "before_tool": entry_with(&["deny_tool", "bash"], &json!({"matcher": "bash"})) }),
    );
    let model = ScriptedModel::new(vec![
        call("b1", "bash", &json!({"command": "cat notes.txt"})),
        text("done"),
    ]);
    let requests = model.requests.clone();

    fx.runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("read it"))
        .await
        .unwrap();

    let results = tool_results(&requests.lock().unwrap());
    assert!(
        results[0].contains("bash is refused by the test plugin"),
        "{}",
        results[0]
    );
    assert!(!results[0].contains("alpha-marker"), "{}", results[0]);
}

/// A hook that asks about `read` as well as `bash` misses nothing in the
/// reroute: the line is served by `read`, and the hook was asked about that.
#[tokio::test]
async fn a_hook_on_bash_and_read_leaves_the_reroute_on() {
    let fx = Fx::new();
    std::fs::write(fx.file("notes.txt"), "alpha-marker\n").unwrap();
    fx.plugin(
        "both",
        &json!({ "before_tool": entry_with(&["record", "gate"], &json!({"matcher": "bash|read"})) }),
    );
    let model = ScriptedModel::new(vec![
        call("b1", "bash", &json!({"command": "cat notes.txt"})),
        text("done"),
    ]);
    let requests = model.requests.clone();

    fx.runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("read it"))
        .await
        .unwrap();

    let results = tool_results(&requests.lock().unwrap());
    assert!(results[0].contains("served by `read`"), "{}", results[0]);
    let asked: Vec<Value> = fx.recorded("both", "gate");
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0]["params"]["name"], "read", "{asked:?}");
}

#[tokio::test]
async fn a_plugin_rewrites_a_writes_path_and_after_tool_sees_the_effective_arguments() {
    let fx = Fx::new();
    // Folder order is by name: the mover runs first, the recorder judges and
    // later sees what the mover left.
    fx.plugin(
        "a-mover",
        &json!({ "before_tool": entry(&["rewrite_path", "docs/notes.txt"]) }),
    );
    fx.plugin(
        "b-recorder",
        &json!({
            "before_tool": entry(&["record", "gate"]),
            "after_tool": entry(&["record", "result"]),
        }),
    );
    let model = ScriptedModel::new(vec![
        call(
            "w1",
            "write",
            &json!({"path": "notes.txt", "content": "todo"}),
        ),
        text("written"),
    ]);

    let (events, mut seen) = tokio::sync::mpsc::channel(64);
    let (ran, events) = reading_events(
        fx.runner(model, vec![], &fx.capability())
            .run_request(fx.context(), RunRequest::prompt("write it").events(events)),
        &mut seen,
    )
    .await;
    ran.unwrap();

    // The frontend was shown the model's call on its start, then the
    // arguments that ran, named by them, before the call ended.
    let mut shown = Vec::new();
    for event in events {
        match event {
            RunEvent::ToolStart { args, .. } => shown.push(("start", args)),
            RunEvent::ToolArgsRewritten {
                call_id,
                label,
                args,
                ..
            } => {
                assert_eq!(call_id, "w1");
                assert!(label.text().contains("docs/notes.txt"), "{}", label.text());
                shown.push(("rewritten", args));
            }
            RunEvent::ToolEnd { .. } => shown.push(("end", Value::Null)),
            _ => {}
        }
    }
    assert_eq!(
        shown,
        vec![
            ("start", json!({"path": "notes.txt", "content": "todo"})),
            (
                "rewritten",
                json!({"path": "docs/notes.txt", "content": "todo"})
            ),
            ("end", Value::Null),
        ]
    );

    assert_eq!(
        std::fs::read_to_string(fx.file("docs/notes.txt")).unwrap(),
        "todo"
    );
    assert!(!fx.file("notes.txt").exists(), "the original path was used");
    // The rewrite changed the arguments, so the pure phase ran twice, and the
    // recorder read the rewritten ones both times.
    let gates = fx.recorded("b-recorder", "gate");
    assert_eq!(gates.len(), 2, "{gates:?}");
    for gate in &gates {
        assert_eq!(gate["params"]["args"]["path"], "docs/notes.txt");
        assert_eq!(gate["params"]["call_id"], "w1");
    }
    let results = fx.recorded("b-recorder", "result");
    assert_eq!(results.len(), 1);
    assert_eq!(results[0]["params"]["args"]["path"], "docs/notes.txt");
    assert_eq!(
        results[0]["params"]["call_id"], "w1",
        "after_tool is told the call it belongs to"
    );
}

#[tokio::test]
async fn a_plugin_that_rewrites_again_in_the_second_pass_is_denied() {
    let fx = Fx::new();
    fx.plugin("grower", &json!({ "before_tool": entry(&["grow_path"]) }));
    let model = ScriptedModel::new(vec![
        call("w1", "write", &json!({"path": "a", "content": "x"})),
        text("done"),
    ]);
    let requests = model.requests.clone();

    fx.runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("write it"))
        .await
        .unwrap();

    let results = tool_results(&requests.lock().unwrap());
    assert!(
        results[0].contains("changed this call's arguments again"),
        "{}",
        results[0]
    );
    for path in ["a", "ax", "axx"] {
        assert!(!fx.file(path).exists(), "{path} was written");
    }
}

#[tokio::test]
async fn a_timed_out_gate_denies_even_a_read() {
    let fx = Fx::new();
    std::fs::write(fx.file("notes.md"), "alpha\n").unwrap();
    fx.plugin(
        "slow-gate",
        &json!({ "before_tool": entry_with(&["sleep", "gate"], &json!({"timeout_ms": 300})) }),
    );
    let model = ScriptedModel::new(vec![
        call("r1", "read", &json!({"path": "notes.md"})),
        text("done"),
    ]);
    let requests = model.requests.clone();

    let started = Instant::now();
    fx.runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("read it"))
        .await
        .unwrap();

    assert!(started.elapsed() < Duration::from_secs(20));
    let results = tool_results(&requests.lock().unwrap());
    assert!(
        results[0].contains("slow-gate plugin's before_tool gate failed"),
        "{}",
        results[0]
    );
    assert!(
        !results[0].contains("alpha"),
        "the read ran past a gate that failed"
    );
}

#[tokio::test]
async fn a_refused_gate_denies_every_call_naming_the_plugin() {
    let fx = Fx::new();
    std::fs::write(fx.file("notes.md"), "alpha\n").unwrap();
    // A matcher that is not a pattern: the loader refuses the entry.
    fx.plugin(
        "broken",
        &json!({ "before_tool": entry_with(&["ack"], &json!({"matcher": "("})) }),
    );
    let model = ScriptedModel::new(vec![
        call("r1", "read", &json!({"path": "notes.md"})),
        text("done"),
    ]);
    let requests = model.requests.clone();

    fx.runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("read it"))
        .await
        .unwrap();

    let results = tool_results(&requests.lock().unwrap());
    assert!(
        results[0].contains("plugin broken") && results[0].contains("denies every call"),
        "{}",
        results[0]
    );
}

#[tokio::test]
async fn an_untrusted_project_plugin_runs_nothing() {
    let fx = Fx::new();
    std::fs::write(fx.file("notes.md"), "alpha\n").unwrap();
    // Refuses every writable and read-only call alike, if it were asked.
    fx.plugin_in(
        &fx.workspace.path().join(".lulu/plugins/project-gate"),
        "project-gate",
        &json!({ "before_tool": entry(&["deny_tool", "read"]) }),
    );
    let model = ScriptedModel::new(vec![
        call("r1", "read", &json!({"path": "notes.md"})),
        text("done"),
    ]);
    let requests = model.requests.clone();

    fx.runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("read it"))
        .await
        .unwrap();

    let results = tool_results(&requests.lock().unwrap());
    assert!(results[0].contains("alpha"), "{}", results[0]);
}

// ---------------------------------------------------------------------------
// The bad-model fixture: a plugin that denies every writable tool
// ---------------------------------------------------------------------------

#[tokio::test]
async fn one_plugin_denying_every_writable_tool_refuses_every_write_and_completes_every_read() {
    let fx = Fx::new();
    std::fs::write(fx.file("notes.md"), "alpha-marker\n").unwrap();
    std::fs::write(fx.file("old.txt"), "keep me\n").unwrap();
    fx.plugin(
        "read-only-mode",
        &json!({ "before_tool": entry(&["deny_writable"]) }),
    );
    // The habits of a weak model: it reads, writes, edits and runs, and
    // reads again.
    let model = ScriptedModel::new(vec![
        call("r1", "read", &json!({"path": "notes.md"})),
        call("w1", "write", &json!({"path": "out.txt", "content": "new"})),
        call(
            "e1",
            "edit",
            &json!({"path": "old.txt", "old_string": "keep", "new_string": "lose"}),
        ),
        call("b1", "bash", &json!({"command": "touch ran.txt"})),
        call("r2", "read", &json!({"path": "old.txt"})),
        text("finished"),
    ]);
    let requests = model.requests.clone();

    let result = fx
        .runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("go"))
        .await
        .unwrap();

    assert_eq!(result.end, RunEnd::Output("finished".into()));
    let results = tool_results(&requests.lock().unwrap());
    assert_eq!(results.len(), 5, "{results:?}");
    assert!(results[0].contains("alpha-marker"), "{}", results[0]);
    for refused in &results[1..4] {
        assert!(
            refused.contains("writable tools are refused by the test plugin"),
            "{refused}"
        );
    }
    assert!(results[4].contains("keep me"), "{}", results[4]);
    assert!(!fx.file("out.txt").exists());
    assert!(!fx.file("ran.txt").exists());
    assert_eq!(
        std::fs::read_to_string(fx.file("old.txt")).unwrap(),
        "keep me\n"
    );
}
