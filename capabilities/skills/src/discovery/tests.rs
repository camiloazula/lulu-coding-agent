//! The discovery's tests: the folders read, their order and kinds, and each root's limits.

use capabilities_core::workspace_fs::slash_spelled;

use super::*;
use crate::SkillsConfigExt as _;

fn write_at(dir: &Path, name: &str) {
    let skill = dir.join(name);
    std::fs::create_dir_all(&skill).unwrap();
    std::fs::write(
        skill.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {name}\n---\nbody\n"),
    )
    .unwrap();
}

/// What a folder is in a listing: its kind, whose it is, whether it is on.
fn listed(folders: &[SkillFolder]) -> Vec<(SkillRoot, Folder, bool)> {
    folders
        .iter()
        .map(|folder| (folder.kind, folder.folder.clone(), folder.on))
        .collect()
}

/// Off reads no convention folder by default, but lulu's own folders are
/// read under every profile: Off finds the workspace's `.lulu/skills`
/// and not its `.claude/skills`, which it lists as off.
#[test]
fn off_reads_lulus_folders_and_no_convention_folder() {
    crate::tests::scratch_home();
    let workspace = tempfile::TempDir::new().unwrap();
    write_at(&workspace.path().join(".claude/skills"), "a");
    write_at(&workspace.path().join(".lulu/skills"), "b");
    let dirs = [workspace.path().to_path_buf()];
    let cfg = Config::default();
    let folders = folders_for_profile(&cfg, Profile::Off, &dirs, &[]);
    let project: Vec<_> = folders
        .iter()
        .filter(|folder| folder.kind == SkillRoot::Project)
        .cloned()
        .collect();
    assert_eq!(
        listed(&project),
        [
            (SkillRoot::Project, Folder::Lulu, true),
            (SkillRoot::Project, Folder::Convention, false),
            (SkillRoot::Project, Folder::Convention, false),
            (SkillRoot::Project, Folder::Convention, false),
        ]
    );
    assert_eq!(folders[0].folder, Folder::Lulu);
    let found: Vec<(String, Folder)> = discover_for_profile(&cfg, Profile::Off, &dirs, &[])
        .into_iter()
        .filter(|skill| skill.root == SkillRoot::Project)
        .map(|skill| (skill.name, skill.folder))
        .collect();
    assert_eq!(found, [("b".to_string(), Folder::Lulu)]);
}

/// Lulu's project folder comes before the profile's: a skill of one name
/// in both is lulu's.
#[test]
fn a_lulu_skill_wins_a_name_clash_over_a_convention_skill() {
    crate::tests::scratch_home();
    let workspace = tempfile::TempDir::new().unwrap();
    write_at(&workspace.path().join(".claude/skills"), "same");
    write_at(&workspace.path().join(".lulu/skills"), "same");
    let dirs = [workspace.path().to_path_buf()];
    let same: Vec<Skill> = discover_for_profile(&Config::default(), Profile::Claude, &dirs, &[])
        .into_iter()
        .filter(|skill| skill.name == "same")
        .collect();
    assert_eq!(same.len(), 1);
    assert_eq!(same[0].folder, Folder::Lulu);
    assert!(same[0].dir.ends_with(".lulu/skills/same"));
}

