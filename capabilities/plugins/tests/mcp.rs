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
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests: a failed step should fail the test loudly"
)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use agent::AgentBundle;
use capabilities_core::{Capability, CapabilityContext};
use capability_io::LocalIo;
use capability_mcp::McpCapability;
use capability_plugins::{content_hash, Component, PluginsCapability, PluginsConfigExt as _, Rung};
use config::{Config, Profile, StorageDirs};
use model::{CompletionRequest, Model};
use serde_json::{json, Value};
use tempfile::TempDir;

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
    #[allow(clippy::unnecessary_literal_bound)]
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
        let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let _ = lulu_home();
        let home = TempDir::new().unwrap();
        let workspace = TempDir::new().unwrap();
        let io = LocalIo::with_workspace(vec![workspace.path().to_path_buf()])
            .expect("a workspace root")
            .without_sandbox();
        Self {
            _turn: turn,
            plugins: Arc::new(PluginsCapability::with_storage(StorageDirs::at(
                home.path(),
            ))),
            mcp: capability_mcp::register(),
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
        let dir = self.plugin_dir(project, name);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            json!({ "$schema": SCHEMA, "name": name }).to_string(),
        )
        .unwrap();
        std::fs::copy(
            env!("CARGO_BIN_EXE_test_mcp_server"),
            dir.join("bin/server"),
        )
        .unwrap();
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
        agent::AgentBuilder::new()
            .config(cfg.clone())
            .model_impl(Arc::new(NoModel))
            .storage(StorageDirs::at(self.home.path()))
            .capability_arc(self.io.clone())
            .capability_arc(self.mcp.clone())
            .capability_arc(self.plugins.clone())
            .build()
            .expect("the agent builds")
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
        let tool = self
            .mcp
            .tools()
            .into_iter()
            .find(|candidate| candidate.def.name == tool)
            .unwrap_or_else(|| panic!("no tool {tool}"));
        (tool.handler)(CapabilityContext::detached(), args)
            .await
            .unwrap()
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

/// A fixture plugin bundling a stdio server lists its tools under the
/// sanitized `mcp__<plugin>_<server>__<tool>` names, runs in the plugin's
/// folder, has its data folder before it spawns, shows the plugin as its
/// source, and is never trusted to say a tool is read-only.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bundled_server_lists_its_tools_under_the_plugins_name() {
    let fx = Fx::new();
    let dir = fx.plugin(false, "notes", &good());
    let _bundle = fx.build(&config());
    fx.settled();

    assert_eq!(
        fx.tool_names(),
        ["mcp__notes_local__lookup", "mcp__notes_local__where"]
    );
    let statuses = fx.mcp.server_statuses();
    assert_eq!(statuses.len(), 1, "{statuses:?}");
    assert_eq!(statuses[0].id, "notes/local");
    assert_eq!(statuses[0].source.as_deref(), Some("notes"));
    assert_eq!(statuses[0].status, "ok", "{statuses:?}");
    assert!(!statuses[0].trusted);

    // The server says `lookup` is read-only; a plugin's server is not
    // believed, so the call still goes through the permission gate.
    let lookup = fx
        .mcp
        .tools()
        .into_iter()
        .find(|tool| tool.def.name == "mcp__notes_local__lookup")
        .unwrap();
    assert!(!lookup.read_only);

    // It started in the plugin's folder, with its data folder made.
    let said = fx.call("mcp__notes_local__where", json!({})).await;
    let root = dir.canonicalize().unwrap();
    assert!(said.contains(&root.display().to_string()), "{said}");
    // Its environment is lulu's safe few plus the plugin's folders: none of
    // the rest of lulu's (where the provider keys are). Cargo sets
    // `CARGO_MANIFEST_DIR` for this test process, so it stands for the rest.
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    assert!(said.contains("env=["), "{said}");
    assert!(said.contains("[PLUGIN_ROOT]"), "{said}");
    assert!(said.contains("[PLUGIN_DATA]"), "{said}");
    assert!(!said.contains("[CARGO_MANIFEST_DIR]"), "{said}");
    let data = fx.data_dir("notes");
    assert!(data.is_dir());
    assert!(pid_in(&data) > 0, "the server wrote into its data folder");

    // `${PLUGIN_DATA}` in `args` is that existing, writable folder.
    let servers = capabilities_core::PluginMcpServers::mcp_servers(&*fx.plugins, &config());
    let capabilities_core::PluginMcpTransport::Stdio { args, .. } = &servers[0].transport else {
        panic!("stdio");
    };
    assert_eq!(Path::new(&args[1]), data);
    std::fs::write(Path::new(&args[1]).join("probe"), "x").unwrap();

    // `/status` and the `mcp_list_servers` tool name the plugin.
    let rows = fx.mcp.status_rows(&CapabilityContext::detached());
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].field, "mcp notes/local");
    assert_eq!(rows[0].value, "plugin notes · stdio · ok");
    let listed = fx.call("mcp_list_servers", json!({})).await;
    let listed: Value = serde_json::from_str(&listed).unwrap();
    assert_eq!(listed["data"]["servers"][0]["source"], "notes", "{listed}");

    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// Turning the plugin off closes its server inside the two-second close
