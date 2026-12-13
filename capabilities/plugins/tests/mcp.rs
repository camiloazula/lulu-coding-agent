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
            .model_impl(Arc::new(NoModel))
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

/// A fixture plugin bundling a stdio server lists its tools under the
/// sanitized `mcp__<plugin>__<server>__<tool>` names, runs in the plugin's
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
        [
            "mcp__notes__local__getenv",
            "mcp__notes__local__lookup",
            "mcp__notes__local__search_fixture",
            "mcp__notes__local__where"
        ]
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
        .find(|tool| tool.def.name == "mcp__notes__local__lookup")
        .unwrap();
    assert!(!lookup.read_only);

    // It started in the plugin's folder, with its data folder made.
    let said = fx.call("mcp__notes__local__where", json!({})).await;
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

/// A server named like its plugin is the plugin's main one: its tools carry no
/// middle part, and the model passes its name or its id, and is answered with
/// the name. A second server keeps `<plugin>/<server>`, both in its tools'
/// names and in what the model reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
async fn a_main_server_goes_by_its_plugins_name_and_a_second_by_both() {
    let fx = Fx::new();
    let server =
        json!({"type": "stdio", "command": "./bin/server", "args": ["serve", "${PLUGIN_DATA}"]});
    fx.plugin(
        false,
        "notes",
        &json!({"notes": server.clone(), "local": server}),
    );
    let _bundle = fx.build(&config());
    fx.settled();

    let names = fx.tool_names();
    for tool in ["getenv", "lookup", "search_fixture", "where"] {
        assert!(names.contains(&format!("mcp__notes__{tool}")), "{names:?}");
        assert!(
            names.contains(&format!("mcp__notes__local__{tool}")),
            "{names:?}"
        );
    }

    let listed: Value =
        serde_json::from_str(&fx.call("mcp_list_servers", json!({})).await).unwrap();
    let mut shown: Vec<&str> = listed["data"]["servers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["name"].as_str().unwrap())
        .collect();
    shown.sort_unstable();
    assert_eq!(shown, ["notes", "notes/local"], "{listed}");

    // A person reads the same names: the statuses carry the name beside the
    // id they are keyed by, and `/status` rows say the name.
    let statuses: Vec<(String, String)> = fx
        .mcp
        .server_statuses()
        .into_iter()
        .map(|status| (status.id, status.name))
        .collect();
    assert_eq!(
        statuses,
        [
            ("notes/local".to_owned(), "notes/local".to_owned()),
            ("notes/notes".to_owned(), "notes".to_owned()),
        ]
    );
    let rows: Vec<String> = fx
        .mcp
        .status_rows(&CapabilityContext::detached())
        .into_iter()
        .map(|row| row.field)
        .collect();
    assert_eq!(rows, ["mcp notes/local", "mcp notes"]);

    // The short name and the full id reach the same server, and the answer
    // says the name.
    for given in ["notes", "notes/notes"] {
        let tools: Value =
            serde_json::from_str(&fx.call("mcp_list_tools", json!({"server": given})).await)
                .unwrap();
        let listing = tools["data"]["servers"].as_object().unwrap();
        assert_eq!(
            listing.keys().collect::<Vec<_>>(),
            ["notes"],
            "{given}: {tools}"
        );
        assert!(
            listing["notes"]["tools"]
                .as_str()
                .unwrap()
                .starts_with("mcp__notes__"),
            "{tools}"
        );
        let called: Value = serde_json::from_str(
            &fx.call(
                "mcp_call_tool",
                json!({"server": given, "tool": "where", "arguments": {}}),
            )
            .await,
        )
        .unwrap();
        assert_eq!(called["data"]["server"], "notes", "{given}: {called}");
    }
    let second: Value = serde_json::from_str(
        &fx.call("mcp_list_tools", json!({"server": "notes/local"}))
            .await,
    )
    .unwrap();
    assert!(
        second["data"]["servers"].get("notes/local").is_some(),
        "{second}"
    );

    // A wrong guess is told the name to pass.
    let error = fx
        .try_call("mcp_call_tool", json!({"server": "local", "tool": "where"}))
        .await
        .unwrap_err();
    assert_eq!(
        error,
        "No MCP server \"local\". Pass server \"notes/local\"."
    );

    // A pasted tool name points at the server it belongs to.
    let error = fx
        .try_call(
            "mcp_call_tool",
            json!({"server": "mcp__notes__local__where", "tool": "where"}),
        )
        .await
        .unwrap_err();
    assert_eq!(
        error,
        "No MCP server \"mcp__notes__local__where\". Pass server \"notes/local\"."
    );

    // Resources and prompts answer under the name too, whichever is given.
    for given in ["notes", "notes/notes"] {
        for tool in ["mcp_list_resources", "mcp_list_prompts"] {
            let listed: Value =
                serde_json::from_str(&fx.call(tool, json!({"server": given})).await).unwrap();
            let keys: Vec<&String> = listed["data"]["servers"]
                .as_object()
                .unwrap()
                .keys()
                .collect();
            assert_eq!(keys, ["notes"], "{tool} {given}: {listed}");
        }
        let read: Value = serde_json::from_str(
            &fx.call(
                "mcp_read_resource",
                json!({"server": given, "uri": "note://one"}),
            )
            .await,
        )
        .unwrap();
        assert_eq!(read["data"]["server"], "notes", "{given}: {read}");
        let prompt: Value = serde_json::from_str(
            &fx.call(
                "mcp_get_prompt",
                json!({"server": given, "prompt": "greet"}),
            )
            .await,
        )
        .unwrap();
        assert_eq!(prompt["data"]["server"], "notes", "{given}: {prompt}");
    }
    let second: Value = serde_json::from_str(
        &fx.call("mcp_list_prompts", json!({"server": "notes/local"}))
            .await,
    )
    .unwrap();
    assert!(
        second["data"]["servers"].get("notes/local").is_some(),
        "{second}"
    );

    // A person reads a tool on its server by name; the key never shows.
    let label = |tool: &str| {
        let tool = fx
            .mcp
            .tools()
            .into_iter()
            .find(|candidate| candidate.def.name == tool)
            .unwrap_or_else(|| panic!("no tool {tool}"));
        tool.def.label(&json!({})).text()
    };
    assert!(
        label("mcp__notes__lookup").ends_with(" notes"),
        "{}",
        label("mcp__notes__lookup")
    );
    assert!(
        label("mcp__notes__local__lookup").ends_with(" notes/local"),
        "{}",
        label("mcp__notes__local__lookup")
    );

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
    assert_eq!(fx.tool_names().len(), 4);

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
    assert_eq!(fx.tool_names().len(), 4);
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
    assert_eq!(fx.tool_names().len(), 4);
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
        [
            "mcp__mixed__fine__getenv",
            "mcp__mixed__fine__lookup",
            "mcp__mixed__fine__search_fixture",
            "mcp__mixed__fine__where"
        ],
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

// Lulu's egress proxy for a plugin's server.

/// A plugin `name` bundling the test "browser" server, which asks for the
/// egress proxy with `stanza` (or does not, with `None`).
fn browser_plugin(fx: &Fx, name: &str, args: &Value, stanza: Option<Value>) -> PathBuf {
    let dir = fx.plugin_bundling(
        false,
        name,
        &json!({"browser": {"type": "stdio", "command": "./bin/server", "args": args}}),
        Path::new(env!("CARGO_BIN_EXE_test_browser_server")),
    );
    if let Some(stanza) = stanza {
        std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
        std::fs::write(
            dir.join("dev.lulu/hooks.json"),
            json!({"protocol": 1, "egress_proxy": stanza}).to_string(),
        )
        .unwrap();
    }
    dir
}

/// What a tool of a plugin's server says: the text of its result.
async fn tool_text(fx: &Fx, tool: &str, args: Value) -> String {
    let reply: Value = serde_json::from_str(&fx.call(tool, args).await).unwrap();
    reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no text in {reply}"))
        .to_owned()
}

/// The `/status` row the proxy shows while it runs.
fn proxy_row(fx: &Fx) -> Option<String> {
    fx.plugins
        .status_rows(&CapabilityContext::detached())
        .into_iter()
        .find(|row| row.field == "plugins")
        .map(|row| row.value)
}

/// Whether something serves HTTP proxy requests on `address`: it is asked for
/// a `CONNECT` to its own address, which lulu's proxy refuses at once, with no
/// network and no lookup, and any bytes back mean it answered.
///
/// A bare "the connect must fail" is not a sound check that a proxy is shut
/// down. On macOS a socket is not made close-on-exec atomically, so a child
/// that another test spawns at that instant can inherit the listener and keep
/// the port open until the child exits. A connect then succeeds, into a
/// backlog nobody accepts from, and nothing ever answers.
async fn proxy_answers(address: &str) -> bool {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let connect = tokio::net::TcpStream::connect(address);
    let Ok(Ok(mut stream)) = tokio::time::timeout(Duration::from_millis(500), connect).await else {
        return false;
    };
    let request = format!("CONNECT {address} HTTP/1.1\r\nHost: {address}\r\n\r\n");
    if stream.write_all(request.as_bytes()).await.is_err() {
        return false;
    }
    let mut buffer = [0_u8; 256];
    matches!(
        tokio::time::timeout(Duration::from_millis(500), stream.read(&mut buffer)).await,
        Ok(Ok(read)) if read > 0
    )
}

/// A server whose plugin declares `egress_proxy` is spawned with
/// `--proxy-server=127.0.0.1:<port>` after its own arguments and nothing else
/// changed; two plugins that ask share one proxy; the port is in no file and
/// not in the servers' static transport; `/status` names the proxy while it
/// runs; and `shutdown` closes the port.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_that_asks_is_spawned_with_the_live_proxy_and_two_plugins_share_it() {
    let fx = Fx::new();
    let one = browser_plugin(
        &fx,
        "one",
        &json!(["--headless"]),
        Some(json!({"server": "browser"})),
    );
    browser_plugin(
        &fx,
        "two",
        &json!([]),
        Some(json!({"server": "browser", "arg": "--proxy={proxy}"})),
    );
    // A plugin that does not ask is spawned as it always was.
    browser_plugin(&fx, "plain", &json!(["--plain"]), None);
    assert!(
        proxy_row(&fx).is_none(),
        "no proxy runs before a server asks"
    );
    let _bundle = fx.build(&config());
    fx.settled();

    let argv_of = |plugin: &'static str| {
        let fx = &fx;
        async move { tool_text(fx, &format!("mcp__{plugin}__browser__argv"), json!({})).await }
    };
    let (one_says, two_says, plain_says) = (
        argv_of("one").await,
        argv_of("two").await,
        argv_of("plain").await,
    );
    let port_of = |text: &str, after: &str| -> String {
        let rest = &text[text.find(after).unwrap() + after.len()..];
        rest.chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.' || *c == ':')
            .collect()
    };
    let address = port_of(&one_says, "--proxy-server=");
    assert!(address.starts_with("127.0.0.1:"), "{one_says}");
    assert_eq!(
        one_says,
        format!("argv=[\"--headless\", \"--proxy-server={address}\"] HTTPS_PROXY="),
        "its own argument first, the proxy appended, nothing else"
    );
    assert_eq!(
        two_says,
        format!("argv=[\"--proxy={address}\"] HTTPS_PROXY="),
        "the other plugin got the same proxy, in the form it asked for"
    );
    assert_eq!(
        plain_says, "argv=[\"--plain\"] HTTPS_PROXY=",
        "a plugin that did not ask is untouched"
    );
    assert_eq!(
        proxy_row(&fx).as_deref(),
        Some(format!("egress proxy {address}").as_str())
    );

    // The port is never written into the plugin, and the servers the loader
    // hands over hold only the plugin's own arguments.
    let on_disk = std::fs::read_to_string(one.join("mcp.json")).unwrap();
    assert!(
        !on_disk.contains(&address) && !on_disk.contains("proxy"),
        "{on_disk}"
    );
    let servers = capabilities_core::PluginMcpServers::mcp_servers(&*fx.plugins, &config());
    let one_server = servers.iter().find(|s| s.plugin == "one").unwrap();
    let capabilities_core::PluginMcpTransport::Stdio { args, egress, .. } = &one_server.transport
    else {
        panic!("stdio");
    };
    assert_eq!(args, &["--headless".to_owned()]);
    assert!(egress.is_some());

    // The probe finds a live proxy, or the check after shutdown proves nothing.
    assert!(
        proxy_answers(&address).await,
        "the probe must see the running proxy"
    );
    assert_eq!(
        proxy_row(&fx).as_deref(),
        Some(format!("egress proxy {address}").as_str()),
        "the probe leaves the proxy as it was"
    );

    fx.plugins
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    assert!(
        !proxy_answers(&address).await,
        "shutdown closes the proxy: nothing serves on its port"
    );
    assert!(proxy_row(&fx).is_none());
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// The `env` form sets only the variable it names, to the proxy as a URL; the
/// arguments are untouched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_env_form_sets_the_variable_and_nothing_else() {
    let fx = Fx::new();
    browser_plugin(
        &fx,
        "viaenv",
        &json!(["--headless"]),
        Some(json!({"server": "browser", "env": "HTTPS_PROXY"})),
    );
    let _bundle = fx.build(&config());
    fx.settled();
    let said = tool_text(&fx, "mcp__viaenv__browser__argv", json!({})).await;
    assert!(
        said.starts_with("argv=[\"--headless\"] HTTPS_PROXY=http://127.0.0.1:"),
        "{said}"
    );
    fx.plugins
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A server that cannot get the proxy is not spawned without it: after
/// `shutdown` the proxy will not start, and the server's row says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_is_not_spawned_unguarded_when_the_proxy_cannot_run() {
    let fx = Fx::new();
    browser_plugin(&fx, "late", &json!([]), Some(json!({"server": "browser"})));
    // The plugins capability is closed before the server first spawns, and
    // MCP is handed its servers with no assembly in between (an assembly
    // binds the plugins capability, which opens it again).
    fx.plugins
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    fx.mcp.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![fx.workspace.path().to_path_buf()])
            .with_plugin_mcp_servers(
                Provided::of(fx.plugins.as_ref()).take::<dyn capabilities_core::PluginMcpServers>(),
            ),
    );
    fx.mcp.configure(&config());
    fx.settled();
    let statuses = fx.mcp.server_statuses();
    assert_eq!(statuses.len(), 1, "{statuses:?}");
    assert_ne!(statuses[0].status, "ok", "{statuses:?}");
    assert!(
        format!("{statuses:?}").contains("egress proxy cannot run"),
        "{statuses:?}"
    );
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A plain-HTTP origin on the loopback interface: `/` is a page and `/hop`
/// redirects to `target`.
async fn origin_redirecting_to(target: &str) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let target = target.to_owned();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let target = target.clone();
            tokio::spawn(async move {
                let mut buffer = vec![0_u8; 4096];
                let read = stream.read(&mut buffer).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buffer[..read]).into_owned();
                let answer = if head.starts_with("GET /hop ") {
                    format!("HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\nhello local"
                        .to_owned()
                };
                let _ = stream.write_all(answer.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    address
}

/// The bad-model run: a "browser" told to open a page on a dev server that
/// redirects to the cloud metadata service. The page it was asked for opens
/// (loopback is allowed by rule); the redirect never connects, and the
/// proxy's reason is the tool result the model reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redirect_to_a_blocked_host_is_refused_and_the_reason_reaches_the_tool_result() {
    let fx = Fx::new();
    browser_plugin(
        &fx,
        "chrome",
        &json!([]),
        Some(json!({"server": "browser"})),
    );
    let _bundle = fx.build(&config());
    fx.settled();
    let origin = origin_redirecting_to("http://169.254.169.254/latest/meta-data/").await;

    let page = tool_text(
        &fx,
        "mcp__chrome__browser__fetch",
        json!({"url": format!("http://{origin}/")}),
    )
    .await;
    assert_eq!(page, "200: hello local");

    let hop = tool_text(
        &fx,
        "mcp__chrome__browser__fetch",
        json!({"url": format!("http://{origin}/hop")}),
    )
    .await;
    assert!(hop.starts_with("refused by the proxy (403): "), "{hop}");
    assert!(
        hop.contains("lulu blocked the connection to 169.254.169.254:80"),
        "{hop}"
    );
    assert!(
        !hop.contains("latest/meta-data"),
        "no path is echoed: {hop}"
    );

    fx.plugins
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A stanza that names a server `mcp.json` lacks, or a remote one, is a
/// finding on the plugin's row and guards nothing; one that cannot be read
/// makes the whole declaration invalid, as any hooks declaration is.
#[test]
fn a_stanza_that_guards_nothing_or_cannot_be_read_is_reported_on_the_row() {
    let fx = Fx::new();
    browser_plugin(&fx, "ghost", &json!([]), Some(json!({"server": "missing"})));
    browser_plugin(
        &fx,
        "both",
        &json!([]),
        Some(json!({"server": "browser", "arg": "--p={proxy}", "env": "HTTPS_PROXY"})),
    );
    browser_plugin(
        &fx,
        "noaddr",
        &json!([]),
        Some(json!({"server": "browser", "arg": "--p"})),
    );
    fx.plugins.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![fx.workspace.path().to_path_buf()]),
    );
    fx.plugins.configure(&config());
    let found = fx.plugins.found();
    let plugin = |name: &str| {
        found
            .iter()
            .find(|entry| entry.name == name)
            .and_then(|entry| entry.plugin())
            .unwrap_or_else(|| panic!("{name} loaded"))
    };
    let ghost = plugin("ghost");
    assert!(
        ghost
            .findings
            .iter()
            .any(|finding| finding.rung == Rung::Skipped
                && finding.component == Component::Hooks
                && finding.message.contains("egress_proxy")
                && finding.message.contains("\"missing\"")),
        "{:?}",
        ghost.findings
    );
    for name in ["both", "noaddr"] {
        let refused = plugin(name);
        assert!(
            refused
                .findings
                .iter()
                .any(|finding| finding.rung == Rung::TypeInvalid
                    && finding.component == Component::Hooks
                    && finding.message.contains("egress_proxy is refused")),
            "{name}: {:?}",
            refused.findings
        );
        // The refused declaration may have asked for the proxy: none of the
        // plugin's servers is handed over to start unguarded.
        assert!(refused.mcp_servers.is_empty(), "{name}: no server");
        assert!(
            refused
                .findings
                .iter()
                .any(|finding| finding.rung == Rung::TypeInvalid
                    && finding.component == Component::Mcp),
            "{name}: {:?}",
            refused.findings
        );
    }
    // A stanza that guards nothing (it names a server mcp.json lacks) cannot
    // say which server it meant: none of the plugin's servers starts.
    assert!(ghost.mcp_servers.is_empty(), "ghost starts no server");
    assert!(
        ghost
            .findings
            .iter()
            .any(|finding| finding.rung == Rung::TypeInvalid && finding.component == Component::Mcp),
        "{:?}",
        ghost.findings
    );
}

