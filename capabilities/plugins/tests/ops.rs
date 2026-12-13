//! `/plugins` through its one flow, `capability_plugins::ops`, and through the
//! real bundle assembly: every command, every refusal, and the proof that
//! switching a plugin stops its hooks, its skills and its servers in one step.
//!
//! Nothing here reads or writes the developer's own folders: the Lulu home is
//! a temporary folder, the workspaces are others, and every config uses the
//! `off` profile.
#![cfg(unix)]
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
use capability_plugins::ops::{self, Change, Command, Place, Removal, Saved, Step};
use capability_plugins::{
    content_hash, state_of, Found, Outcome, PluginState, PluginsCapability, PluginsConfigExt as _,
    Scope,
};
use capability_skills::SkillsCapability;
use config::{Config, Profile, StorageDirs};
use model::{CompletionRequest, Model};
use serde_json::{json, Value};
use tempfile::TempDir;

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
    workspace: TempDir,
    dirs: Vec<PathBuf>,
    skills: Arc<SkillsCapability>,
    mcp: Arc<McpCapability>,
    plugins: Arc<PluginsCapability>,
    io: Arc<LocalIo>,
}

impl Fx {
    fn new() -> Self {
        let turn = TURN.lock().recover_poisoned();
        // Whatever an earlier test left (one that failed half-way included)
        // goes, so each test starts from an empty Lulu home.
        for folder in ["skills", "plugins"] {
            match std::fs::remove_dir_all(lulu_home().join(folder)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => panic!("cannot empty the test's Lulu home: {error}"),
            }
        }
        let workspace = TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        let io = LocalIo::with_workspace(vec![workspace.path().to_path_buf()])
            .expect("a workspace root")
            .without_sandbox();
        Self {
            _turn: turn,
            dirs: vec![workspace.path().to_path_buf()],
            plugins: Arc::new(
                PluginsCapability::with_storage(StorageDirs::at(lulu_home())).without_sandbox(),
            ),
            skills: Arc::new(SkillsCapability::default()),
            mcp: capability_mcp::register(),
            io: Arc::new(io),
            workspace,
        }
    }

    fn dir(&self, project: bool, name: &str) -> PathBuf {
        if project {
            self.workspace.path().join(".lulu/plugins").join(name)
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
        // A link, not a copy, as in turns.rs: a file this process wrote can be
        // open for writing in a child forked and not yet exec'd, and running it
        // then fails with "Text file busy".
        std::fs::hard_link(HOOK, dir.join("dev.lulu/hook")).unwrap();
        std::fs::hard_link(SERVER, dir.join("bin/server")).unwrap();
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
            profile: Profile::Off,
            workspace_dirs: &self.dirs,
            skill_names: Some(capability_skills::skill_names),
        }
    }

    fn run(&self, command: Command, cfg: &Config) -> Step {
        ops::run(command, &self.place(cfg))
    }

