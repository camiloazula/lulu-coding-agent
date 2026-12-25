//! `/plugins` through its one flow, `capability_plugins::ops`, and through the
//! real bundle assembly: every command, every refusal, and the proof that
//! switching a plugin stops its hooks, its skills and its servers in one step.
//!
//! Nothing here reads or writes the developer's own folders: the Lulu home is
//! a temporary folder, the workspaces are others, and every config uses the
//! `off` profile.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests: a failed step should fail the test loudly"
)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use agent::AgentBundle;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{
    Capability, CapabilityContext, Lifecycle, SlashCommands, ToolGate, ToolGates,
};
use capability_io::LocalIo;
use capability_mcp::McpCapability;
use capability_plugins::ops::{
    self, Change, Command, Place, PluginFormNext, Removal, Saved, TrustAsk,
};
use capability_plugins::{
    content_hash, state_of, Discovered, Found, PluginState, PluginsCapability,
    PluginsConfigExt as _, Scope,
};
use capability_skills::SkillsCapability;
use config::{Config, Profile, StorageDirs};
use model::{CompletionRequest, Model};
use serde_json::{json, Value};
use tempfile::TempDir;

#[path = "ops/forms.rs"]
mod forms;
#[path = "ops/one_step.rs"]
mod one_step;
#[expect(dead_code, reason = "each test target uses its own part of it")]
mod support;
#[path = "ops/trust.rs"]
mod trust_question;

const SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";
const MCP_SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json";
const HOOK: &str = env!("CARGO_BIN_EXE_test_hook");
const SERVER: &str = env!("CARGO_BIN_EXE_test_mcp_server");

/// The Lulu home of this test process: a temporary folder, never the
/// developer's `~/.lulu`. A process picks its Lulu home once, so the tests of
/// this file share it, take turns ([`TURN`]) and each starts it empty.
fn lulu_home() -> &'static Path {
    static HOME: OnceLock<TempDir> = OnceLock::new();
    HOME.get_or_init(|| {
        let home = TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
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
        _request: CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }

    fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
        Box::pin(futures::stream::empty())
    }
}

/// The tests share the process's one Lulu home, so they take turns.
static TURN: Mutex<()> = Mutex::new(());

struct Fx {
    _turn: MutexGuard<'static, ()>,
    workspace: TempDir,
    dirs: Vec<PathBuf>,
    /// The Lulu home of the process, as a [`Place`] takes it.
    home: StorageDirs,
    skills: Arc<SkillsCapability>,
    mcp: Arc<McpCapability>,
    plugins: Arc<PluginsCapability>,
    io: Arc<LocalIo>,
}

/// Remove `folder`. Windows holds the file of a program still running, and a
/// server of the test before is killed as its bundle goes: try again for a
/// while.
fn empty(folder: &Path) {
    let start = Instant::now();
    loop {
        match std::fs::remove_dir_all(folder) {
            Ok(()) => return,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            Err(_) if cfg!(windows) && start.elapsed() < Duration::from_secs(10) => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(error) => panic!("cannot empty the test's Lulu home: {error}"),
        }
    }
}

impl Fx {
    fn new() -> Self {
        let turn = TURN.lock().recover_poisoned();
        // Whatever an earlier test left (one that failed half-way included)
        // goes, so each test starts from an empty Lulu home.
        for folder in ["skills", "plugins"] {
            empty(&lulu_home().join(folder));
        }
        let workspace = TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let io = LocalIo::with_workspace(vec![workspace.path().to_path_buf()])
            .expect("a workspace root")
            .without_sandbox();
        Self {
            _turn: turn,
            dirs: vec![workspace.path().to_path_buf()],
            home: StorageDirs::at(lulu_home()),
            plugins: Arc::new(
                PluginsCapability::with_storage(StorageDirs::at(lulu_home())).without_sandbox(),
            ),
            skills: Arc::new(SkillsCapability::default()),
            mcp: McpCapability::shared(),
            io: Arc::new(io),
            workspace,
        }
    }

    fn dir(&self, project: bool, name: &str) -> PathBuf {
        if project {
            // Joined by parts, as lulu spells the folder: the key it is
            // switched by.
            self.workspace
                .path()
                .join(".lulu")
                .join("plugins")
                .join(name)
        } else {
            lulu_home().join("plugins").join(name)
        }
    }

    fn data(&self, name: &str) -> PathBuf {
        lulu_home().join("plugins/data").join(name)
    }