/// A plugin's folder is read after every global folder a person fills
/// (lulu's, the convention's, the ones they added) and before every
/// project folder, so on a name clash the user's own global skill wins
/// and the plugin's beats a project's. Only paths are compared: nothing
/// of the real home is read.
#[test]
fn a_plugins_folder_comes_after_the_users_global_folders_and_before_the_projects() {
    crate::tests::scratch_home();
    let workspace = tempfile::TempDir::new().unwrap();
    let plugin = PluginSkillRoot {
        plugin: "notes".to_string(),
        plugin_dir: workspace.path().join("plugin"),
    };
    let dirs = [workspace.path().to_path_buf()];
    let mut cfg = Config::default();
    cfg.set_skill_folder(&crate::tests::absolute("/srv/shared-skills"), true);
    let folders: Vec<(SkillRoot, Folder)> =
        folders_for_profile(&cfg, Profile::Claude, &dirs, std::slice::from_ref(&plugin))
            .into_iter()
            .map(|folder| (folder.kind, folder.folder))
            .collect();
    let at = folders
        .iter()
        .position(|(_, folder)| *folder == Folder::Plugin("notes".to_string()))
        .unwrap();
    assert_eq!(folders[0], (SkillRoot::Global, Folder::Lulu));
    assert!(
        folders[1..at]
            .iter()
            .all(|(kind, folder)| *kind == SkillRoot::Global
                && matches!(folder, Folder::Convention | Folder::Added)),
        "{folders:?}"
    );
    assert_eq!(
        folders[at - 1],
        (SkillRoot::Global, Folder::Added),
        "the folders the user added come last of the global ones: {folders:?}"
    );
    assert!(
        folders[at + 1..]
            .iter()
            .all(|(kind, _)| *kind == SkillRoot::Project),
        "{folders:?}"
    );
}

/// A fixture of one home, one workspace and one of each convention's
/// skills in both, named by where they are.
struct Fixture {
    home: tempfile::TempDir,
    workspace: tempfile::TempDir,
}

impl Fixture {
    fn new() -> Self {
        crate::tests::scratch_home();
        let fixture = Self {
            home: tempfile::TempDir::new().unwrap(),
            workspace: tempfile::TempDir::new().unwrap(),
        };
        for (folder, name) in [
            (".agents/skills", "agents"),
            (".codex/skills", "codex"),
            (".claude/skills", "claude"),
        ] {
            write_at(&fixture.home.path().join(folder), &format!("home-{name}"));
            write_at(
                &fixture.workspace.path().join(folder),
                &format!("project-{name}"),
            );
        }
        fixture
    }

    /// The process's lulu home, and this fixture's folder as the user's.
    fn homes(&self) -> SkillHomes {
        SkillHomes {
            lulu: config::StorageDirs::lulu_home(),
            user: Some(self.home.path().to_path_buf()),
        }
    }

    fn dirs(&self) -> [PathBuf; 1] {
        [self.workspace.path().to_path_buf()]
    }

    fn roots(&self, cfg: &Config, profile: Profile) -> SkillRoots {
        roots_in(&self.homes(), cfg, profile, &self.dirs(), &[])
    }

    /// The names of the skills `profile` finds under `cfg`, lulu's own folders
    /// left out: the process shares one lulu home.
    fn names(&self, cfg: &Config, profile: Profile) -> Vec<String> {
        discover(&self.roots(cfg, profile))
            .into_iter()
            .filter(|skill| skill.folder != Folder::Lulu)
            .map(|skill| skill.name)
            .collect()
    }
}

/// Under the default Agents profile Claude's folders are listed and off,
/// and their skills are not found; switching one on finds them.
#[test]
fn another_profiles_folders_are_listed_off_until_the_user_switches_them_on() {
    let fixture = Fixture::new();
    let mut cfg = Config::default();
    let roots = fixture.roots(&cfg, Profile::Agents);
    let state: Vec<(Option<String>, bool)> = roots
        .roots
        .iter()
        .map(|root| (root.key.clone(), root.on))
        .collect();
    for (key, on) in [
        ("~/.agents/skills", true),
        ("~/.codex/skills", true),
        ("~/.claude/skills", false),
        (".agents/skills", true),
        (".codex/skills", true),
        (".claude/skills", false),
    ] {
        assert!(
            state.contains(&(Some(key.to_string()), on)),
            "{key} is {on}: {state:?}"
        );
    }
    let agents = fixture.names(&cfg, Profile::Agents);
    assert_eq!(
        agents,
        [
            "home-agents",
            "home-codex",
            "project-agents",
            "project-codex"
        ]
    );

    cfg.set_skill_folder("~/.claude/skills", true);
    cfg.set_skill_folder(".claude/skills", true);
    let with_claude = fixture.names(&cfg, Profile::Agents);
    assert_eq!(with_claude.len(), 6, "{with_claude:?}");
    assert!(with_claude.contains(&"home-claude".to_string()));
    assert!(with_claude.contains(&"project-claude".to_string()));
}

