//! A plugin's skills through the real bundle assembly.
//!
//! `capability-skills` and `capability-plugins` never depend on each other:
//! the plugins contribute a resource, bundle assembly binds it, and skills
//! reads it when it configures. The plugins capability is registered last, so
//! it configures after skills. These tests build the agent for real and flip
//! the plugin's switch and trust between rebuilds, to show a change reaches
//! the skills in the same rebuild that carries it.
//!
//! Nothing here reads or writes the developer's own folders: the Lulu home is
//! a temporary folder, and every config uses the `off` profile, which reads no
//! other agent's folder (`~/.claude/skills` and the like).
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests: a failed step should fail the test loudly"
)]

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use agent::AgentBundle;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{CapabilityContext, SlashCommands, SlashOutcome};
use capability_io::LocalIo;
use capability_plugins::{
    content_hash, session_skill_roots, PluginsCapability, PluginsConfigExt as _,
};
use capability_skills::SkillsCapability;
use config::{Config, Profile, StorageDirs};
use model::{CompletionRequest, Model};
use serde_json::json;
use tempfile::TempDir;

const SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";

/// The Lulu home of this test process: a temporary folder, never the
/// developer's `~/.lulu`. A process picks its Lulu home once, so the tests of
/// this file share it, take turns ([`TURN`]) and each starts it empty.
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

/// A config that reads lulu's own folders and no other agent's.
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
    home: TempDir,
    workspace: TempDir,
    skills: Arc<SkillsCapability>,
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
        let home = TempDir::new().unwrap();
        let workspace = TempDir::new().unwrap();
        let io = LocalIo::with_workspace(vec![workspace.path().to_path_buf()])
            .expect("a workspace root")
            .without_sandbox();
        Self {
            _turn: turn,
            // A test binary cannot be the sandbox's launcher.
            plugins: Arc::new(
                PluginsCapability::with_storage(StorageDirs::at(home.path())).without_sandbox(),
            ),
            skills: Arc::new(SkillsCapability::default()),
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

    fn plugin(&self, project: bool, name: &str, skills: &[&str]) -> PathBuf {
        let dir = self.plugin_dir(project, name);
        write_plugin(&dir, name, skills);
        dir
    }

    /// One assembly of the agent, as a reload does: the same capabilities,
    /// configured again under `cfg`. Registered in `lulu`'s order: skills
    /// before plugins, which is last.
    fn build(&self, cfg: &Config) -> AgentBundle {
        agent::AgentBuilder::new()
            .config(cfg.clone())
            .own_model(Arc::new(NoModel))
            .storage(StorageDirs::at(self.home.path()))
            .capability_arc(self.io.clone())
            .capability_arc(self.skills.clone())
            .capability_arc(self.plugins.clone())
            .build()
            .expect("the agent builds")
    }

    /// The skill names the session sees, by its commands.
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
}

/// A plugin `name` in `dir` with one valid skill per name in `skills`.
fn write_plugin(dir: &Path, name: &str, skills: &[&str]) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        json!({ "$schema": SCHEMA, "name": name }).to_string(),
    )
    .unwrap();
    for skill in skills {
        let folder = dir.join("skills").join(skill);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(
            folder.join("SKILL.md"),
            format!("---\nname: {skill}\ndescription: {skill} from {name}\n---\nbody\n"),
        )
        .unwrap();
    }
}

/// Everything under test in one place: a plugin turned off or on, trusted or
/// not, reaches the skills in the rebuild that carries it.
#[test]
fn a_plugin_toggle_and_its_trust_reach_the_skills_in_the_same_rebuild() {
    let fixture = Fx::new();
    let global = fixture.plugin(false, "notes", &["alpha", "beta"]);
    let project = fixture.plugin(true, "proj", &["gamma"]);
    let mut cfg = config();

    // A global plugin's skills load; a project plugin's wait for its pin.
    let bundle = fixture.build(&cfg);
    assert_eq!(fixture.skill_names(&bundle), ["alpha", "beta"]);

    // Trusted (pinned to its content), the project plugin's skills load.
    cfg.set_plugin_trust_pin(
        format!("{}:proj", fixture.workspace.path().display()),
        content_hash(&project).unwrap(),
    );
    let bundle = fixture.build(&cfg);
    assert_eq!(fixture.skill_names(&bundle), ["alpha", "beta", "gamma"]);

    // Off: the next rebuild has none of the plugin's skills, though plugins
    // configures after skills.
    cfg.set_plugin_on(&global.display().to_string(), false);
    let bundle = fixture.build(&cfg);
    assert_eq!(fixture.skill_names(&bundle), ["gamma"]);

    // On again: they are back in that rebuild.
    cfg.set_plugin_on(&global.display().to_string(), true);
    let bundle = fixture.build(&cfg);
    assert_eq!(fixture.skill_names(&bundle), ["alpha", "beta", "gamma"]);

    // A change to the project plugin drops its pin: its skills go.
    std::fs::write(project.join("note.txt"), "changed").unwrap();
    let bundle = fixture.build(&cfg);
    assert_eq!(fixture.skill_names(&bundle), ["alpha", "beta"]);

    // The plugins capability switched off as a whole: the agent loads no
    // plugin, so no plugin's skill either.
    cfg.capabilities
        .entry("plugins".to_string())
        .or_default()
        .enabled = false;
    let bundle = fixture.build(&cfg);
    assert!(fixture.skill_names(&bundle).is_empty());
}