// A server's credential from the credential store.

const KEY_ACCOUNT: &str = "mcp:keyed/local:KEYED_API_KEY";
const KEY_VALUE: &str = "kd-live-0123456789abcdef";

/// A plugin `keyed` bundling the test server as `local`, whose hooks
/// declaration holds `secrets` (and no hook).
fn keyed_plugin(fx: &Fx, secrets: &Value, servers: &Value) -> PathBuf {
    let dir = fx.plugin(false, "keyed", servers);
    std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        json!({"protocol": 1, "secrets": secrets}).to_string(),
    )
    .unwrap();
    dir
}

fn one_secret(optional: bool) -> Value {
    json!([{
        "server": "local",
        "env": "KEYED_API_KEY",
        "label": "Keyed API key",
        "url": "https://keys.example.com",
        "optional": optional
    }])
}

fn store_holding(value: Option<&str>) -> Arc<dyn CredentialStore> {
    let store = MemoryStore::new();
    if let Some(value) = value {
        store
            .set(KEY_ACCOUNT, &SecretString::from(value.to_owned()))
            .unwrap();
    }
    Arc::new(store)
}

/// The tools the test server was called with, from its log.
fn calls(fx: &Fx) -> String {
    std::fs::read_to_string(fx.data_dir("keyed").join("calls")).unwrap_or_default()
}