/// A folder the user switched stays that way under another profile, and
/// under Off; switching the profile's own folder off drops its skills.
#[test]
fn a_switched_folder_stays_switched_under_every_profile() {
    let fixture = Fixture::new();
    let mut cfg = Config::default();
    cfg.set_skill_folder("~/.claude/skills", true);
    cfg.set_skill_folder(".agents/skills", true);
    assert_eq!(
        fixture.names(&cfg, Profile::Off),
        ["home-claude", "project-agents"],
        "Off reads no convention by default, only what the user switched on"
    );
    let claude = fixture.names(&cfg, Profile::Claude);
    assert_eq!(
        claude,
        ["home-claude", "project-agents", "project-claude"],
        "Claude's own folders are on by default; `.agents/skills` was switched on"
    );

    cfg.set_skill_folder("~/.agents/skills", false);
    cfg.set_skill_folder(".claude/skills", false);
    let claude = fixture.names(&cfg, Profile::Claude);
    assert_eq!(claude, ["home-claude", "project-agents"]);
    let agents = fixture.names(&cfg, Profile::Agents);
    assert_eq!(
        agents,
        [
            "home-claude",
            "home-codex",
            "project-agents",
            "project-codex"
        ],
        "the Agents profile's own folder is off for the user who switched it off"
    );
}