/// timeout; turning it on starts it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn turning_the_plugin_off_closes_its_server_within_two_seconds() {
    let fx = Fx::new();
    let dir = fx.plugin(false, "notes", &good());
    let mut cfg = config();
    let _bundle = fx.build(&cfg);
    fx.settled();
    let pid = pid_in(&fx.data_dir("notes"));
    assert!(alive(pid));
    assert_eq!(fx.tool_names().len(), 2);

    cfg.set_plugin_on(&dir.display().to_string(), false);
    let _bundle = fx.build(&cfg);
    let started = Instant::now();
    assert!(
        fx.tool_names().is_empty(),
        "the tools go in the same rebuild"
    );
    fx.settled();
    while alive(pid) && started.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!alive(pid), "the server outlived its close timeout");
    assert!(fx.mcp.server_statuses().is_empty());

    std::fs::remove_file(fx.data_dir("notes").join("pid")).unwrap();
    cfg.set_plugin_on(&dir.display().to_string(), true);
    let _bundle = fx.build(&cfg);
    fx.settled();
    assert_eq!(fx.tool_names().len(), 2);
    assert!(alive(pid_in(&fx.data_dir("notes"))));
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A project plugin's server does not spawn until the plugin is trusted, and
/// stops when a change to the plugin drops the pin.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_plugins_server_does_not_spawn_until_it_is_trusted() {
    let fx = Fx::new();
    let dir = fx.plugin(true, "proj", &good());
    let mut cfg = config();
    let _bundle = fx.build(&cfg);
    fx.settled();
    assert!(fx.mcp.server_statuses().is_empty());
    assert!(fx.tool_names().is_empty());
    assert!(
        !fx.data_dir("proj").join("pid").exists(),
        "nothing of an untrusted plugin ran"
    );

    cfg.set_plugin_trust_pin(
        format!("{}:proj", fx.workspace.path().display()),
        content_hash(&dir).unwrap(),
    );
    let _bundle = fx.build(&cfg);
    fx.settled();
    assert_eq!(fx.tool_names().len(), 2);
    let pid = pid_in(&fx.data_dir("proj"));

    std::fs::write(dir.join("changed.txt"), "x").unwrap();
    let _bundle = fx.build(&cfg);
    fx.settled();
    assert!(fx.tool_names().is_empty());
    let started = Instant::now();
    while alive(pid) && started.elapsed() < Duration::from_secs(2) {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!alive(pid));
}

