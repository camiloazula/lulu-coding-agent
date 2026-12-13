use std::collections::{BTreeMap, HashMap};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use capabilities_core::{workspace_fs, PluginSkillRoot};
use config::{Config, Profile, StorageDirs};

use crate::folders::{FolderPath, FolderSettings};
use crate::skill::{Folder, Skill, SkillRoot, MAX_SKILL_BODY_BYTES};

pub const MAX_SKILLS: usize = capabilities_core::skill_md::MAX_SKILLS_PER_ROOT;

/// Discover `profile`'s skills in `workspace_dirs` (and the home directory),
/// from the folders `cfg` switches on. Frontends use this to list the skills
/// of the session they show.
#[must_use]
pub fn discover_for_profile(
    cfg: &Config,
    profile: Profile,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
) -> Vec<Skill> {
    discover(&roots_for_profile_in(
        cfg,
        profile,
        workspace_dirs,
        plugin_roots,
    ))
}

/// The names of `profile`'s skills in `workspace_dirs`, the plugins'
/// `plugin_roots` included: what a client hands the plugins' `/plugins`
/// forms (`capability_plugins::ops::Place::skill_names`), so they say what
/// the skills did with the same count as `/skills reload`, and neither crate
/// depends on the other.
#[must_use]
pub fn skill_names(
    cfg: &Config,
    profile: Profile,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
) -> Vec<String> {
    discover_for_profile(cfg, profile, workspace_dirs, plugin_roots)
        .into_iter()
        .map(|skill| skill.name)
        .collect()
}

/// Every profile's skills, so each session can read its own profile's.
pub(crate) fn discover_every_profile(
    cfg: &Config,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
) -> HashMap<Profile, Vec<Skill>> {
    Profile::ALL
        .into_iter()
        .map(|profile| {
            (
                profile,
                discover_for_profile(cfg, profile, workspace_dirs, plugin_roots),
            )
        })
        .collect()
}

/// Skill roots are relative paths — not pre-joined into the base — so the
/// nofollow helpers symlink-check every component at every level. Passing the
/// already-joined directory as the base would let `canonicalize` silently
/// resolve a hostile skill-root symlink and escape the intended root.
#[cfg(test)]
const DEFAULT_TEST_SKILLS_RELATIVE: &str = ".agents/skills";

#[derive(Debug, Clone)]
pub(crate) struct SkillRoots {
    pub roots: Vec<SkillRootSpec>,
}

#[derive(Debug, Clone)]
pub(crate) struct SkillRootSpec {
    /// Base for global skills is the Lulu home (lulu's root), the user's home
    /// dir (a convention's) or the parent of an absolute folder, all trusted;
    /// base for project skills is the first workspace root (untrusted
    /// content).
    pub base: PathBuf,
    pub relative: PathBuf,
    pub kind: SkillRoot,
    pub folder: Folder,
    /// Whether discovery reads it; an off folder is only listed.
    pub on: bool,
    /// The spelled path of a folder the user can switch (a convention's, or
    /// one they added).
    pub key: Option<String>,
}

/// A plugin's skill folder, relative to the plugin.
pub(crate) const PLUGIN_SKILLS_RELATIVE: &str = "skills";
/// Lulu's own global skill folder, relative to the Lulu home.
pub const LULU_GLOBAL_RELATIVE: &str = "skills";
/// Lulu's own project skill folder, relative to the workspace.
pub const LULU_PROJECT_RELATIVE: &str = ".lulu/skills";

/// A folder a session lists as a place to read skills from, whether or not
/// it exists or is on: what the Skills sheet's Folders rows list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillFolder {
    /// The folder itself.
    pub path: PathBuf,
    pub kind: SkillRoot,
    pub folder: Folder,
    /// Whether discovery reads it.
    pub on: bool,
    /// The spelled path of a folder the user can switch (a convention's, or
    /// one they added): its config key. `None` for lulu's own folders, which
    /// are always read, and for a plugin's, which follows the plugin.
    pub key: Option<String>,
    /// The folder as a person reads it: its key, else a project folder
    /// relative to its workspace and a global one from the home.
    pub label: String,
}