/// The folders a user added are read in order, with the
/// kind of the folder they are in: a Global added folder is global and
/// trusted, a Project one is read in the workspace at any depth.
#[test]
fn added_folders_are_read_in_order_with_their_kind() {
    let fixture = Fixture::new();
    let elsewhere = tempfile::TempDir::new().unwrap();
    write_at(&fixture.home.path().join("extra/skills"), "added-home");
    write_at(&elsewhere.path().join("skills"), "added-absolute");
    write_at(&fixture.workspace.path().join("tools/skills"), "added-two");
    write_at(&fixture.workspace.path().join("a/b/c/d"), "added-deep");
    write_at(
        &fixture.workspace.path().join(".github/skills"),
        "added-hub",
    );
    let absolute = slash_spelled(&elsewhere.path().join("skills"));
    let mut cfg = Config::default();
    for path in [
        "~/extra/skills",
        absolute.as_str(),
        "tools/skills",
        "a/b/c/d",
        ".github/skills",
    ] {
        cfg.set_skill_folder(path, true);
    }
    let plugin = PluginSkillRoot {
        plugin: "notes".to_string(),
        plugin_dir: fixture.workspace.path().join("plugin"),
    };
    write_at(&plugin.plugin_dir.join("skills"), "from-plugin");
    let roots = roots_in(
        &fixture.homes(),
        &cfg,
        Profile::Agents,
        &fixture.dirs(),
        std::slice::from_ref(&plugin),
    );
    let order: Vec<(SkillRoot, Folder, Option<String>)> = roots
        .roots
        .iter()
        .map(|root| (root.kind, root.folder.clone(), root.key.clone()))
        .collect();
    let at = |folder: Folder, key: Option<&str>| {
        order
            .iter()
            .position(|(_, held, held_key)| *held == folder && held_key.as_deref() == key)
            .unwrap_or_else(|| panic!("{folder:?} {key:?} in {order:?}"))
    };
    let lulu_global = 0;
    let agents = at(Folder::Convention, Some("~/.agents/skills"));
    let claude = at(Folder::Convention, Some("~/.claude/skills"));
    let added_home = at(Folder::Added, Some("~/extra/skills"));
    let added_absolute = at(Folder::Added, Some(absolute.as_str()));
    let plugin_at = at(Folder::Plugin("notes".to_string()), None);
    let lulu_project = order
        .iter()
        .position(|(kind, folder, _)| *kind == SkillRoot::Project && *folder == Folder::Lulu)
        .unwrap();
    let project_agents = at(Folder::Convention, Some(".agents/skills"));
    let project_claude = at(Folder::Convention, Some(".claude/skills"));
    let added_two = at(Folder::Added, Some("tools/skills"));
    let added_deep = at(Folder::Added, Some("a/b/c/d"));
    let added_hub = at(Folder::Added, Some(".github/skills"));
    let sequence = [
        lulu_global,
        agents,
        claude,
        added_home,
        added_absolute,
        plugin_at,
        lulu_project,
        project_agents,
        project_claude,
        added_two,
        added_deep,
        added_hub,
    ];
    assert!(
        sequence.windows(2).all(|pair| pair[0] < pair[1]),
        "{sequence:?} in {order:?}"
    );

    let skills = discover(&roots);
    let kind_of = |name: &str| {
        let skill = skills.iter().find(|skill| skill.name == name).unwrap();
        (skill.root, skill.folder.clone(), skill.workspace.clone())
    };
    let workspace = Some(fixture.workspace.path().to_path_buf());
    for name in ["added-home", "added-absolute"] {
        assert_eq!(
            kind_of(name),
            (SkillRoot::Global, Folder::Added, None),
            "{name}"
        );
    }
    for name in ["added-two", "added-deep", "added-hub"] {
        assert_eq!(
            kind_of(name),
            (SkillRoot::Project, Folder::Added, workspace.clone()),
            "{name}"
        );
    }
    assert_eq!(
        kind_of("project-agents"),
        (SkillRoot::Project, Folder::Convention, workspace)
    );
    assert_eq!(
        kind_of("from-plugin"),
        (SkillRoot::Global, Folder::Plugin("notes".to_string()), None)
    );
    let deep = skills
        .iter()
        .find(|skill| skill.name == "added-deep")
        .unwrap();
    assert!(deep.dir.ends_with("a/b/c/d/added-deep"));
}

/// An off folder is listed and nothing is read from it; an added folder
/// that is on is read, and the same folder named twice, or one that is
/// already listed, counts once.
#[test]
fn an_off_added_folder_is_listed_not_read_and_a_listed_folder_is_not_added_twice() {
    let fixture = Fixture::new();
    write_at(&fixture.workspace.path().join("tools/skills"), "tools");
    let mut cfg = Config::default();
    cfg.set_capability_config_value(
        "skills",
        "folders",
        serde_json::json!([
            {"path": "tools/skills/", "on": false},
            {"path": "./tools/skills", "on": true},
            {"path": ".lulu/skills", "on": true},
            {"path": "../outside", "on": true},
            {"path": 3},
        ]),
    );
    let folders = folders_for_profile(&cfg, Profile::Agents, &fixture.dirs(), &[]);
    let tools: Vec<&SkillFolder> = folders
        .iter()
        .filter(|folder| folder.key.as_deref() == Some("tools/skills"))
        .collect();
    assert_eq!(tools.len(), 1);
    assert!(!tools[0].on && tools[0].label == "tools/skills");
    let lulu: Vec<&SkillFolder> = folders
        .iter()
        .filter(|folder| folder.kind == SkillRoot::Project && folder.folder == Folder::Lulu)
        .collect();
    assert_eq!(lulu.len(), 1, "lulu's own folder is never listed as added");
    assert!(!fixture
        .names(&cfg, Profile::Agents)
        .contains(&"tools".to_string()));
}

