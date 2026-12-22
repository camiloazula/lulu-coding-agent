//! A plugin's server tool under the canonical `web_search` name, through the
//! real bundle assembly.
//!
//! A fixture plugin bundles the stdio test server and declares, in the `tools`
//! stanza of its `dev.lulu/hooks.json`, that the server's `search_fixture(q,
//! n)` serves `web_search(query, max_results)`. The agent is built for real
//! with MCP and the plugins, as `lulu` registers them, and the switches flip between rebuilds.
//!
//! Nothing here reads or writes the developer's own folders: the Lulu home is
//! a temporary folder, the plugins live in another, and every config uses the
//! `off` profile.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "tests: a failed step should fail the test loudly"
)]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use agent::{AgentBundle, RunRequest};
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{CanonicalTool, Capability, CapabilityContext, Lifecycle};
use capability_mcp::McpCapability;
use capability_plugins::{PluginsCapability, PluginsConfigExt as _};
use config::{Config, Profile, StorageDirs};
use model::{CompletionRequest, Model, Part, StopReason, StreamEvent, Usage};
use serde_json::{json, Value};
use tempfile::TempDir;

#[path = "web_search_alias/contract.rs"]
mod contract;
#[path = "web_search_alias/owners.rs"]
mod owners;
#[expect(dead_code, reason = "each test target uses its own part of it")]
mod support;

const SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";
const MCP_SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json";

/// The Lulu home of this test process: a temporary folder, never the
/// developer's `~/.lulu`. MCP reads the user's own servers from it.
fn lulu_home() -> &'static Path {
    static HOME: OnceLock<TempDir> = OnceLock::new();
    HOME.get_or_init(|| {
        let home = TempDir::new().unwrap();
        StorageDirs::set_lulu_home_override(home.path())
            .expect("nothing in this test process picked a Lulu home first");
        home
    })
    .path()
}

fn config() -> Config {
    let mut cfg = Config::default();
    cfg.set_profile(Profile::Off);
    cfg
}

/// A model that plays the turns it is given and keeps every request.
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
        "scripted"
    }

    async fn complete(
        &self,
        _request: CompletionRequest,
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

fn tool_call(id: &str, name: &str, args: &Value) -> Vec<StreamEvent> {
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

/// The tests share the process's one Lulu home, so they take turns.
static TURN: Mutex<()> = Mutex::new(());

struct Fx {
    _turn: MutexGuard<'static, ()>,
    home: TempDir,
    workspace: TempDir,
    mcp: Arc<McpCapability>,
    plugins: Arc<PluginsCapability>,
}

/// The alias of `search_fixture` a plugin declares.
fn alias_of(tool: &str) -> Value {
    json!({"web_search": {"server": "local", "tool": tool, "args": {"query": "q", "max_results": "n"}}})
}

impl Fx {
    fn new() -> Self {
        let turn = TURN.lock().recover_poisoned();
        let _ = lulu_home();
        let home = TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        Self {
            _turn: turn,
            // A test binary cannot be the sandbox's launcher.
            plugins: Arc::new(
                PluginsCapability::with_storage(StorageDirs::at(home.path())).without_sandbox(),
            ),
            mcp: McpCapability::shared(),
            home,
            workspace: TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap(),
        }
    }

    fn plugin_dir(&self, project: bool, name: &str) -> PathBuf {
        if project {
            // Joined by parts, as lulu spells the folder: the key it is
            // switched by.
            self.workspace
                .path()
                .join(".lulu")
                .join("plugins")
                .join(name)
        } else {
            self.home.path().join("plugins").join(name)
        }
    }

    fn data_dir(&self, name: &str) -> PathBuf {
        self.home.path().join("plugins/data").join(name)
    }

    /// A global plugin `name` bundling the test server as `local`, whose
    /// hooks declaration holds the `tools` stanza `tools`.
    fn plugin(&self, name: &str, tools: &Value) -> PathBuf {
        self.plugin_serving(name, "local", tools)
    }

    /// [`Self::plugin`] with its one server named `server`.
    fn plugin_serving(&self, name: &str, server: &str, tools: &Value) -> PathBuf {
        let dir = self.plugin_dir(false, name);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            json!({"$schema": SCHEMA, "name": name, "description": "Searches the fixture"})
                .to_string(),
        )
        .unwrap();
        support::place_program(
            env!("CARGO_BIN_EXE_test_mcp_server"),
            &dir.join("bin/server"),
        );
        std::fs::write(
            dir.join("mcp.json"),
            json!({"$schema": MCP_SCHEMA, "mcpServers": {server: {"type": "stdio", "command": "./bin/server"}}})
                .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("dev.lulu/hooks.json"),
            json!({"protocol": 1, "tools": tools}).to_string(),
        )
        .unwrap();
        dir
    }

    /// One assembly of the agent, as a reload does: MCP, then plugins last, as
    /// `lulu` registers them.
    fn build(&self, cfg: &Config, model: Arc<dyn Model>) -> AgentBundle {
        agent::AgentBuilder::new()
            .config(cfg.clone())
            .own_model(model)
            .storage(StorageDirs::at(self.home.path()))
            .capability_arc(capability_sanitizer::register())
            .capability_arc(capability_redaction::register())
            .capability_arc(self.mcp.clone())
            .capability_arc(self.plugins.clone())
            .build()
            .expect("the agent builds")
    }

    fn quiet(&self, cfg: &Config) -> AgentBundle {
        self.build(cfg, Arc::new(ScriptedModel::new(Vec::new())))
    }

    /// Wait for the background discovery of the last build to finish.
    fn settled(&self) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while self
            .mcp
            .server_statuses()
            .iter()
            .any(|server| server.status == "discovering")
        {
            assert!(Instant::now() < deadline, "discovery never finished");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The MCP capability's tool named `name`.
    fn mcp_tool(&self, name: &str) -> Option<model::Tool<CapabilityContext>> {
        self.mcp
            .tools()
            .into_iter()
            .find(|tool| tool.def.name == name)
    }

    /// What reached the test server of plugin `name`, one call a line.
    fn args_seen(&self, name: &str) -> Vec<Value> {
        std::fs::read_to_string(self.data_dir(name).join("args"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn mcp_row(&self, server: &str) -> String {
        self.mcp
            .status_rows(&CapabilityContext::detached())
            .into_iter()
            .find(|row| row.field == format!("mcp {server}"))
            .map(|row| row.value)
            .unwrap_or_default()
    }

    fn plugin_row(&self, name: &str) -> String {
        self.plugins
            .status_rows(&CapabilityContext::detached())
            .into_iter()
            .find(|row| row.field == format!("plugin {name}"))
            .map(|row| row.value)
            .unwrap_or_default()
    }

    fn web_search_row(&self) -> Option<String> {
        self.plugins
            .status_rows(&CapabilityContext::detached())
            .into_iter()
            .find(|row| row.field == "web search")
            .map(|row| row.value)
    }

    async fn shutdown(&self) {
        self.mcp
            .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
            .await;
    }
}

/// The tools of a bundle named `name`.
fn named(bundle: &AgentBundle, name: &str) -> Vec<model::ToolDef> {
    bundle
        .runner
        .tool_defs()
        .into_iter()
        .filter(|def| def.name == name)
        .collect()
}
