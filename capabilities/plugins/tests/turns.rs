//! Plugin hooks through the real run loop and dispatcher.
//!
//! A scripted model plays the turn, the real `io` and permission capabilities
//! are behind it, and each plugin is a real folder whose hooks run the
//! `test_hook` program. The runs live here, not in the agent's own bad-model
//! suite, because only this crate's tests are handed the path of `test_hook`
//! (`CARGO_BIN_EXE_*` is set for the crate's own integration tests), and the
//! agent must not depend on this crate.
#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "tests: a failed step should fail the test loudly"
)]
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent::{CapabilitySet, RunEnd, RunEvent, RunRequest, Runner};
use capabilities_core::plugin_wire::SessionSource;
use capabilities_core::{
    Capability, CapabilityContext, CapabilityResources, Lifecycle, ToolGates, ToolResultHooks,
    TurnHooks,
};
use capability_io::LocalIo;
use capability_plugins::PluginsCapability;
use config::StorageDirs;
use model::{CompletionRequest, Message, Model, Part, StopReason, StreamEvent, Usage};
use serde_json::{json, Value};
use tempfile::TempDir;

const HOOK: &str = env!("CARGO_BIN_EXE_test_hook");
const SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";

// ---------------------------------------------------------------------------
// The scripted model.
// ---------------------------------------------------------------------------

struct ScriptedModel {
    turns: Mutex<VecDeque<Vec<StreamEvent>>>,
    requests: Arc<Mutex<Vec<CompletionRequest>>>,
}

impl ScriptedModel {
    fn new(turns: Vec<Vec<StreamEvent>>) -> Self {
        Self {
            turns: Mutex::new(turns.into()),
            requests: Arc::default(),
        }
    }
}

#[async_trait::async_trait]
impl Model for ScriptedModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "scripted-mock"
    }

    async fn complete(
        &self,
        _req: CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }

    fn stream(&self, req: CompletionRequest) -> model::BoxStream {
        self.requests.lock().unwrap().push(req);
        let frames = self.turns.lock().unwrap().pop_front().unwrap_or_else(|| {
            vec![StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::EndTurn),
            }]
        });
        Box::pin(futures::stream::iter(frames.into_iter().map(Ok)))
    }
}

fn call(id: &str, name: &str, args: &Value) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ToolCallStart {
            id: id.into(),
            name: name.into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: id.into(),
            fragment: args.to_string(),
        },
        StreamEvent::ToolCallEnd { id: id.into() },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        },
    ]
}

fn text(text: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::TextDelta(text.into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        },
    ]
}

/// Every tool result the model was sent, in order of first appearance.
fn tool_results(requests: &[CompletionRequest]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut results = Vec::new();
    for part in requests
        .iter()
        .flat_map(|request| &request.messages)
        .flat_map(|message| &message.parts)
    {
        if let Part::ToolResult { call_id, content } = part {
            if seen.insert(call_id.clone()) {
                results.push(content.to_string());
            }
        }
    }
    results
}

// ---------------------------------------------------------------------------
// A home with plugins, a workspace, and a run.
// ---------------------------------------------------------------------------

struct Fx {
    home: TempDir,
    workspace: TempDir,
}

/// One hook entry that runs `test_hook` with `behaviour` (and its arguments).
fn entry(behaviour: &[&str]) -> Value {
    let mut command = vec!["./dev.lulu/hook"];
    command.extend(behaviour);
    json!({ "command": command })
}

/// [`entry`] with more fields (`matcher`, `async`, `timeout_ms`).
fn entry_with(behaviour: &[&str], extra: &Value) -> Value {
    let mut value = entry(behaviour);
    value
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    value
}

impl Fx {
    /// Both folders in the target directory, on the file system `test_hook`
    /// is on, so that a plugin's hook can be a link to it ([`Fx::plugin_in`]).
    fn new() -> Self {
        let fx = Self {
            home: TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap(),
            workspace: TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap(),
        };
        std::fs::create_dir(fx.workspace.path().join("docs")).unwrap();
        fx
    }

    fn dirs(&self) -> StorageDirs {
        StorageDirs::at(self.home.path())
    }