/// An `mcp.json` naming one `sse`, one `stdio` with a `../` command, one
/// `stdio` that exits at once and one good `stdio` loads exactly the good one
/// and reports the three: the first two on the plugin's row when it loads, the
/// third on the server's status row (it is found out when the server starts).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_good_server_loads_and_the_three_others_are_reported() {
    let fx = Fx::new();
    fx.plugin(
        false,
        "mixed",
        &json!({
            "events": {"type": "sse", "url": "https://legacy.example.com/sse"},
            "outside": {"type": "stdio", "command": "./../server"},
            "quits": {"type": "stdio", "command": "./bin/server", "args": ["exit"]},
            "fine": {"type": "stdio", "command": "./bin/server", "args": ["serve"]}
        }),
    );
    let _bundle = fx.build(&config());
    fx.settled();

    let names = fx.tool_names();
    assert_eq!(
        names,
        ["mcp__mixed_fine__lookup", "mcp__mixed_fine__where"],
        "only the good server's tools"
    );

    // On the plugin's row: the sse entry and the `../` command.
    let found = fx.plugins.found();
    let plugin = found[0].plugin().unwrap();
    let skipped: Vec<&str> = plugin
        .findings_on(Rung::Skipped)
        .filter(|finding| finding.component == Component::Mcp)
        .map(|finding| finding.message.as_str())
        .collect();
    assert_eq!(skipped.len(), 2, "{skipped:?}");
    assert!(skipped
        .iter()
        .any(|m| m.contains("events") && m.contains("sse")));
    assert!(skipped
        .iter()
        .any(|m| m.contains("outside") && m.contains("outside the plugin")));

    // On the server's own row, with the plugin as source: the one that quit.
    let statuses = fx.mcp.server_statuses();
    let by_id = |id: &str| statuses.iter().find(|server| server.id == id).unwrap();
    assert_eq!(statuses.len(), 2, "{statuses:?}");
    assert_eq!(by_id("mixed/fine").status, "ok");
    assert!(
        by_id("mixed/quits").status.starts_with("error:"),
        "{statuses:?}"
    );
    assert!(!by_id("mixed/quits").connected);
    assert_eq!(by_id("mixed/quits").source.as_deref(), Some("mixed"));
    let rows = fx.mcp.status_rows(&CapabilityContext::detached());
    assert!(
        rows.iter()
            .any(|row| row.field == "mcp mixed/quits" && row.value.contains("error:")),
        "{rows:?}"
    );
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A trusted project plugin's server asks, each time it is about to spawn,
/// whether the plugin is still what its pin says: a file changed after the
/// scan (a checkout, an edit) stops the spawn with the words the server's
/// status shows. A global plugin's server asks nothing.
#[test]
fn a_changed_project_plugin_does_not_spawn_its_server() {
    let fx = Fx::new();
    let project = fx.plugin(true, "proj", &good());
    fx.plugin(false, "notes", &good());
    let mut cfg = config();
    cfg.set_plugin_trust_pin(
        format!("{}:proj", fx.workspace.path().display()),
        content_hash(&project).unwrap(),
    );
    fx.plugins.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![fx.workspace.path().to_path_buf()]),
    );
    let servers = capabilities_core::PluginMcpServers::mcp_servers(&*fx.plugins, &cfg);
    let guard_of = |plugin: &str| {
        let server = servers
            .iter()
            .find(|server| server.plugin == plugin)
            .unwrap();
        let capabilities_core::PluginMcpTransport::Stdio { guard, .. } = &server.transport else {
            panic!("stdio");
        };
        guard.clone()
    };

    assert!(guard_of("notes").is_none(), "a global plugin is not pinned");
    let guard = guard_of("proj").expect("a pinned plugin's server is guarded");
    assert_eq!(guard.check(), Ok(()));
    // A touch is not a change.
    let manifest = project.join("plugin.json");
    std::fs::write(&manifest, std::fs::read(&manifest).unwrap()).unwrap();
    assert_eq!(guard.check(), Ok(()));

    std::fs::write(project.join("bin/extra"), "changed after the scan").unwrap();
    let refused = guard.check().unwrap_err();
    assert!(
        refused.contains("proj plugin changed since it was trusted")
            && refused.contains("/plugins trust proj"),
        "{refused}"
    );
    assert!(
        guard.check().is_err(),
        "each spawn looks again, and is refused while the folder differs"
    );
}

/// A rescan with the same pin hands the MCP capability servers equal to the
/// ones it runs (their guards compare by the pin), so it restarts nothing; a
/// plugin trusted to new content has a new pin, and its server is restarted
/// with the new guard.
#[test]
fn a_rescan_keeps_a_guarded_server_and_a_new_pin_replaces_it() {
    let fx = Fx::new();
    let project = fx.plugin(true, "proj", &good());
    let key = format!("{}:proj", fx.workspace.path().display());
    let mut cfg = config();
    cfg.set_plugin_trust_pin(key.clone(), content_hash(&project).unwrap());
    fx.plugins.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![fx.workspace.path().to_path_buf()]),
    );
    let servers =
        |cfg: &Config| capabilities_core::PluginMcpServers::mcp_servers(&*fx.plugins, cfg);
    let first = servers(&cfg);
    assert_eq!(first.len(), 1);
    assert_eq!(first, servers(&cfg), "the same pin: the same server");

    std::fs::write(project.join("bin/extra"), "new content").unwrap();
    cfg.set_plugin_trust_pin(key, content_hash(&project).unwrap());
    let retrusted = servers(&cfg);
    assert_eq!(retrusted.len(), 1);
    assert_ne!(first, retrusted, "a new pin: a new server");
    let capabilities_core::PluginMcpTransport::Stdio {
        guard: Some(guard), ..
    } = &retrusted[0].transport
    else {
        panic!("a guarded stdio server");
    };
    assert_eq!(guard.check(), Ok(()), "the new guard holds the new pin");
}
