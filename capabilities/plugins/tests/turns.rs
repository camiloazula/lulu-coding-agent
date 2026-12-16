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

#[path = "turns/finish.rs"]
mod finish;
#[path = "turns/gates.rs"]
mod gates;
#[path = "turns/hook_points.rs"]
mod hook_points;
#[path = "turns/trust.rs"]
mod trust;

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

    fn stream(&self, request: CompletionRequest) -> model::BoxStream {
        self.requests.lock().unwrap().push(request);
        let frames = self.turns.lock().unwrap().pop_front().unwrap_or_else(|| {
            vec![StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::EndTurn),
            }]
        });
        Box::pin(futures::stream::iter(frames.into_iter().map(Ok)))
    }
}

/// `run`, with the events it sends to `rx` read while it goes, as a caller
/// must (the loop waits for room in the caller's channel, so a test that read
/// only after the run returned would hold a run that sends more than the
/// channel holds): what the run gave, and every event it sent, in order.
async fn reading_events<T, E>(
    run: impl std::future::Future<Output = T>,
    rx: &mut tokio::sync::mpsc::Receiver<E>,
) -> (T, Vec<E>) {
    tokio::pin!(run);
    let mut events = Vec::new();
    let result = loop {
        tokio::select! {
            result = &mut run => break result,
            Some(event) = rx.recv() => events.push(event),
        }
    };
    while let Ok(event) = rx.try_recv() {
        events.push(event);
    }
    (result, events)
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
        let fixture = Self {
            home: TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap(),
            workspace: TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap(),
        };
        std::fs::create_dir(fixture.workspace.path().join("docs")).unwrap();
        fixture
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
        let capability = PluginsCapability::with_storage(self.dirs()).without_sandbox();
        capability.bind_resources(
            &CapabilityResources::new(None)
                .with_workspace_dirs(vec![self.workspace.path().to_path_buf()]),
        );
        capability.configure(cfg);
        Arc::new(capability)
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