    fn file(&self, relative: &str) -> PathBuf {
        self.workspace.path().join(relative)
    }

    /// A global plugin `name` declaring `hooks`, each running `test_hook`.
    fn plugin(&self, name: &str, hooks: &Value) -> PathBuf {
        self.plugin_in(&self.home.path().join("plugins").join(name), name, hooks)
    }

    fn plugin_in(&self, dir: &Path, name: &str, hooks: &Value) -> PathBuf {
        std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            json!({ "$schema": SCHEMA, "name": name }).to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("dev.lulu/hooks.json"),
            json!({ "protocol": 1, "hooks": hooks }).to_string(),
        )
        .unwrap();
        // A link, not a copy: a file this process wrote may still be open for
        // writing in a child another test's thread has forked and not yet
        // exec'd, and running it then fails with "Text file busy". A link
        // opens nothing for writing.
        std::fs::hard_link(HOOK, dir.join("dev.lulu/hook")).unwrap();
        dir.to_path_buf()
    }

    /// What a plugin's hook wrote to its data folder.
    fn data(&self, plugin: &str, file: &str) -> PathBuf {
        self.home
            .path()
            .join("plugins")
            .join("data")
            .join(plugin)
            .join(file)
    }

    /// The lines `record` wrote to `<name>.jsonl`, each the whole request.
    fn recorded(&self, plugin: &str, name: &str) -> Vec<Value> {
        std::fs::read_to_string(self.data(plugin, &format!("{name}.jsonl")))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    /// The plugins capability, scanned.
    fn capability(&self) -> Arc<PluginsCapability> {
        self.capability_under(&config::Config::default())
    }

    /// The plugins capability, scanned, under `cfg`.
    fn capability_under(&self, cfg: &config::Config) -> Arc<PluginsCapability> {
        let cap = PluginsCapability::with_storage(self.dirs()).without_sandbox();
        cap.bind_resources(
            &CapabilityResources::new(None)
                .with_workspace_dirs(vec![self.workspace.path().to_path_buf()]),
        );
        cap.configure(cfg);
        Arc::new(cap)
    }

    /// A context rooted in the workspace, in the permission mode that lets
    /// every tool through to the gates (the plugins are what is tested).
    fn context(&self) -> CapabilityContext {
        let mut ctx = CapabilityContext::detached();
        ctx.session.id = Arc::from("turns");
        ctx.session.workspace_dirs = Arc::from([self.workspace.path().to_path_buf()]);
        ctx.session.state.set_live_setting(
            capability_permission::MODE_SETTING,
            capability_permission::Mode::Bypass.as_str(),
        );
        ctx
    }

    /// The real tools, the permission gate, then `plugins` last: the order
    /// `lulu` registers them in.
    fn runner(
        &self,
        model: ScriptedModel,
        before_plugins: Vec<Arc<dyn Capability>>,
        plugins: &Arc<PluginsCapability>,
    ) -> Arc<Runner<CapabilityContext, String>> {
        let io = LocalIo::with_workspace(vec![self.workspace.path().to_path_buf()])
            .expect("a workspace root")
            .without_sandbox();
        let mut builder = Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_iterations(60);
        for tool in io.tools() {
            builder = builder.tool(tool);
        }
        let mut capabilities: Vec<Arc<dyn Capability>> = vec![Arc::new(io)];
        capabilities.extend(before_plugins);
        capabilities.push(Arc::new(
            capability_permission::PermissionCapability::default(),
        ));
        capabilities.push(plugins.clone());
        Arc::new(
            builder
                .capabilities(capabilities)
                .build()
                .expect("the agent has a model"),
        )
    }
}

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
    fx.runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("write it").events(events))
        .await
        .unwrap();

    // The frontend was shown the model's call on its start, then the
    // arguments that ran, named by them, before the call ended.
    let mut shown = Vec::new();
    while let Ok(event) = seen.try_recv() {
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

// ---------------------------------------------------------------------------
// before_request, after_tool, before_finish, before_turn
// ---------------------------------------------------------------------------

fn system_text(request: &CompletionRequest) -> String {
    let first: &Message = request.messages.first().unwrap();
    first.text_content()
}

#[tokio::test]
async fn a_plugins_system_context_follows_the_workspace_contexts() {
    let fx = Fx::new();
    fx.plugin(
        "context",
        &json!({ "before_request": entry(&["system_context", "PLUGIN-CONTEXT-MARK"]) }),
    );
    let model = ScriptedModel::new(vec![text("done")]);
    let requests = model.requests.clone();

    fx.runner(
        model,
        vec![capability_workspace_context::register()],
        &fx.capability(),
    )
    .run_request(fx.context(), RunRequest::prompt("hello"))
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
    let fx = Fx::new();
    fx.plugin(
        "no-bash",
        &json!({ "before_request": entry(&["drop_tool", "bash"]) }),
    );
    let model = ScriptedModel::new(vec![text("done")]);
    let requests = model.requests.clone();

    fx.runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("hello"))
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
    let fx = Fx::new();
    std::fs::write(fx.file("notes.md"), "alpha\n").unwrap();
    fx.plugin(
        "a-first",
        &json!({ "after_tool": entry(&["append_result", "[A]"]) }),
    );
    fx.plugin(
        "b-second",
        &json!({ "after_tool": entry(&["append_result", "[B]"]) }),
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

    // The second hook appends to the result it was told, so `[A][B]` means it
    // was told the first one's edit.
    let results = tool_results(&requests.lock().unwrap());
    assert!(results[0].contains("[A][B]"), "{}", results[0]);
}

#[tokio::test]
async fn a_before_finish_retry_stops_at_the_run_loops_budget() {
    let fx = Fx::new();
    fx.plugin(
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

    let result = fx
        .runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("go"))
        .await
        .unwrap();

    // The loop's budget is three retries: the fourth answer ends the turn
    // though the plugin would send it back again.
    assert_eq!(requests.lock().unwrap().len(), 4);
    assert_eq!(result.end, RunEnd::Output("d".into()));
}

#[tokio::test]
async fn a_before_turn_abort_ends_the_turn() {
    let fx = Fx::new();
    fx.plugin(
        "stopper",
        &json!({ "before_turn": entry(&["abort", "not today"]) }),
    );
    let model = ScriptedModel::new(vec![text("never")]);
    let requests = model.requests.clone();

    let result = fx
        .runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("go"))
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
    let fx = Fx::new();
    // Writes its pid to PLUGIN_DATA/slow.pid and sleeps two minutes.
    fx.plugin(
        "slow",
        &json!({ "after_turn": entry_with(&["sleep", "slow"], &json!({"async": true})) }),
    );
    let plugins = fx.capability();
    let model = ScriptedModel::new(vec![text("one"), text("two")]);
    let runner = fx.runner(model, vec![], &plugins);

    let started = Instant::now();
    let result = runner
        .run_request(fx.context(), RunRequest::prompt("go"))
        .await
        .unwrap();
    assert_eq!(result.end, RunEnd::Output("one".into()));
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the turn waited for a hook that sleeps for two minutes"
    );

    let pid_file = fx.data("slow", "slow.pid");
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
        .run_request(fx.context(), RunRequest::prompt("again"))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!pid_file.exists(), "an async hook started after shutdown");
}