fn mcp_row(fx: &Fx) -> String {
    fx.mcp
        .status_rows(&CapabilityContext::detached())
        .into_iter()
        .find(|row| row.field == "mcp keyed/local")
        .map(|row| row.value)
        .unwrap_or_default()
}

/// The variable a plugin declares arrives in its server's environment with
/// the store's value, and with nothing else of lulu's environment; `/status`
/// says the key is set and never shows it; a tool result that quotes it is
/// scrubbed by the redaction engine; and neither the plugin's files nor the
/// servers the loader hands over hold it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_declared_secret_reaches_the_server_from_the_store_and_nothing_else_does() {
    let fx = Fx::new();
    let dir = keyed_plugin(&fx, &one_secret(false), &good());
    let _bundle = fx.build_keyed(&config(), store_holding(Some(KEY_VALUE)));
    fx.settled();

    let said = tool_text(
        &fx,
        "mcp__keyed__local__getenv",
        json!({"name": "KEYED_API_KEY"}),
    )
    .await;
    assert_eq!(said, format!("KEYED_API_KEY={KEY_VALUE}"));
    let names = fx.call("mcp__keyed__local__where", json!({})).await;
    assert!(names.contains("[KEYED_API_KEY]"), "{names}");
    assert!(names.contains("[PLUGIN_ROOT]"), "{names}");
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some());
    assert!(!names.contains("[CARGO_MANIFEST_DIR]"), "{names}");

    assert_eq!(
        mcp_row(&fx),
        "plugin keyed · stdio · ok · key set: Keyed API key"
    );
    // A result that quotes the key, as a vendor's error might, is scrubbed
    // where the redaction capability scrubs every tool result.
    let mut result = said.clone();
    redaction::scrub_text(&mut result);
    assert_eq!(result, "KEYED_API_KEY=[redacted:stored_secret]");

    let servers = capabilities_core::PluginMcpServers::mcp_servers(&*fx.plugins, &config());
    let capabilities_core::PluginMcpTransport::Stdio { env, secrets, .. } = &servers[0].transport
    else {
        panic!("stdio");
    };
    assert_eq!(secrets.len(), 1);
    assert_eq!(secrets[0].env, "KEYED_API_KEY");
    assert!(!env.contains_key("KEYED_API_KEY"));
    let everything = format!(
        "{servers:?}{:?}{:?}{}{}",
        fx.mcp.server_statuses(),
        fx.plugins.status_rows(&CapabilityContext::detached()),
        std::fs::read_to_string(dir.join("mcp.json")).unwrap(),
        std::fs::read_to_string(dir.join("dev.lulu/hooks.json")).unwrap(),
    );
    assert!(!everything.contains(KEY_VALUE), "{everything}");
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// With the store empty the server still starts, its row says the key is
/// missing, and the first tool call is refused with the label and where to
/// set it, before it reaches the server. A key set afterwards is found by the
/// next call, which starts the server again with it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn with_the_store_empty_the_row_says_key_missing_and_the_call_never_reaches_the_server() {
    let fx = Fx::new();
    keyed_plugin(&fx, &one_secret(false), &good());
    let store = store_holding(None);
    let _bundle = fx.build_keyed(&config(), Arc::clone(&store));
    fx.settled();

    assert_eq!(
        fx.tool_names().len(),
        4,
        "the server started and listed its tools"
    );
    assert_eq!(
        mcp_row(&fx),
        "plugin keyed · stdio · ok · key missing: Keyed API key"
    );
    let refused = fx
        .try_call(
            "mcp__keyed__local__getenv",
            json!({"name": "KEYED_API_KEY"}),
        )
        .await
        .unwrap_err();
    assert!(refused.contains("Keyed API key is not set"), "{refused}");
    assert!(
        refused.contains("Settings › Integrations › keyed"),
        "{refused}"
    );
    assert!(
        refused.contains(&format!("lulu keys set \"{KEY_ACCOUNT}\"")),
        "{refused}"
    );
    assert!(refused.contains("https://keys.example.com"), "{refused}");
    assert!(
        !calls(&fx).contains("getenv"),
        "the server never saw the call"
    );

    store
        .set(KEY_ACCOUNT, &SecretString::from(KEY_VALUE.to_owned()))
        .unwrap();
    let said = tool_text(
        &fx,
        "mcp__keyed__local__getenv",
        json!({"name": "KEYED_API_KEY"}),
    )
    .await;
    assert_eq!(said, format!("KEYED_API_KEY={KEY_VALUE}"));
    assert_eq!(
        mcp_row(&fx),
        "plugin keyed · stdio · ok · key set: Keyed API key"
    );
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// An optional secret with nothing kept starts the server with the variable
/// unset, says `no key (optional)` on the row, and lets the calls through.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_optional_secret_with_the_store_empty_lets_the_calls_through() {
    let fx = Fx::new();
    keyed_plugin(&fx, &one_secret(true), &good());
    let _bundle = fx.build_keyed(&config(), store_holding(None));
    fx.settled();

    assert_eq!(
        mcp_row(&fx),
        "plugin keyed · stdio · ok · no key (optional): Keyed API key"
    );
    let said = tool_text(
        &fx,
        "mcp__keyed__local__getenv",
        json!({"name": "KEYED_API_KEY"}),
    )
    .await;
    assert_eq!(said, "KEYED_API_KEY=<unset>");
    assert!(calls(&fx).contains("getenv"), "the call reached the server");
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// An optional secret that is kept is set like a required one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_optional_secret_that_is_kept_is_set() {
    let fx = Fx::new();
    keyed_plugin(&fx, &one_secret(true), &good());
    let _bundle = fx.build_keyed(&config(), store_holding(Some(KEY_VALUE)));
    fx.settled();
    assert_eq!(
        mcp_row(&fx),
        "plugin keyed · stdio · ok · key set: Keyed API key"
    );
    let said = tool_text(
        &fx,
        "mcp__keyed__local__getenv",
        json!({"name": "KEYED_API_KEY"}),
    )
    .await;
    assert_eq!(said, format!("KEYED_API_KEY={KEY_VALUE}"));
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

