//! A plugin's MCP servers through the real bundle assembly.
//!
//! `capability-mcp` and `capability-plugins` never depend on each other: the
//! plugins contribute a resource, bundle assembly binds it, and MCP reads it
//! when it configures. These tests bundle a stdio MCP server (a Rust test
//! binary speaking the protocol) in a fixture plugin, build the agent for
//! real, and flip the plugin's switch and trust between rebuilds.
//!
//! Nothing here reads or writes the developer's own folders: the Lulu home is
//! a temporary folder, the plugins live in another, and every config uses the
//! `off` profile.
#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests: a failed step should fail the test loudly"
)]
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use agent::AgentBundle;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{Capability, CapabilityContext, Lifecycle, Provided};
use capability_io::LocalIo;
use capability_mcp::McpCapability;
use capability_plugins::{content_hash, Component, PluginsCapability, PluginsConfigExt as _, Rung};
use config::credentials::{CredentialStore, MemoryStore, SecretString};
use config::{Config, Profile, StorageDirs};
use model::{CompletionRequest, Model};
use serde_json::{json, Value};
use tempfile::TempDir;

#[path = "mcp/lifecycle.rs"]
mod lifecycle;
#[path = "mcp/listing.rs"]
mod listing;
#[path = "mcp/proxy.rs"]
mod proxy;
#[path = "mcp/secrets.rs"]
mod secrets;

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

struct NoModel;

#[async_trait::async_trait]
impl Model for NoModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "none"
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

    fn stream(&self, _req: CompletionRequest) -> model::BoxStream {
        Box::pin(futures::stream::empty())
    }
}

/// The tests share the process's one Lulu home, so they take turns.
static TURN: Mutex<()> = Mutex::new(());

struct Fx {
    _turn: MutexGuard<'static, ()>,
    home: TempDir,
    workspace: TempDir,
    mcp: Arc<McpCapability>,
    plugins: Arc<PluginsCapability>,
    io: Arc<LocalIo>,
}

impl Fx {
    fn new() -> Self {
        let turn = TURN.lock().recover_poisoned();
        let _ = lulu_home();
        let home = TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let workspace = TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let io = LocalIo::with_workspace(vec![workspace.path().to_path_buf()])
            .expect("a workspace root")
            .without_sandbox();
        Self {
            _turn: turn,
            // A test binary cannot be the sandbox's launcher.
            plugins: Arc::new(
                PluginsCapability::with_storage(StorageDirs::at(home.path())).without_sandbox(),
            ),
            mcp: McpCapability::shared(),
            io: Arc::new(io),
            home,
            workspace,
        }
    }

    fn plugin_dir(&self, project: bool, name: &str) -> PathBuf {
        if project {
            self.workspace.path().join(".lulu/plugins").join(name)
        } else {
            self.home.path().join("plugins").join(name)
        }
    }

    fn data_dir(&self, name: &str) -> PathBuf {
        self.home.path().join("plugins/data").join(name)
    }

    /// A plugin `name` bundling the test MCP server as `bin/server`, with the
    /// `mcpServers` given.
    fn plugin(&self, project: bool, name: &str, servers: &Value) -> PathBuf {
        self.plugin_bundling(
            project,
            name,
            servers,
            Path::new(env!("CARGO_BIN_EXE_test_mcp_server")),
        )
    }

    /// A plugin `name` bundling the program `server` as `bin/server`.
    fn plugin_bundling(
        &self,
        project: bool,
        name: &str,
        servers: &Value,
        server: &Path,
    ) -> PathBuf {
        let dir = self.plugin_dir(project, name);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            json!({ "$schema": SCHEMA, "name": name }).to_string(),
        )
        .unwrap();
        // A link, not a copy, as in turns.rs: a file this process wrote can be
        // open for writing in a child forked and not yet exec'd, and running it
        // then fails with "Text file busy".
        std::fs::hard_link(server, dir.join("bin/server")).unwrap();
        std::fs::write(
            dir.join("mcp.json"),
            json!({ "$schema": MCP_SCHEMA, "mcpServers": servers }).to_string(),
        )
        .unwrap();
        dir
    }

    /// One assembly of the agent, as a reload does. MCP and plugins are
    /// registered as `lulu` registers them: plugins last.
    fn build(&self, cfg: &Config) -> AgentBundle {
        self.builder(cfg).build().expect("the agent builds")
    }

    /// [`Self::build`] with `store` as the credential store the capabilities
    /// read a server's secret from, as `lulu` hands them the OS keyring.
    fn build_keyed(&self, cfg: &Config, store: Arc<dyn CredentialStore>) -> AgentBundle {
        self.builder(cfg)
            .secret_store(store)
            .build()
            .expect("the agent builds")
    }

    fn builder(&self, cfg: &Config) -> agent::AgentBuilder {
        agent::AgentBuilder::new()
            .config(cfg.clone())
            .own_model(Arc::new(NoModel))
            .storage(StorageDirs::at(self.home.path()))
            .capability_arc(self.io.clone())
            .capability_arc(self.mcp.clone())
            .capability_arc(self.plugins.clone())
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

    fn tool_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .mcp
            .tools()
            .into_iter()
            .map(|tool| tool.def.name)
            .filter(|name| name.starts_with("mcp__"))
            .collect();
        names.sort();
        names
    }

    async fn call(&self, tool: &str, args: Value) -> String {
        self.try_call(tool, args).await.unwrap()
    }

    async fn try_call(&self, tool: &str, args: Value) -> Result<String, String> {
        let tool = self
            .mcp
            .tools()
            .into_iter()
            .find(|candidate| candidate.def.name == tool)
            .unwrap_or_else(|| panic!("no tool {tool}"));
        (tool.handler)(CapabilityContext::detached(), args).await
    }
}

/// Whether process `pid` is still alive.
fn alive(pid: i32) -> bool {
    nix::sys::signal::kill(nix::unistd::Pid::from_raw(pid), None).is_ok()
}

fn pid_in(data: &Path) -> i32 {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(text) = std::fs::read_to_string(data.join("pid")) {
            if let Ok(pid) = text.trim().parse() {
                return pid;
            }
        }
        assert!(Instant::now() < deadline, "the server never wrote its pid");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn good() -> Value {
    json!({"local": {"type": "stdio", "command": "./bin/server", "args": ["serve", "${PLUGIN_DATA}"]}})
}

/// What a tool of a plugin's server says: the text of its result.
async fn tool_text(fixture: &Fx, tool: &str, args: Value) -> String {
    let reply: Value = serde_json::from_str(&fixture.call(tool, args).await).unwrap();
    reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no text in {reply}"))
        .to_owned()
}