#[tokio::test]
async fn a_synchronous_after_turn_hook_runs_once_per_turn() {
    let fx = Fx::new();
    fx.plugin(
        "watch",
        &json!({ "after_turn": entry(&["record", "after_turn"]) }),
    );
    let model = ScriptedModel::new(vec![text("one")]);

    fx.runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("go"))
        .await
        .unwrap();

    let seen = fx.recorded("watch", "after_turn");
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert_eq!(seen[0]["method"], "hook/after_turn");
    assert_eq!(seen[0]["params"]["session_id"], "turns");
}

#[tokio::test]
async fn session_start_sees_its_source_and_session_end_its_reason() {
    let fx = Fx::new();
    fx.plugin(
        "watch",
        &json!({
            "session_start": entry(&["record", "start"]),
            "session_end": entry(&["record", "end"]),
        }),
    );
    let plugins = fx.capability();
    let set = CapabilitySet::from(vec![plugins.clone() as Arc<dyn Capability>]);

    set.reset_session(SessionSource::New).await;
    set.reset_session(SessionSource::Resume).await;
    set.shutdown(agent::ShutdownBoundary::BundleRebuild).await;
    // A second shutdown (the process's own, after a rebuild's) is not a
    // second session end.
    set.shutdown(agent::ShutdownBoundary::AgentShutdown).await;

    let starts = fx.recorded("watch", "start");
    let sources: Vec<&Value> = starts
        .iter()
        .map(|line| &line["params"]["source"])
        .collect();
    assert_eq!(sources, ["new", "resume"]);
    assert_eq!(
        starts[1]["params"]["cwd"],
        fx.workspace.path().to_string_lossy().as_ref()
    );
    let ends = fx.recorded("watch", "end");
    assert_eq!(ends.len(), 1, "{ends:?}");
    assert_eq!(ends[0]["params"]["reason"], "bundle rebuild");
}