/// `/skills reload` after a plugin was added to disk reads it, and says so.
#[test]
fn a_reload_finds_a_plugin_added_since_the_last_build() {
    let fixture = Fx::new();
    let bundle = fixture.build(&config());
    assert!(fixture.skill_names(&bundle).is_empty());

    fixture.plugin(false, "late", &["fresh"]);
    let ctx: CapabilityContext = bundle.session_context("s");
    let SlashOutcome::SysMsg(said) =
        futures::executor::block_on(fixture.skills.run_slash("skills", "reload", &ctx))
    else {
        panic!("a reload says what changed");
    };
    assert!(
        said.contains("Reloaded skills: 1 added, 0 removed"),
        "{said}"
    );
    assert_eq!(fixture.skill_names(&bundle), ["fresh"]);
}

/// A plugin with one valid skill, one with a bad name and a skill nested two
/// levels down loads exactly the valid one, and the report is on the plugin.
#[test]
fn only_the_valid_skill_of_a_plugin_loads() {
    let fixture = Fx::new();
    let dir = fixture.plugin(false, "mixed", &["good"]);
    let bad = dir.join("skills/bad");
    std::fs::create_dir_all(&bad).unwrap();
    std::fs::write(
        bad.join("SKILL.md"),
        "---\nname: not-bad\ndescription: x\n---\nb\n",
    )
    .unwrap();
    let nested = dir.join("skills/group/deep");
    std::fs::create_dir_all(&nested).unwrap();
    std::fs::write(
        nested.join("SKILL.md"),
        "---\nname: deep\ndescription: x\n---\nb\n",
    )
    .unwrap();

    let bundle = fixture.build(&config());
    assert_eq!(fixture.skill_names(&bundle), ["good"]);
    let found = fixture.plugins.found();
    let plugin = found[0].plugin().unwrap();
    assert_eq!(plugin.skills, ["good"]);
    let reported: Vec<&str> = plugin
        .findings
        .iter()
        .filter(|finding| finding.component == capability_plugins::Component::Skills)
        .map(|finding| finding.message.as_str())
        .collect();
    assert_eq!(reported.len(), 1, "{reported:?}");
    assert!(reported[0].starts_with("skills/bad:"), "{reported:?}");
}

/// A global skill of lulu's own wins a name clash with a plugin's, and the
/// plugin's wins over a project skill.
#[test]
fn a_plugins_skill_loses_to_lulus_own_and_beats_a_project_skill() {
    let fixture = Fx::new();
    let own = lulu_home().join("skills/clash");
    std::fs::create_dir_all(&own).unwrap();
    std::fs::write(
        own.join("SKILL.md"),
        "---\nname: clash\ndescription: lulu's own\n---\nb\n",
    )
    .unwrap();
    fixture.plugin(false, "notes", &["clash", "shared"]);
    let project = fixture.workspace.path().join(".lulu/skills/shared");
    std::fs::create_dir_all(&project).unwrap();
    std::fs::write(
        project.join("SKILL.md"),
        "---\nname: shared\ndescription: the project's\n---\nb\n",
    )
    .unwrap();

    let bundle = fixture.build(&config());
    let ctx = bundle.session_context("s");
    let by_name: std::collections::HashMap<String, String> = fixture
        .skills
        .dynamic_slash_commands(&ctx)
        .into_iter()
        .map(|spec| (spec.name, spec.description))
        .collect();
    assert_eq!(by_name["clash"], "lulu's own");
    assert_eq!(by_name["shared"], "shared from notes");
}

/// What a frontend's skills sheet and `/skills` forms read is what the agent
/// reads: the plugins of Lulu's home and of the session's project, by the
/// same switch and trust, and none while the plugins capability is off.
#[test]
fn a_frontend_reads_the_plugin_roots_the_agent_reads() {
    let fixture = Fx::new();
    let home_plugin = lulu_home().join("plugins").join("notes");
    write_plugin(&home_plugin, "notes", &["one"]);
    let project = fixture.plugin(true, "proj", &["two"]);
    let dirs = [fixture.workspace.path().to_path_buf()];
    let names = |cfg: &Config| -> Vec<String> {
        session_skill_roots(cfg, &dirs)
            .into_iter()
            .map(|root| root.plugin)
            .collect()
    };
    let mut cfg = config();
    assert_eq!(names(&cfg), ["notes"], "the project plugin is not trusted");

    cfg.set_plugin_trust_pin(
        format!("{}:proj", fixture.workspace.path().display()),
        content_hash(&project).unwrap(),
    );
    assert_eq!(names(&cfg), ["notes", "proj"]);

    cfg.set_plugin_on(&home_plugin.display().to_string(), false);
    assert_eq!(names(&cfg), ["proj"]);

    cfg.capabilities
        .entry("plugins".to_string())
        .or_default()
        .enabled = false;
    assert!(names(&cfg).is_empty(), "the agent loads no plugin then");
}