const NEW_KEY_VALUE: &str = "kd-live-fedcba9876543210";

/// Whether the plugin's server holds `value` in its variable now: compared,
/// never printed.
async fn server_holds(fx: &Fx, value: &str) -> bool {
    tool_text(
        fx,
        "mcp__keyed__local__getenv",
        json!({"name": "KEYED_API_KEY"}),
    )
    .await
        == format!("KEYED_API_KEY={value}")
}

/// A plugin's key saved anew while its server runs (as the app's Settings
/// did, then the vendor kept answering 401): the next call reaches the
/// server started again with the new key.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_saved_anew_while_the_server_runs_is_used_from_the_next_call() {
    let fx = Fx::new();
    keyed_plugin(&fx, &one_secret(false), &good());
    let store = store_holding(Some(KEY_VALUE));
    let _bundle = fx.build_keyed(&config(), Arc::clone(&store));
    fx.settled();
    assert!(server_holds(&fx, KEY_VALUE).await, "the first key");
    let first = pid_in(&fx.data_dir("keyed"));

    store
        .set(KEY_ACCOUNT, &SecretString::from(NEW_KEY_VALUE.to_owned()))
        .unwrap();
    assert!(
        server_holds(&fx, NEW_KEY_VALUE).await,
        "the next call reached a server with the new key"
    );
    let second = pid_in(&fx.data_dir("keyed"));
    assert_ne!(first, second, "the server was started again");
    // The server with the old key is closed, not left running beside the
    // new one.
    let started = Instant::now();
    while alive(first) && started.elapsed() < Duration::from_secs(5) {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(
        !alive(first),
        "the server with the old key outlived its restart"
    );
    assert!(server_holds(&fx, NEW_KEY_VALUE).await);
    assert_eq!(
        pid_in(&fx.data_dir("keyed")),
        second,
        "an unchanged key keeps the server"
    );
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A plugin's required key forgotten while its server runs: the next call is
/// refused with where to set it, and never reaches the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_key_forgotten_while_the_server_runs_refuses_the_next_call() {
    let fx = Fx::new();
    keyed_plugin(&fx, &one_secret(false), &good());
    let store = store_holding(Some(KEY_VALUE));
    let _bundle = fx.build_keyed(&config(), Arc::clone(&store));
    fx.settled();
    assert!(server_holds(&fx, KEY_VALUE).await);
    assert_eq!(calls(&fx).matches("getenv").count(), 1);

    store.delete(KEY_ACCOUNT).unwrap();
    let refused = fx
        .try_call(
            "mcp__keyed__local__getenv",
            json!({"name": "KEYED_API_KEY"}),
        )
        .await
        .unwrap_err();
    assert!(refused.contains("Keyed API key is not set"), "{refused}");
    assert!(
        refused.contains(&format!("lulu keys set \"{KEY_ACCOUNT}\"")),
        "{refused}"
    );
    assert_eq!(
        calls(&fx).matches("getenv").count(),
        1,
        "the refused call never reached a server"
    );
    assert_eq!(
        mcp_row(&fx),
        "plugin keyed · stdio · ok · key missing: Keyed API key"
    );
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A `secrets` stanza naming a server `mcp.json` lacks, a bad variable name,
/// `PLUGIN_DATA`, or a variable `mcp.json` already sets for the server
/// invalidates the whole hooks declaration, with the reason on the row: the
/// plugin's gate denies and none of its servers starts.
#[test]
fn a_secrets_stanza_that_cannot_be_used_invalidates_the_declaration() {
    let entry = |server: &str, env: &str| json!([{"server": server, "env": env, "label": "Key"}]);
    let with_env = json!({"local": {
        "type": "stdio", "command": "./bin/server", "env": {"SET_HERE": "x"}
    }});
    for (case, secrets, servers, says) in [
        (
            "unknown",
            entry("elsewhere", "KEY"),
            good(),
            "no such server",
        ),
        (
            "badname",
            entry("local", "not a name"),
            good(),
            "capital letters",
        ),
        (
            "plugindata",
            entry("local", "PLUGIN_DATA"),
            good(),
            "lulu sets it",
        ),
        (
            "clash",
            entry("local", "SET_HERE"),
            with_env,
            "set by mcp.json's env",
        ),
    ] {
        let fx = Fx::new();
        keyed_plugin(&fx, &secrets, &servers);
        fx.plugins.bind_resources(
            &capabilities_core::CapabilityResources::new(None)
                .with_workspace_dirs(vec![fx.workspace.path().to_path_buf()]),
        );
        fx.plugins.configure(&config());
        let found = fx.plugins.found();
        let plugin = found[0].plugin().unwrap();
        let invalid: Vec<&str> = plugin
            .findings_on(Rung::TypeInvalid)
            .filter(|finding| finding.component == Component::Hooks)
            .map(|finding| finding.message.as_str())
            .collect();
        assert!(
            invalid
                .iter()
                .any(|message| message.contains("secrets is refused") && message.contains(says)),
            "{case}: {:?}",
            plugin.findings
        );
        assert!(plugin.mcp_servers.is_empty(), "{case}: no server starts");
        assert!(
            plugin
                .gate_refusal(capabilities_core::plugin_wire::HookPoint::BeforeTool)
                .is_some(),
            "{case}: the gate denies"
        );
    }
}