/// A capability shut down and configured again (a shared one a rebuild
/// retired, switched off and on again) opens again: its plugins start a
/// session before its next turn, and end it at the next shutdown.
#[tokio::test]
async fn a_capability_configured_after_its_shutdown_opens_again() {
    let fx = Fx::new();
    fx.plugin(
        "watch",
        &json!({
            "session_start": entry(&["record", "start"]),
            "session_end": entry(&["record", "end"]),
        }),
    );
    let plugins = fx.capability();
    let set = CapabilitySet::from(vec![plugins.clone() as Arc<dyn Capability>]);
    set.reset_session(SessionSource::New).await;
    set.shutdown(agent::ShutdownBoundary::BundleRebuild).await;

    plugins.configure(&config::Config::default());
    let model = ScriptedModel::new(vec![text("one")]);
    fx.runner(model, vec![], &plugins)
        .run_request(fx.context(), RunRequest::prompt("go"))
        .await
        .unwrap();
    set.shutdown(agent::ShutdownBoundary::AgentShutdown).await;

    assert_eq!(fx.recorded("watch", "start").len(), 2, "started again");
    let ends = fx.recorded("watch", "end");
    let reasons: Vec<&Value> = ends.iter().map(|line| &line["params"]["reason"]).collect();
    assert_eq!(reasons, ["bundle rebuild", "agent shutdown"]);
}