    /// A plugin `name` with one skill named `<name>-skill` and no hook or
    /// server.
    fn skill_plugin(&self, project: bool, name: &str) -> PathBuf {
        let dir = self.dir(project, name);
        std::fs::create_dir_all(&dir).unwrap();
        write(
            &dir,
            "plugin.json",
            &json!({ "$schema": SCHEMA, "name": name }),
        );
        let skill = format!("{name}-skill");
        std::fs::create_dir_all(dir.join("skills").join(&skill)).unwrap();
        std::fs::write(
            dir.join("skills").join(&skill).join("SKILL.md"),
            format!("---\nname: {skill}\ndescription: from {name}\n---\nbody\n"),
        )
        .unwrap();
        dir
    }

    /// A plugin `name` with all three parts: a skill, a `before_tool` hook
    /// that refuses `bash`, and a stdio MCP server.
    fn full_plugin(&self, project: bool, name: &str) -> PathBuf {
        let dir = self.skill_plugin(project, name);
        std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        write(
            &dir,
            "dev.lulu/hooks.json",
            &json!({
                "protocol": 1,
                "hooks": {
                    "before_tool": { "command": ["./dev.lulu/hook", "deny_tool", "bash"] }
                }
            }),
        );
        support::place_program(HOOK, &dir.join("dev.lulu/hook"));
        support::place_program(SERVER, &dir.join("bin/server"));
        write(
            &dir,
            "mcp.json",
            &json!({
                "$schema": MCP_SCHEMA,
                "mcpServers": {
                    "local": {
                        "type": "stdio",
                        "command": "./bin/server",
                        "args": ["serve", "${PLUGIN_DATA}"]
                    }
                }
            }),
        );
        dir
    }

    fn place<'a>(&'a self, cfg: &'a Config) -> Place<'a> {
        Place {
            config: cfg,
            home: self.home.clone(),
            profile: Profile::Off,
            workspace_dirs: &self.dirs,
            skill_names: Some(&capability_skills::skill_names),
        }
    }

    fn run(&self, command: Command, cfg: &Config) -> PluginFormNext {
        ops::run(command, &self.place(cfg))
    }

    /// Trust `name` as a person does: it asks, and the answer is yes.
    fn trusted(&self, name: &str, cfg: &mut Config) -> Saved {
        let ask = self.asked_to_trust(name, cfg);
        saved(ask.confirm(&self.place(cfg)), cfg)
    }

    /// The question `/plugins trust <name>` asks.
    fn asked_to_trust(&self, name: &str, cfg: &Config) -> TrustAsk {
        let step = self.run(trust(name, true), cfg);
        let PluginFormNext::AskTrust(ask) = step else {
            panic!("a trust asks first, got {step:?}");
        };
        ask
    }

    /// One assembly of the agent, as a reload does: registered in `lulu`'s
    /// order, plugins last.
    fn build(&self, cfg: &Config) -> AgentBundle {
        agent::AgentBuilder::new()
            .config(cfg.clone())
            .own_model(Arc::new(NoModel))
            .storage(StorageDirs::at(lulu_home()))
            .capability_arc(self.io.clone())
            .capability_arc(self.skills.clone())
            .capability_arc(self.mcp.clone())
            .capability_arc(self.plugins.clone())
            .build()
            .expect("the agent builds")
    }

    fn skill_names(&self, bundle: &AgentBundle) -> Vec<String> {
        let ctx = bundle.session_context("s");
        let mut names: Vec<String> = self
            .skills
            .dynamic_slash_commands(&ctx)
            .into_iter()
            .map(|spec| spec.name)
            .collect();
        names.sort();
        names
    }

    fn found(&self, cfg: &Config) -> Vec<Found> {
        self.place(cfg).found()
    }

    fn state(&self, cfg: &Config, name: &str) -> PluginState {
        let found = self.found(cfg);
        let entry = ops::find(&found, name).unwrap();
        state_of(entry, &cfg.plugins_off(), &cfg.plugins_trusted_pins())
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

    fn server_tools(&self) -> Vec<String> {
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

    /// What the plugins' `before_tool` gates say about a `bash` call.
    async fn bash_gate(&self, bundle: &AgentBundle) -> ToolGate {
        let ctx = bundle.session_context("s");
        self.plugins
            .before_tool(&ctx, "bash", false, &mut json!({"command": "true"}))
            .await
    }
}

fn write(dir: &Path, relative: &str, value: &Value) {
    std::fs::write(dir.join(relative), value.to_string()).unwrap();
}

fn saved(step: PluginFormNext, cfg: &mut Config) -> Saved {
    let PluginFormNext::Save(saved) = step else {
        panic!("expected a save, got {step:?}");
    };
    for change in &saved.changes {
        change.apply(cfg);
    }
    saved
}

fn switch(name: &str, on: bool) -> Command {
    Command::Switch {
        name: name.to_owned(),
        on,
    }
}

fn trust(name: &str, trust: bool) -> Command {
    Command::Trust {
        name: name.to_owned(),
        trust,
    }
}

fn remove(name: &str) -> Command {
    Command::Remove(name.to_owned())
}