/// An absolute folder outside the home is read through its parent: its
/// path may run through links (`/var` is one on macOS), and `/` is never
/// a base.
#[test]
fn an_absolute_folder_is_read_from_its_parent_not_from_the_root() {
    let fixture = Fixture::new();
    let elsewhere = tempfile::TempDir::new().unwrap();
    write_at(&elsewhere.path().join("skills"), "far");
    let absolute = elsewhere.path().join("skills");
    let mut cfg = Config::default();
    cfg.set_skill_folder(&absolute.display().to_string(), true);
    let roots = fixture.roots(&cfg, Profile::Off);
    let root = roots
        .roots
        .iter()
        .find(|root| root.folder == Folder::Added)
        .unwrap();
    assert_eq!(root.base, elsewhere.path());
    assert_eq!(root.relative, Path::new("skills"));
    assert_eq!(
        fixture.names(&cfg, Profile::Off),
        ["far"],
        "Off reads only what the user added"
    );
}

/// A global folder the user names by an absolute path that is lulu's own
/// project folder, or a plugin's, though both come later in the order, is
/// never listed nor read as theirs: lulu's skill stays lulu's project
/// skill, and the plugin's stays the plugin's, under its switch.
#[test]
fn an_added_folder_at_lulus_or_a_plugins_folder_is_not_theirs() {
    let fixture = Fixture::new();
    write_at(&fixture.workspace.path().join(".lulu/skills"), "own");
    let plugin = PluginSkillRoot {
        plugin: "notes".to_string(),
        plugin_dir: fixture.workspace.path().join("plugin"),
    };
    write_at(&plugin.plugin_dir.join("skills"), "from-plugin");
    let mut cfg = Config::default();
    for at in [
        fixture.workspace.path().join(".lulu/skills"),
        plugin.plugin_dir.join("skills"),
    ] {
        cfg.set_skill_folder(&at.display().to_string(), true);
    }
    let roots = roots_in(
        &fixture.homes(),
        &cfg,
        Profile::Off,
        &fixture.dirs(),
        std::slice::from_ref(&plugin),
    );
    assert!(
        roots.roots.iter().all(|root| root.folder != Folder::Added),
        "{:?}",
        roots.roots
    );
    let skills = discover(&roots);
    let whose = |name: &str| {
        let skill = skills.iter().find(|skill| skill.name == name).unwrap();
        (skill.root, skill.folder.clone())
    };
    assert_eq!(whose("own"), (SkillRoot::Project, Folder::Lulu));
    assert_eq!(
        whose("from-plugin"),
        (SkillRoot::Global, Folder::Plugin("notes".to_string()))
    );
}

#[cfg(unix)]
use std::os::unix::fs::symlink;

/// A project folder the user added is read below the workspace without
/// following a link at any depth: a repository's `tools` linked to a
/// folder outside it yields nothing from `tools/skills`.
#[cfg(unix)]
#[test]
fn an_added_project_folder_through_a_link_is_not_read() {
    let fixture = Fixture::new();
    let outside = tempfile::TempDir::new().unwrap();
    write_at(&outside.path().join("skills"), "outside");
    symlink(outside.path(), fixture.workspace.path().join("tools")).unwrap();
    write_at(&fixture.workspace.path().join("real/skills"), "inside");
    symlink(
        fixture.workspace.path().join("real/skills"),
        fixture.workspace.path().join("linked-skills"),
    )
    .unwrap();
    let mut cfg = Config::default();
    for path in ["tools/skills", "linked-skills"] {
        cfg.set_skill_folder(path, true);
    }
    let names = fixture.names(&cfg, Profile::Off);
    assert!(names.is_empty(), "{names:?}");
}