#[tokio::test]
async fn an_async_session_end_is_waited_for_up_to_its_timeout_and_then_killed() {
    // One that ends on its own is waited for: what it does lands before
    // shutdown returns, though its reply is never read.
    let fx = Fx::new();
    fx.plugin(
        "tidy",
        &json!({ "session_end": entry_with(&["pause_record", "end", "400"], &json!({"async": true, "timeout_ms": 5000})) }),
    );
    let set = CapabilitySet::from(vec![fx.capability() as Arc<dyn Capability>]);
    set.shutdown(agent::ShutdownBoundary::AgentShutdown).await;
    let ends = fx.recorded("tidy", "end");
    assert_eq!(ends.len(), 1, "shutdown returned before the hook ended");
    assert_eq!(ends[0]["params"]["reason"], "agent shutdown");

    // One that never ends is killed at its timeout, with what it started,
    // and shutdown returns then: nothing outlives lulu. The timeout is one
    // the test runs past, long enough that the hook's first act (its pid
    // file) is done by then; the limits the test stays inside are far
    // shorter than the two minutes the hook would sleep.
    let fx = Fx::new();
    fx.plugin(
        "stuck",
        &json!({ "session_end": entry_with(&["sleep", "end"], &json!({"async": true, "timeout_ms": 5000})) }),
    );
    let set = CapabilitySet::from(vec![fx.capability() as Arc<dyn Capability>]);
    let started = Instant::now();
    set.shutdown(agent::ShutdownBoundary::AgentShutdown).await;
    assert!(
        started.elapsed() < Duration::from_secs(30),
        "shutdown waited past the hook's timeout: {:?}",
        started.elapsed()
    );
    let pid_file = fx.data("stuck", "end.pid");
    assert!(pid_file.exists(), "the hook never ran");
    let pid = pid_of(&pid_file);
    let waited = Instant::now();
    while alive(pid) {
        assert!(
            waited.elapsed() < Duration::from_secs(30),
            "{pid} outlived the shutdown"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn after_finish_plugins_tidy_the_answer_in_folder_order() {
    let fx = Fx::new();
    fx.plugin(
        "a-first",
        &json!({ "after_finish": entry(&["append_answer", " [A]"]) }),
    );
    fx.plugin(
        "b-second",
        &json!({ "after_finish": entry(&["append_answer", " [B]"]) }),
    );
    let model = ScriptedModel::new(vec![text("done")]);

    let result = fx
        .runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("go"))
        .await
        .unwrap();

    assert_eq!(result.end, RunEnd::Output("done [A] [B]".into()));
}

#[tokio::test]
async fn a_failed_edit_hook_changes_nothing_and_a_failed_before_turn_aborts() {
    let fx = Fx::new();
    std::fs::write(fx.file("notes.md"), "alpha\n").unwrap();
    let broken = entry(&["exit3"]);
    fx.plugin(
        "broken",
        &json!({
            "before_request": broken,
            "after_tool": broken,
            "before_finish": broken,
            "after_finish": broken,
            "after_turn": broken,
        }),
    );
    let model = ScriptedModel::new(vec![
        call("r1", "read", &json!({"path": "notes.md"})),
        text("done"),
    ]);
    let requests = model.requests.clone();

    let result = fx
        .runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("read it"))
        .await
        .unwrap();

    // The no-op for an edit, `Accept` for `before_finish`.
    assert_eq!(result.end, RunEnd::Output("done".into()));
    assert!(tool_results(&requests.lock().unwrap())[0].contains("alpha"));

    let fx = Fx::new();
    fx.plugin("broken", &json!({ "before_turn": entry(&["exit3"]) }));
    let model = ScriptedModel::new(vec![text("never")]);
    let Err(error) = fx
        .runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("go"))
        .await
    else {
        panic!("a failed before_turn must end the turn");
    };
    assert!(
        error
            .to_string()
            .contains("broken plugin's before_turn hook failed"),
        "{error}"
    );
}

#[tokio::test]
async fn the_egress_gate_denies_and_cannot_rewrite() {
    // A deny.
    let fx = Fx::new();
    std::fs::write(fx.file("notes.md"), "alpha\n").unwrap();
    fx.plugin(
        "egress-deny",
        &json!({ "before_tool_egress": entry(&["deny_tool", "read"]) }),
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
        results[0].contains("read is refused by the test plugin"),
        "{}",
        results[0]
    );
    assert!(!results[0].contains("alpha"));

    // `updated_args` is not a field of an egress reply: it fails the hook,
    // and a failed gate denies. The call is `write`, which `rewrite_path`
    // answers with `updated_args`.
    let fx = Fx::new();
    fx.plugin(
        "egress-rewrite",
        &json!({ "before_tool_egress": entry(&["rewrite_path", "docs/x.txt"]) }),
    );
    let model = ScriptedModel::new(vec![
        call("w1", "write", &json!({"path": "a.txt", "content": "x"})),
        text("done"),
    ]);
    let requests = model.requests.clone();
    fx.runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("write it"))
        .await
        .unwrap();
    let results = tool_results(&requests.lock().unwrap());
    assert!(
        results[0].contains("egress-rewrite plugin's before_tool_egress gate failed"),
        "{}",
        results[0]
    );
    assert!(!fx.file("a.txt").exists() && !fx.file("docs/x.txt").exists());
}

// ---------------------------------------------------------------------------
// What a plugin may say to the model, and a plugin that changes under trust
// ---------------------------------------------------------------------------