/// The folders `profile` lists in `workspace_dirs`, in the order discovery
/// reads them: lulu's global one, the conventions' global ones (the
/// profile's own first, then the other profiles'), the global ones the user
/// added, the plugins' (`plugin_roots`), lulu's project one, the conventions'
/// project ones and the project ones the user added. `cfg` says which are on.
#[must_use]
pub fn folders_for_profile(
    cfg: &Config,
    profile: Profile,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
) -> Vec<SkillFolder> {
    roots_for_profile_in(cfg, profile, workspace_dirs, plugin_roots)
        .roots
        .into_iter()
        .map(|root| {
            let path = root.base.join(&root.relative);
            let workspace = (root.kind == SkillRoot::Project).then_some(root.base.as_path());
            SkillFolder {
                label: root
                    .key
                    .clone()
                    .unwrap_or_else(|| crate::sheet::folder_label(&path, workspace, &root.folder)),
                path,
                kind: root.kind,
                folder: root.folder,
                on: root.on,
                key: root.key,
            }
        })
        .collect()
}

/// The relatives of every convention's skill folder, `profile`'s own first,
/// then the other profiles', each once.
fn convention_relatives(profile: Profile) -> Vec<&'static str> {
    let mut relatives: Vec<&'static str> = profile.skill_roots().to_vec();
    for other in Profile::ALL {
        for relative in other.skill_roots() {
            if !relatives.contains(relative) {
                relatives.push(relative);
            }
        }
    }
    relatives
}

/// The roots `profile` reads and lists, in the order of
/// [`folders_for_profile`]. Lulu's own come first in their kind, under every
/// profile (`Off` included: lulu's folders are not a convention), so a skill
/// written for lulu wins a name clash over a convention skill.
///
/// Every convention folder is listed under every profile. It is on when the
/// user's `folders` setting says so, else when it is one of `profile`'s own
/// (`Off` has none, so it reads no convention skill by default). A folder the
/// user added is on as its setting says; one that is already a listed folder
/// is not listed twice.
///
/// A plugin's folder is a global root, whichever plugin it is: the plugins
/// capability hands over only the plugins that are trusted, and a plugin's
/// skills are as trusted as it is. It comes after every global folder a person
/// fills by hand (lulu's own, the conventions', the ones they added), so a
/// plugin never shadows a skill the user already has, as it never shadows a
/// server the user configured; and before every project folder, so a plugin's
/// skill wins over a project's. Each is read from the plugin's folder, so a
/// link at `skills` or above it is not followed.
pub(crate) fn roots_for_profile_in(
    cfg: &Config,
    profile: Profile,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
) -> SkillRoots {
    roots_in(
        std::env::home_dir().as_deref(),
        cfg,
        profile,
        workspace_dirs,
        plugin_roots,
    )
}