fn roots(global: Option<&Path>, project: Option<&Path>) -> SkillRoots {
    let mut specs = Vec::new();
    if let Some(base) = global {
        specs.push(SkillRootSpec {
            base: base.to_path_buf(),
            relative: DEFAULT_TEST_SKILLS_RELATIVE.into(),
            kind: SkillRoot::Global,
            folder: Folder::Convention,
            on: true,
            key: None,
        });
    }
    if let Some(base) = project {
        specs.push(SkillRootSpec {
            base: base.to_path_buf(),
            relative: DEFAULT_TEST_SKILLS_RELATIVE.into(),
            kind: SkillRoot::Project,
            folder: Folder::Convention,
            on: true,
            key: None,
        });
    }
    SkillRoots { roots: specs }
}

/// Write a skill under `<base>/.agents/skills/<name>/SKILL.md` — the real
/// on-disk layout the nofollow traversal expects (base + relative root).
fn write_skill(base: &Path, name: &str, description: &str) {
    let dir = base.join(DEFAULT_TEST_SKILLS_RELATIVE).join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("SKILL.md"),
        format!("---\nname: {name}\ndescription: {description}\n---\nBody for {name}"),
    )
    .unwrap();
}

#[test]
fn both_roots_discovered() {
    let global = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    write_skill(global.path(), "global-skill", "Global");
    write_skill(project.path(), "project-skill", "Project");

    let skills = discover(&roots(Some(global.path()), Some(project.path())));
    assert_eq!(
        skills
            .iter()
            .map(|skill| skill.name.as_str())
            .collect::<Vec<_>>(),
        ["global-skill", "project-skill"]
    );
}

#[test]
fn global_wins_over_colliding_project_skill() {
    // An untrusted project skill must not evict or impersonate a
    // same-named global skill.
    let global = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    write_skill(global.path(), "shared", "Global");
    write_skill(project.path(), "shared", "Project");

    let skills = discover(&roots(Some(global.path()), Some(project.path())));
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0].root, SkillRoot::Global);
    assert_eq!(skills[0].description, "Global");
}

#[cfg(unix)]
#[test]
fn symlinked_skill_dir_is_skipped() {
    let base = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    write_skill(outside.path(), "linked", "Outside");
    let skills_dir = base.path().join(DEFAULT_TEST_SKILLS_RELATIVE);
    std::fs::create_dir_all(&skills_dir).unwrap();
    symlink(
        outside
            .path()
            .join(DEFAULT_TEST_SKILLS_RELATIVE)
            .join("linked"),
        skills_dir.join("linked"),
    )
    .unwrap();
    write_skill(base.path(), "real", "Real");

    let skills = discover(&roots(Some(base.path()), None));
    assert_eq!(
        skills
            .iter()
            .map(|skill| skill.name.as_str())
            .collect::<Vec<_>>(),
        ["real"]
    );
}

#[cfg(unix)]
#[test]
fn symlinked_skills_root_is_rejected() {
    // A hostile repo ships a skill root as a symlink to escape the
    // intended root. The nofollow traversal must refuse to follow it,
    // yielding no skills rather than reading the link target's contents.
    let base = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    // Populate the link target with a would-be skill.
    let target_skills = outside.path().join("evil-skills");
    std::fs::create_dir_all(target_skills.join("evil")).unwrap();
    std::fs::write(
        target_skills.join("evil").join("SKILL.md"),
        "---\nname: evil\ndescription: Pwn\n---\nBody",
    )
    .unwrap();
    std::fs::create_dir_all(base.path().join(".agents")).unwrap();
    symlink(
        &target_skills,
        base.path().join(DEFAULT_TEST_SKILLS_RELATIVE),
    )
    .unwrap();

    let skills = discover(&roots(None, Some(base.path())));
    assert!(
        skills.is_empty(),
        "a symlinked skills root must not be followed"
    );
}

#[test]
fn caps_each_root_at_max_skills() {
    let base = tempfile::tempdir().unwrap();
    for i in 0..100 {
        write_skill(base.path(), &format!("skill-{i:02}"), "Many");
    }

    let skills = discover(&roots(Some(base.path()), None));
    assert_eq!(skills.len(), MAX_SKILLS);
}