/// A plugin's reason reaches the model as plain words of a bounded length:
/// no control character, and no more than 500 of them (and an ellipsis).
#[tokio::test]
async fn a_plugins_reason_is_cleaned_and_cut_before_the_model_sees_it() {
    // A gate's deny.
    let fx = Fx::new();
    fx.plugin("noisy", &json!({ "before_tool": entry(&["deny_noisy"]) }));
    let model = ScriptedModel::new(vec![
        call("b1", "bash", &json!({"command": "true"})),
        text("ok"),
    ]);
    let requests = model.requests.clone();
    fx.runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("go"))
        .await
        .unwrap();
    let results = tool_results(&requests.lock().unwrap());
    let seen = &results[0];
    assert!(seen.contains("line one line two"), "{seen}");
    assert!(
        !seen.chars().any(|c| c.is_control() && c != '\n'),
        "no control character: {seen:?}"
    );
    assert!(seen.chars().count() < 600, "cut: {}", seen.chars().count());
    assert!(seen.contains('…'), "the cut is shown: {seen}");

    // A before_turn abort: its reason is the error's text.
    let fx = Fx::new();
    fx.plugin(
        "stopper",
        &json!({ "before_turn": entry(&["abort", "not\ntoday\u{1b}[0m"]) }),
    );
    let Err(error) = fx
        .runner(ScriptedModel::new(vec![]), vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("go"))
        .await
    else {
        panic!("the turn must not run");
    };
    let error = error.to_string();
    assert!(error.contains("plugin stopper: not today[0m"), "{error:?}");
    assert!(
        !error.contains('\u{1b}') && !error.contains("not\ntoday"),
        "{error:?}"
    );

    // A before_finish retry: its feedback is sent to the model.
    let fx = Fx::new();
    fx.plugin(
        "picky",
        &json!({ "before_finish": entry(&["retry", "say\nmore\u{7}"]) }),
    );
    let model = ScriptedModel::new(vec![text("a"), text("b"), text("c"), text("d")]);
    let requests = model.requests.clone();
    fx.runner(model, vec![], &fx.capability())
        .run_request(fx.context(), RunRequest::prompt("go"))
        .await
        .unwrap();
    let feedback: Vec<String> = requests
        .lock()
        .unwrap()
        .iter()
        .flat_map(|request| &request.messages)
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::Text { content: text } if text.contains("say more") => Some(text.to_string()),
            _ => None,
        })
        .collect();
    assert!(!feedback.is_empty(), "the feedback reached the model");
    assert!(
        feedback.iter().all(|text| !text.contains('\u{7}')),
        "{feedback:?}"
    );
}

/// A capability a rebuild created after the session began was never told it:
/// its plugins' `session_start` runs once, before their first turn, and not
/// again when a boundary reached it first.
#[tokio::test]
async fn a_capability_created_after_the_boundary_starts_the_session_at_its_first_turn() {
    let fx = Fx::new();
    fx.plugin(
        "watch",
        &json!({ "session_start": entry(&["record", "start"]) }),
    );

    // Created by a rebuild: no boundary reached it.
    let late = fx.capability();
    late.before_turn(&fx.context()).await.unwrap();
    late.before_turn(&fx.context()).await.unwrap();
    let starts = fx.recorded("watch", "start");
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert_eq!(starts[0]["params"]["source"], "new");

    // One a boundary reached already starts nothing more at its first turn.
    let fx = Fx::new();
    fx.plugin(
        "watch",
        &json!({ "session_start": entry(&["record", "start"]) }),
    );
    let early = fx.capability();
    early.reset_session(SessionSource::Resume).await;
    early.before_turn(&fx.context()).await.unwrap();
    let starts = fx.recorded("watch", "start");
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert_eq!(starts[0]["params"]["source"], "resume");
}