    /// One assembly of the agent, as a reload does: registered in `lulu`'s
    /// order, plugins last.
    fn build(&self, cfg: &Config) -> AgentBundle {
        agent::AgentBuilder::new()
            .config(cfg.clone())
            .model_impl(Arc::new(NoModel))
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

fn saved(step: Step, cfg: &mut Config) -> Saved {
    let Step::Save(saved) = step else {
        panic!("expected a save, got {step:?}");
    };
    for change in &saved.changes {
        change.apply(cfg);
    }
    saved
}

fn refused(step: Step) -> String {
    let Step::Refuse(words) = step else {
        panic!("expected a refusal, got {step:?}");
    };
    words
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

#[test]
fn the_forms_of_plugins_are_read_and_anything_else_is_the_filter() {
    assert_eq!(ops::parse(""), Command::Open(String::new()));
    assert_eq!(ops::parse("  "), Command::Open(String::new()));
    assert_eq!(ops::parse("reload"), Command::Reload);
    assert_eq!(ops::parse("RELOAD"), Command::Reload);
    assert_eq!(ops::parse("reload now"), Command::Usage);
    assert_eq!(ops::parse("note"), Command::Open("note".to_owned()));
    assert_eq!(
        ops::parse("two words"),
        Command::Open("two words".to_owned())
    );
    assert_eq!(ops::parse("on notes"), switch("notes", true));
    assert_eq!(ops::parse("off notes"), switch("notes", false));
    assert_eq!(ops::parse("trust notes"), trust("notes", true));
    assert_eq!(ops::parse("untrust notes"), trust("notes", false));
    assert_eq!(ops::parse("remove notes"), remove("notes"));
    for malformed in ["on", "off a b", "trust", "untrust a b", "remove"] {
        assert_eq!(ops::parse(malformed), Command::Usage, "{malformed}");
    }
}

#[test]
fn open_and_usage_change_nothing() {
    let fx = Fx::new();
    let cfg = config();
    assert_eq!(
        fx.run(Command::Open("note".to_owned()), &cfg),
        Step::Open("note".to_owned())
    );
    assert_eq!(refused(fx.run(Command::Usage, &cfg)), ops::USAGE);
}

#[test]
fn every_form_refuses_a_name_no_plugin_has() {
    let fx = Fx::new();
    let cfg = config();
    for command in [
        switch("nope", true),
        switch("nope", false),
        trust("nope", true),
        trust("nope", false),
        remove("nope"),
    ] {
        assert_eq!(
            refused(fx.run(command, &cfg)),
            ops::unknown("nope"),
            "nothing is listed"
        );
    }
}

/// A global plugin is always trusted: there is no pin to give or take, and
/// the form says so.
#[test]
fn a_global_plugin_cannot_be_trusted_or_untrusted() {
    let fx = Fx::new();
    fx.skill_plugin(false, "global-one");
    let cfg = config();
    let words = refused(fx.run(trust("global-one", true), &cfg));
    assert!(words.contains("always trusted"), "{words}");
    let words = refused(fx.run(trust("global-one", false), &cfg));
    assert!(
        words.contains("always trusted") && words.contains("cannot be untrusted"),
        "{words}"
    );
}

/// A project plugin a global one shadows does nothing and cannot be switched;
/// a name lands on the plugin that runs, the global one.
#[test]
fn a_shadowed_plugin_cannot_be_switched() {
    let fx = Fx::new();
    let global = fx.skill_plugin(false, "twin");
    fx.skill_plugin(true, "twin");
    let cfg = config();

    let found = fx.found(&cfg);
    let shadowed = found
        .iter()
        .find(|entry| matches!(entry.outcome, Outcome::Shadowed))
        .expect("the project twin is shadowed");
    assert_eq!(shadowed.scope, Scope::Project);
    for on in [true, false] {
        let words = ops::switch_found(shadowed, on).unwrap_err();
        assert!(words.contains("shadowed by a global plugin"), "{words}");
    }

    // By name, the form reaches the one that runs.
    let mut cfg = cfg;
    saved(fx.run(switch("twin", false), &cfg), &mut cfg);
    assert_eq!(
        cfg.plugins_off(),
        [global.display().to_string()].into(),
        "the global twin was switched, the shadowed one untouched"
    );
}

/// A plugin the loader rejected has nothing to trust or switch.
#[test]
fn a_rejected_plugin_cannot_be_switched_or_trusted() {
    let fx = Fx::new();
    let broken = fx.dir(false, "broken");
    std::fs::create_dir_all(&broken).unwrap();
    std::fs::write(broken.join("plugin.json"), "{ not json").unwrap();
    let cfg = config();
    let words = refused(fx.run(switch("broken", false), &cfg));
    assert!(
        words.contains("rejected") && words.contains("nothing to switch"),
        "{words}"
    );
    let words = refused(fx.run(trust("broken", true), &cfg));
    assert!(
        words.contains("rejected") && words.contains("cannot be trusted"),
        "{words}"
    );
    assert_eq!(fx.state(&cfg, "broken"), PluginState::Unsupported);
    // Its folder can still be removed: it is a plugin folder in a plugin root.
    assert!(matches!(fx.run(remove("broken"), &cfg), Step::Ask(_)));
}

#[test]
fn trust_and_untrust_pin_and_unpin_a_project_plugin_and_its_skills_follow() {
    let fx = Fx::new();
    let dir = fx.skill_plugin(true, "proj");
    let mut cfg = config();
    assert_eq!(fx.state(&cfg, "proj"), PluginState::Untrusted);

    let trusted = saved(fx.run(trust("proj", true), &cfg), &mut cfg);
    assert_eq!(
        trusted.changes,
        [Change::Pin {
            key: format!("{}:proj", fx.workspace.path().display()),
            hash: content_hash(&dir).unwrap(),
        }]
    );
    assert!(
        trusted.words.starts_with("Trusted plugin proj"),
        "{}",
        trusted.words
    );
    assert!(
        trusted
            .words
            .contains("Reloaded skills: 1 added, 0 removed."),
        "{}",
        trusted.words
    );
    assert_eq!(fx.state(&cfg, "proj"), PluginState::On);

    let untrusted = saved(fx.run(trust("proj", false), &cfg), &mut cfg);
    assert!(
        untrusted.words.contains("asks before it loads again"),
        "{}",
        untrusted.words
    );
    assert!(
        untrusted
            .words
            .contains("Reloaded skills: 0 added, 1 removed."),
        "{}",
        untrusted.words
    );
    assert_eq!(fx.state(&cfg, "proj"), PluginState::Untrusted);
    assert!(cfg.plugins_trusted_pins().is_empty());
}

#[test]
fn switching_writes_the_off_list_and_the_skills_words_follow() {
    let fx = Fx::new();
    let dir = fx.skill_plugin(false, "notes");
    let mut cfg = config();
    let key = dir.display().to_string();

    let off = saved(fx.run(switch("notes", false), &cfg), &mut cfg);
    assert_eq!(off.changes, [Change::Off { key: key.clone() }]);
    assert!(
        off.words.starts_with("Plugin notes is off"),
        "{}",
        off.words
    );
    assert!(
        off.words.contains("Reloaded skills: 0 added, 1 removed."),
        "{}",
        off.words
    );
    assert_eq!(cfg.plugins_off(), [key.clone()].into());
    assert_eq!(fx.state(&cfg, "notes"), PluginState::Off);

    let on = saved(fx.run(switch("notes", true), &cfg), &mut cfg);
    assert_eq!(on.changes, [Change::On { key }]);
    assert!(on.words.starts_with("Plugin notes is on."), "{}", on.words);
    assert!(
        on.words.contains("Reloaded skills: 1 added, 0 removed."),
        "{}",
        on.words
    );
    assert!(cfg.plugins_off().is_empty());
}

/// A client that counts no skills (no skills capability is built) gets the
/// same change, and words that leave the skills out.
#[test]
fn without_a_skills_count_the_words_leave_the_skills_out() {
    let fx = Fx::new();
    let dir = fx.skill_plugin(false, "notes");
    let cfg = config();
    let place = Place {
        skill_names: None,
        ..fx.place(&cfg)
    };
    let Step::Save(off) = ops::run(switch("notes", false), &place) else {
        panic!("a switch saves");
    };
    assert_eq!(
        off.changes,
        [Change::Off {
            key: dir.display().to_string()
        }]
    );
    assert_eq!(
        off.words,
        "Plugin notes is off: its hooks, skills and servers stop; its folder and data stay."
    );
}

#[test]
fn switching_an_untrusted_project_plugin_on_says_it_still_asks() {
    let fx = Fx::new();
    fx.skill_plugin(true, "proj");
    let mut cfg = config();
    saved(fx.run(switch("proj", false), &cfg), &mut cfg);
    let on = saved(fx.run(switch("proj", true), &cfg), &mut cfg);
    assert!(
        on.words.contains("untrusted") && on.words.contains("/plugins trust proj"),
        "{}",
        on.words
    );
    assert!(
        on.words.contains("Reloaded skills: 0 added, 0 removed."),
        "an untrusted plugin adds no skill: {}",
        on.words
    );
}

#[test]
fn reload_says_what_it_found() {
    let fx = Fx::new();
    fx.skill_plugin(false, "notes");
    fx.skill_plugin(true, "proj");
    let cfg = config();
    let Step::Save(saved) = fx.run(Command::Reload, &cfg) else {
        panic!("a reload saves");
    };
    assert!(saved.changes.is_empty(), "a reload writes nothing");
    assert_eq!(saved.words, "Reloaded plugins: 2 found, 1 on.");
}

/// A removal asks first, removes the folder and only the folder (its data
/// stays), clears its config, and the skills words say what went.
#[test]
fn remove_asks_first_deletes_the_folder_and_keeps_the_data() {
    let fx = Fx::new();
    let dir = fx.skill_plugin(true, "proj");
    let mut cfg = config();
    saved(fx.run(trust("proj", true), &cfg), &mut cfg);
    saved(fx.run(switch("proj", false), &cfg), &mut cfg);
    saved(fx.run(switch("proj", true), &cfg), &mut cfg);
    std::fs::create_dir_all(fx.data("proj")).unwrap();
    std::fs::write(fx.data("proj").join("state"), "kept").unwrap();

    let Step::Ask(removal) = fx.run(remove("proj"), &cfg) else {
        panic!("a removal asks first");
    };
    assert_eq!(removal.question, ops::remove_question("proj"));
    assert_eq!(removal.detail, ".lulu/plugins");
    assert!(
        dir.join("plugin.json").exists(),
        "nothing goes before the yes"
    );

    let gone = saved(removal.confirm(&fx.place(&cfg)), &mut cfg);
    assert!(!dir.exists(), "its folder is gone");
    assert!(
        gone.words.starts_with("Removed plugin proj."),
        "{}",
        gone.words
    );
    assert!(gone.words.contains("Its data stays in"), "{}", gone.words);
    assert!(
        gone.words.contains("Reloaded skills: 0 added, 1 removed."),
        "{}",
        gone.words
    );
    assert_eq!(
        std::fs::read_to_string(fx.data("proj").join("state")).unwrap(),
        "kept",
        "PLUGIN_DATA is kept"
    );
    assert!(cfg.plugins_off().is_empty() && cfg.plugins_trusted_pins().is_empty());
    assert_eq!(refused(fx.run(remove("proj"), &cfg)), ops::unknown("proj"));
}

/// A yes removes the plugin the question named, by its folder: a removal for
/// a folder that is not listed, or not a plugin folder of a plugin root, removes
/// nothing.
#[test]
fn remove_never_touches_a_folder_outside_a_plugin_root() {
    let fx = Fx::new();
    fx.skill_plugin(false, "real");
    let cfg = config();
    let outside = TempDir::new().unwrap();
    let victim = outside.path().join("real");
    std::fs::create_dir_all(&victim).unwrap();
    std::fs::write(victim.join("precious"), "x").unwrap();

    // A removal built by hand for a folder the list does not hold.
    let forged = Removal {
        name: "real".to_owned(),
        dir: victim.clone(),
        question: String::new(),
        detail: String::new(),
    };
    let words = refused(forged.confirm(&fx.place(&cfg)));
    assert!(words.contains("nothing was removed"), "{words}");
    assert!(victim.join("precious").exists());

    // `of` refuses a folder outside every plugin root, the data folder, and
    // a plugin folder that is a link.
    let roots = capability_plugins::Roots::lulu(&fx.dirs);
    let stray = Found {
        name: "real".to_owned(),
        dir: victim.clone(),
        scope: Scope::Global,
        outcome: Outcome::Shadowed,
    };
    let words = Removal::of(&stray, &roots).unwrap_err();
    assert!(words.contains("not a folder lulu can remove"), "{words}");
    let data = Found {
        name: "data".to_owned(),
        dir: lulu_home().join("plugins/data"),
        scope: Scope::Global,
        outcome: Outcome::Shadowed,
    };
    assert!(Removal::of(&data, &roots).is_err());
    let link = lulu_home().join("plugins/linked");
    std::os::unix::fs::symlink(&victim, &link).unwrap();
    let linked = Found {
        name: "linked".to_owned(),
        dir: link,
        scope: Scope::Global,
        outcome: Outcome::Shadowed,
    };
    assert!(Removal::of(&linked, &roots).is_err());
    assert!(victim.join("precious").exists());
}

/// A trusted project plugin whose hook file changed is untrusted after the
/// next scan, and a reload says so.
#[test]
fn a_changed_hook_file_flips_a_trusted_project_plugin_to_untrusted_on_reload() {
    let fx = Fx::new();
    let dir = fx.full_plugin(true, "proj");
    let mut cfg = config();
    saved(fx.run(trust("proj", true), &cfg), &mut cfg);
    fx.plugins.bind_resources(
        &capabilities_core::CapabilityResources::new(None).with_workspace_dirs(fx.dirs.clone()),
    );
    fx.plugins.configure(&cfg);
    let found = fx.plugins.found();
    assert_eq!(fx.plugins.state_of(&found[0]), PluginState::On);

    // The hook file is edited (a longer timeout).
    write(
        &dir,
        "dev.lulu/hooks.json",
        &json!({
            "protocol": 1,
            "hooks": {
                "before_tool": {
                    "command": ["./dev.lulu/hook", "deny_tool", "bash"],
                    "timeout_ms": 9000
                }
            }
        }),
    );

    // The reload form says which plugin changed...
    let Step::Save(reloaded) = fx.run(Command::Reload, &cfg) else {
        panic!("a reload saves");
    };
    assert!(
        reloaded.words.contains("proj changed since you trusted it"),
        "{}",
        reloaded.words
    );
    // ...and the scan it triggers leaves it untrusted, on the rows too.
    fx.plugins.configure(&cfg);
    let found = fx.plugins.found();
    assert_eq!(fx.plugins.state_of(&found[0]), PluginState::Untrusted);
    assert_eq!(fx.state(&cfg, "proj"), PluginState::Untrusted);
    let rows = fx.plugins.status_rows(&CapabilityContext::detached());
    assert!(
        rows.iter()
            .any(|row| row.field == "plugin proj (project)" && row.value.starts_with("untrusted")),
        "{rows:?}"
    );

    // Trusting it again pins the new content.
    saved(fx.run(trust("proj", true), &cfg), &mut cfg);
    assert_eq!(fx.state(&cfg, "proj"), PluginState::On);
}

/// `/plugins off <name>` is one step for all three parts: in the very rebuild
/// that carries the switch, the hooks are gone, the skills are gone, and the
/// server is closed; `on` brings them back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn off_stops_the_hooks_the_skills_and_the_servers_in_one_step() {
    let fx = Fx::new();
    fx.full_plugin(false, "bundle");
    let mut cfg = config();

    let bundle = fx.build(&cfg);
    fx.settled();
    assert!(
        matches!(fx.bash_gate(&bundle).await, ToolGate::Deny { .. }),
        "the plugin's hook refuses bash"
    );
    assert_eq!(fx.skill_names(&bundle), ["bundle-skill"]);
    assert_eq!(
        fx.server_tools(),
        [
            "mcp__bundle__local__getenv",
            "mcp__bundle__local__lookup",
            "mcp__bundle__local__search_fixture",
            "mcp__bundle__local__where"
        ]
    );

    let off = saved(fx.run(switch("bundle", false), &cfg), &mut cfg);
    assert!(
        off.words.contains("Reloaded skills: 0 added, 1 removed."),
        "{}",
        off.words
    );
    let bundle = fx.build(&cfg);
    assert!(
        matches!(fx.bash_gate(&bundle).await, ToolGate::Proceed),
        "no hook runs"
    );
    assert!(fx.skill_names(&bundle).is_empty(), "no skill is offered");
    assert!(fx.server_tools().is_empty(), "no server tool is offered");
    fx.settled();
    assert!(fx.mcp.server_statuses().is_empty(), "no server runs");

    let on = saved(fx.run(switch("bundle", true), &cfg), &mut cfg);
    assert!(
        on.words.contains("Reloaded skills: 1 added, 0 removed."),
        "{}",
        on.words
    );
    let bundle = fx.build(&cfg);
    fx.settled();
    assert!(matches!(fx.bash_gate(&bundle).await, ToolGate::Deny { .. }));
    assert_eq!(fx.skill_names(&bundle), ["bundle-skill"]);
    assert_eq!(fx.server_tools().len(), 4);
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// Trust and untrust reach all three parts of a project plugin the same way.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn trust_and_untrust_reach_the_hooks_the_skills_and_the_servers_in_one_step() {
    let fx = Fx::new();
    fx.full_plugin(true, "proj");
    let mut cfg = config();

    let bundle = fx.build(&cfg);
    fx.settled();
    assert!(matches!(fx.bash_gate(&bundle).await, ToolGate::Proceed));
    assert!(fx.skill_names(&bundle).is_empty());
    assert!(fx.server_tools().is_empty());

    saved(fx.run(trust("proj", true), &cfg), &mut cfg);
    let bundle = fx.build(&cfg);
    fx.settled();
    assert!(matches!(fx.bash_gate(&bundle).await, ToolGate::Deny { .. }));
    assert_eq!(fx.skill_names(&bundle), ["proj-skill"]);
    assert_eq!(fx.server_tools().len(), 4);

    saved(fx.run(trust("proj", false), &cfg), &mut cfg);
    let bundle = fx.build(&cfg);
    assert!(matches!(fx.bash_gate(&bundle).await, ToolGate::Proceed));
    assert!(fx.skill_names(&bundle).is_empty());
    assert!(fx.server_tools().is_empty());
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// Removing a plugin through the form and rebuilding leaves none of its
/// three parts, and the skills words say what went.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn remove_takes_the_three_parts_with_the_folder() {
    let fx = Fx::new();
    fx.full_plugin(false, "bundle");
    let mut cfg = config();
    let _bundle = fx.build(&cfg);
    fx.settled();
    assert_eq!(fx.server_tools().len(), 4);

    let Step::Ask(removal) = fx.run(remove("bundle"), &cfg) else {
        panic!("a removal asks first");
    };
    let gone = saved(removal.confirm(&fx.place(&cfg)), &mut cfg);
    assert!(
        gone.words.contains("Reloaded skills: 0 added, 1 removed."),
        "{}",
        gone.words
    );
    let bundle = fx.build(&cfg);
    assert!(matches!(fx.bash_gate(&bundle).await, ToolGate::Proceed));
    assert!(fx.skill_names(&bundle).is_empty());
    assert!(fx.server_tools().is_empty());
    assert!(
        fx.data("bundle").is_dir(),
        "the plugin's data folder stays after its removal"
    );
    fx.mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// The capability's own `/plugins` (a run with no client of its own) lists
/// the plugins and reloads; the forms that change one are the clients'.
#[tokio::test]
async fn the_capabilitys_slash_command_lists_reloads_and_leaves_the_forms_to_clients() {
    use capabilities_core::SlashOutcome;
    let fx = Fx::new();
    fx.skill_plugin(false, "notes");
    fx.skill_plugin(true, "proj");
    let cfg = config();
    let bundle = fx.build(&cfg);
    let ctx = bundle.session_context("s");
    let say = |outcome: SlashOutcome| match outcome {
        SlashOutcome::SysMsg(text) => text,
        other => panic!("a message, got {other:?}"),
    };

    assert_eq!(fx.plugins.slash_commands()[0].name, "plugins");
    let list = say(fx.plugins.handle_slash("plugins", "", &ctx).await);
    assert!(
        list.contains("| notes |") && list.contains("| on |"),
        "{list}"
    );
    assert!(
        list.contains("| proj |") && list.contains("| untrusted |"),
        "{list}"
    );
    assert!(list.contains(".lulu/plugins"), "{list}");
    let filtered = say(fx.plugins.handle_slash("plugins", "pro", &ctx).await);
    assert!(
        filtered.contains("| proj |") && !filtered.contains("| notes |"),
        "{filtered}"
    );
    let none = say(fx.plugins.handle_slash("plugins", "zzz", &ctx).await);
    assert!(none.contains("No plugin has"), "{none}");

    fx.skill_plugin(false, "late");
    let reloaded = say(fx.plugins.handle_slash("plugins", "reload", &ctx).await);
    assert_eq!(reloaded, "Reloaded plugins: 3 found, 2 on.");

    let elsewhere = say(fx.plugins.handle_slash("plugins", "off notes", &ctx).await);
    assert!(elsewhere.starts_with("Usage: /plugins"), "{elsewhere}");
    assert!(matches!(
        fx.plugins.handle_slash("other", "", &ctx).await,
        SlashOutcome::Unhandled
    ));
}