/// What the log held of a skill folder: its level and message, with the
/// folder it names. The test process's one subscriber; a test reads the
/// lines that name its own folders.
mod logged {
    use std::fmt::Debug;
    use std::sync::{Mutex, OnceLock};

    use capabilities_core::RecoverPoisonedLock;
    use tracing::field::{Field, Visit};
    use tracing_subscriber::layer::{Context, SubscriberExt as _};
    use tracing_subscriber::Layer;

    static LINES: Mutex<Vec<(tracing::Level, String, String)>> = Mutex::new(Vec::new());

    #[derive(Default)]
    struct Fields {
        skill_dir: String,
        message: String,
    }

    impl Visit for Fields {
        fn record_debug(&mut self, field: &Field, value: &dyn Debug) {
            match field.name() {
                "skill_dir" => self.skill_dir = format!("{value:?}").replace('"', ""),
                "message" => self.message = format!("{value:?}"),
                _ => {}
            }
        }
    }

    struct Capture;

    impl<S: tracing::Subscriber> Layer<S> for Capture {
        fn on_event(&self, event: &tracing::Event<'_>, _ctx: Context<'_, S>) {
            let mut fields = Fields::default();
            event.record(&mut fields);
            // Only the lines about a skill folder are kept, so the capture
            // does not grow with every other event of every test.
            if fields.skill_dir.is_empty() {
                return;
            }
            LINES.lock().recover_poisoned().push((
                *event.metadata().level(),
                fields.skill_dir,
                fields.message,
            ));
        }
    }

    pub(super) fn install() {
        static ONCE: OnceLock<()> = OnceLock::new();
        ONCE.get_or_init(|| {
            tracing::subscriber::set_global_default(tracing_subscriber::registry().with(Capture))
                .expect("no other test installs a global subscriber");
        });
    }

    /// The lines about a folder under `root`.
    pub(super) fn under(root: &std::path::Path) -> Vec<(tracing::Level, String, String)> {
        let root = root.display().to_string();
        LINES
            .lock()
            .recover_poisoned()
            .iter()
            .filter(|(_, dir, _)| dir.contains(&root))
            .cloned()
            .collect()
    }
}

/// A folder with no `SKILL.md` (`~/.codex/skills/.system` is one) is not a
/// skill and is no warning; a `SKILL.md` that is there and cannot be read
/// still is.
#[test]
fn a_folder_without_a_skill_md_is_not_a_warning_but_an_unreadable_one_is() {
    logged::install();
    let base = tempfile::tempdir().unwrap();
    let skills = base.path().join(".lulu/skills");
    write_at(&skills, "real");
    std::fs::create_dir_all(skills.join(".system")).unwrap();
    // A SKILL.md that exists and cannot be read as a file.
    std::fs::create_dir_all(skills.join("unreadable/SKILL.md")).unwrap();

    let found = discover_root(base.path(), Path::new(".lulu/skills"), SkillRoot::Project);

    assert_eq!(found.len(), 1);
    assert_eq!(found[0].name, "real");
    let lines = logged::under(base.path());
    let about = |folder: &str| -> Vec<_> {
        lines
            .iter()
            .filter(|(_, dir, _)| dir.ends_with(folder))
            .collect()
    };
    let system = about(".system");
    assert_eq!(system.len(), 1, "{lines:?}");
    assert_eq!(system[0].0, tracing::Level::DEBUG, "{lines:?}");
    let unreadable = about("unreadable");
    assert_eq!(unreadable.len(), 1, "{lines:?}");
    assert_eq!(unreadable[0].0, tracing::Level::WARN, "{lines:?}");
    assert!(unreadable[0].2.contains("unreadable skill"), "{lines:?}");
}

#[test]
fn absent_roots_are_empty() {
    let base = tempfile::tempdir().unwrap();
    // Base exists but has no profile skill root at all.
    let skills = discover(&roots(Some(base.path()), None));
    assert!(skills.is_empty());
}