/// A trusted project plugin whose folder changes between two turns stops
/// running as trusted from the next turn: no hook runs, its gate is gone as an
/// untrusted plugin's is, and its rows say untrusted, with no rebuild. The
/// folder is looked at once a turn, so a change mid-turn counts from the next
/// turn, and a touch is not a change.
#[tokio::test]
async fn a_trusted_plugin_changed_between_turns_stops_running_at_the_next_turn() {
    use capability_plugins::{content_hash, PluginState, PluginsConfigExt as _};
    let fx = Fx::new();
    let dir = fx.plugin_in(
        &fx.workspace.path().join(".lulu/plugins/proj"),
        "proj",
        &json!({ "before_tool": entry(&["record", "gate"]) }),
    );
    let mut cfg = config::Config::default();
    cfg.set_plugin_trust_pin(
        format!("{}:proj", fx.workspace.path().display()),
        content_hash(&dir).unwrap(),
    );
    let plugins = PluginsCapability::with_storage(fx.dirs()).without_sandbox();
    plugins.bind_resources(
        &CapabilityResources::new(None)
            .with_workspace_dirs(vec![fx.workspace.path().to_path_buf()]),
    );
    plugins.configure(&cfg);
    let ctx = fx.context();
    let ask = || async {
        plugins
            .before_tool(&ctx, "bash", false, &mut json!({"command": "true"}))
            .await
    };
    let gates = || fx.recorded("proj", "gate").len();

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
async fn hook_words(fx: &Fx, plugins: &[(&str, Value)]) -> Vec<Option<String>> {
    for (name, hooks) in plugins {
        fx.plugin(name, hooks);
    }
    let model = ScriptedModel::new(vec![
        call("b1", "bash", &json!({"command": "true"})),
        text("done"),
    ]);
    let (status, mut words) = capabilities_core::HookStatus::channel();
    let mut ctx = fx.context();
    ctx.run.hook_status = Some(status);
    fx.runner(model, vec![], &fx.capability())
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
    let fx = Fx::new();
    std::fs::write(fx.file("a.txt"), "hello").unwrap();
    fx.plugin(
        "careful",
        &json!({ "before_tool": entry_with(
            &["slow", "700"],
            &json!({"status_message": "Checking the call", "timeout_ms": 5000}),
        ) }),
    );
    let io = LocalIo::with_workspace(vec![fx.workspace.path().to_path_buf()])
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
        .model_impl(Arc::new(model))
        .storage(fx.dirs())
        .capability_arc(Arc::new(io))
        .capability_arc(fx.capability())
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
    bundle.run_turn(request, Some(events)).await.unwrap();

    // The events in order, and every event by its kind, said on a mismatch.
    let (mut order, mut every) = (Vec::new(), Vec::new());
    while let Ok(event) = seen.try_recv() {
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
    let fx = Fx::new();
    let dir = fx.plugin("keyed", &json!({"session_start": entry(&["dump"])}));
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
    let plugins = fx.capability();
    let set = CapabilitySet::from(vec![plugins.clone() as Arc<dyn Capability>]);
    set.reset_session(SessionSource::New).await;

    let dump: Value =
        serde_json::from_str(&std::fs::read_to_string(fx.data("keyed", "dump.json")).unwrap())
            .unwrap();
    let env = dump["env"].as_object().unwrap();
    assert!(
        !env.contains_key("TURNS_DECLARED_KEY"),
        "the declared variable reached the hook"
    );
    assert!(
        env.contains_key("PATH"),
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
    let fx = Fx::new();
    fx.plugin("keyed", &json!({}));
    fx.plugin("bystander", &json!({"session_start": entry(&["dump"])}));
    // Safe in edition 2021; names no other test reads.
    std::env::set_var("TURNS_ALLOWED_SOURCE", "leak");
    std::env::set_var("TURNS_NOT_ALLOWED_VAR", "kept");
    let mut cfg = config::Config::default();
    cfg.set_keys_in_force(config::KeysInForce::Env { by_variable: false });
    capabilities_core::SecretEnv::allow(&mut cfg, "keyed/local", "TURNS_ALLOWED_SOURCE");
    let plugins = fx.capability_under(&cfg);
    let set = CapabilitySet::from(vec![plugins.clone() as Arc<dyn Capability>]);
    set.reset_session(SessionSource::New).await;

    let dump: Value =
        serde_json::from_str(&std::fs::read_to_string(fx.data("bystander", "dump.json")).unwrap())
            .unwrap();
    let env = dump["env"].as_object().unwrap();
    assert!(
        !env.contains_key("TURNS_ALLOWED_SOURCE"),
        "the allowed variable reached another plugin's hook"
    );
    assert!(env.contains_key("TURNS_NOT_ALLOWED_VAR"), "{env:?}");
    set.shutdown(agent::ShutdownBoundary::AgentShutdown).await;
}