/// [`roots_for_profile_in`] with `home` as the user's home directory.
pub(crate) fn roots_in(
    home: Option<&Path>,
    cfg: &Config,
    profile: Profile,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
) -> SkillRoots {
    let workspace = workspace_dirs.first().map(PathBuf::as_path);
    let lulu_global = StorageDirs::lulu_home().root().to_path_buf();
    // Lulu's own folders and the plugins', wherever they come in the order: a
    // folder the user names is never one of them, so it cannot take a
    // plugin's skills out from under the plugin's switch, nor lulu's own.
    let mut fixed = vec![lulu_global.join(LULU_GLOBAL_RELATIVE)];
    fixed.extend(
        plugin_roots
            .iter()
            .map(|plugin| plugin.plugin_dir.join(PLUGIN_SKILLS_RELATIVE)),
    );
    fixed.extend(workspace.map(|workspace| workspace.join(LULU_PROJECT_RELATIVE)));
    let places = Places {
        home,
        workspace,
        settings: FolderSettings::read(home, cfg),
        profile,
        fixed,
    };
    let mut roots = vec![SkillRootSpec {
        base: lulu_global,
        relative: PathBuf::from(LULU_GLOBAL_RELATIVE),
        kind: SkillRoot::Global,
        folder: Folder::Lulu,
        on: true,
        key: None,
    }];
    push_user_folders(&mut roots, &places, SkillRoot::Global);
    for plugin in plugin_roots {
        roots.push(SkillRootSpec {
            base: plugin.plugin_dir.clone(),
            relative: PathBuf::from(PLUGIN_SKILLS_RELATIVE),
            kind: SkillRoot::Global,
            folder: Folder::Plugin(plugin.plugin.clone()),
            on: true,
            key: None,
        });
    }
    if let Some(workspace) = places.workspace {
        roots.push(SkillRootSpec {
            base: workspace.to_path_buf(),
            relative: PathBuf::from(LULU_PROJECT_RELATIVE),
            kind: SkillRoot::Project,
            folder: Folder::Lulu,
            on: true,
            key: None,
        });
        push_user_folders(&mut roots, &places, SkillRoot::Project);
    }
    SkillRoots { roots }
}

/// What the folders of a session are placed and switched by.
struct Places<'a> {
    home: Option<&'a Path>,
    workspace: Option<&'a Path>,
    settings: FolderSettings,
    profile: Profile,
    /// Where lulu's own folders and the plugins' are.
    fixed: Vec<PathBuf>,
}

/// Add the folders of `kind` the user manages: the conventions' (on as the
/// user chose, else when the profile's own), then the ones they added.
fn push_user_folders(roots: &mut Vec<SkillRootSpec>, places: &Places<'_>, kind: SkillRoot) {
    let conventions = convention_relatives(places.profile)
        .into_iter()
        .filter_map(|relative| {
            let key = FolderPath::convention(kind, relative);
            let path = FolderPath::parse_in(places.home, &key).ok()?;
            let on = places
                .settings
                .chosen(kind, path.spelled())
                .unwrap_or_else(|| places.profile.skill_roots().contains(&relative));
            Some((path, on, Folder::Convention))
        });
    let added = places
        .settings
        .added(kind)
        .map(|(path, on)| (path.clone(), *on, Folder::Added));
    for (path, on, folder) in conventions.chain(added) {
        let Some((base, relative)) = path.locate(places.home, places.workspace) else {
            continue;
        };
        // A folder listed already, or lulu's own or a plugin's (listed later
        // in the order), is not read twice.
        let at = base.join(&relative);
        if places.fixed.contains(&at)
            || roots
                .iter()
                .any(|root| root.base.join(&root.relative) == at)
        {
            continue;
        }
        roots.push(SkillRootSpec {
            base,
            relative,
            kind,
            folder,
            on,
            key: Some(path.spelled().to_string()),
        });
    }
}

pub(crate) fn discover(roots: &SkillRoots) -> Vec<Skill> {
    let mut skills: BTreeMap<String, Skill> = BTreeMap::new();
    for root in roots.roots.iter().filter(|root| root.on) {
        for mut skill in discover_root(&root.base, &root.relative, root.kind) {
            skill.folder = root.folder.clone();
            if root.kind == SkillRoot::Project {
                skill.workspace = Some(root.base.clone());
            }
            insert_skill(&mut skills, skill);
        }
    }
    skills.into_values().collect()
}

fn insert_skill(skills: &mut BTreeMap<String, Skill>, skill: Skill) {
    if let Some(existing) = skills.get(&skill.name) {
        if existing.root == SkillRoot::Global {
            tracing::warn!(
                skill = %skill.name,
                "skill shadows a global skill of the same name; keeping the global one"
            );
            return;
        }
        if skill.root == SkillRoot::Project {
            tracing::warn!(
                skill = %skill.name,
                "project skill shadows another project skill of the same name; keeping the first profile root"
            );
            return;
        }
        if skill.root == SkillRoot::Global {
            skills.insert(skill.name.clone(), skill);
            return;
        }
    }
    skills.insert(skill.name.clone(), skill);
}

fn discover_root(base: &Path, relative: &Path, root_kind: SkillRoot) -> Vec<Skill> {
    if workspace_fs::existing_dir_nofollow(base, relative, "skills")
        .ok()
        .flatten()
        .is_none()
    {
        return Vec::new();
    }

    let mut dirs = match workspace_fs::list_dir_nofollow(base, relative, "skills") {
        Ok(dirs) => dirs,
        Err(error) => {
            tracing::warn!(
                base = %base.display(),
                relative = %relative.display(),
                error = %error,
                "failed to list skill root"
            );
            return Vec::new();
        }
    };
    dirs.sort_by(|left, right| left.file_name().cmp(&right.file_name()));
    if dirs.len() > MAX_SKILLS {
        tracing::warn!(
            base = %base.display(),
            count = dirs.len(),
            cap = MAX_SKILLS,
            "skill root exceeds cap; ignoring remaining entries"
        );
        dirs.truncate(MAX_SKILLS);
    }

    dirs.into_iter()
        .filter_map(|dir| read_skill(base, relative, &dir, root_kind))
        .collect()
}

fn read_skill(base: &Path, relative: &Path, dir: &Path, root_kind: SkillRoot) -> Option<Skill> {
    let name = dir.file_name()?;
    let skill_md = relative.join(name).join("SKILL.md");
    let file = match workspace_fs::open_file_nofollow(base, &skill_md, "skills") {
        Ok(file) => file,
        // A folder with no `SKILL.md` (a tool's `.system` folder, a folder of
        // notes) is not a skill, and nothing is wrong with it.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            tracing::debug!(skill_dir = %dir.display(), "not a skill: the folder has no SKILL.md");
            return None;
        }
        Err(error) => {
            tracing::warn!(
                skill_dir = %dir.display(),
                error = %error,
                "skipping unreadable skill"
            );
            return None;
        }
    };
    // Bound the read: discovery runs at startup over every UNTRUSTED project
    // SKILL.md before any trust check, so an unbounded `read_to_end` on a
    // hostile multi-gigabyte file would OOM the process on repo checkout. Read
    // one byte past the body cap — the parser truncates the body to the cap
    // anyway, and the frontmatter lives at the top.
    let mut bytes = Vec::new();
    if let Err(error) = file
        .take((MAX_SKILL_BODY_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
    {
        tracing::warn!(
            skill_dir = %dir.display(),
            error = %error,
            "skipping unreadable skill"
        );
        return None;
    }
    match Skill::parse(&bytes, dir.to_path_buf(), root_kind) {
        Ok(skill) => Some(skill),
        Err(error) => {
            tracing::warn!(
                skill_dir = %dir.display(),
                error = %error,
                "skipping invalid skill"
            );
            None
        }
    }
}

#[cfg(test)]
mod tests {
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
        let same: Vec<Skill> =
            discover_for_profile(&Config::default(), Profile::Claude, &dirs, &[])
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
        cfg.set_skill_folder("/srv/shared-skills", true);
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

        fn dirs(&self) -> [PathBuf; 1] {
            [self.workspace.path().to_path_buf()]
        }

        fn roots(&self, cfg: &Config, profile: Profile) -> SkillRoots {
            roots_in(Some(self.home.path()), cfg, profile, &self.dirs(), &[])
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

    /// The folders a user added are read in the order of the design, with the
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
        let absolute = elsewhere.path().join("skills").display().to_string();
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
            Some(fixture.home.path()),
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
            Some(fixture.home.path()),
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
                tracing::subscriber::set_global_default(
                    tracing_subscriber::registry().with(Capture),
                )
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
}
