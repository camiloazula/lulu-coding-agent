use std::collections::{BTreeMap, HashMap};
use std::io::Read as _;
use std::path::{Path, PathBuf};

use capabilities_core::{workspace_fs, PluginSkillRoot};
use config::{Config, Profile};

use crate::folders::{FolderPath, FolderSettings};
use crate::homes::SkillHomes;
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
    discover_for_profile_in(
        &SkillHomes::machine(),
        cfg,
        profile,
        workspace_dirs,
        plugin_roots,
    )
}

/// [`discover_for_profile`] under `homes`, the ones a client keeps its skills
/// in.
#[must_use]
pub fn discover_for_profile_in(
    homes: &SkillHomes,
    cfg: &Config,
    profile: Profile,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
) -> Vec<Skill> {
    discover(&roots_in(homes, cfg, profile, workspace_dirs, plugin_roots))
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
    skill_names_in(
        &SkillHomes::machine(),
        cfg,
        profile,
        workspace_dirs,
        plugin_roots,
    )
}

/// [`skill_names`] under `homes`.
#[must_use]
pub fn skill_names_in(
    homes: &SkillHomes,
    cfg: &Config,
    profile: Profile,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
) -> Vec<String> {
    discover_for_profile_in(homes, cfg, profile, workspace_dirs, plugin_roots)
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
    folders_for_profile_in(
        &SkillHomes::machine(),
        cfg,
        profile,
        workspace_dirs,
        plugin_roots,
    )
}

/// [`folders_for_profile`] under `homes`.
#[must_use]
pub fn folders_for_profile_in(
    homes: &SkillHomes,
    cfg: &Config,
    profile: Profile,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
) -> Vec<SkillFolder> {
    roots_in(homes, cfg, profile, workspace_dirs, plugin_roots)
        .roots
        .into_iter()
        .map(|root| {
            let path = root.base.join(&root.relative);
            let workspace = (root.kind == SkillRoot::Project).then_some(root.base.as_path());
            SkillFolder {
                label: root.key.clone().unwrap_or_else(|| {
                    crate::sheet::folder_label(homes, &path, workspace, &root.folder)
                }),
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
pub(crate) fn roots_in(
    homes: &SkillHomes,
    cfg: &Config,
    profile: Profile,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
) -> SkillRoots {
    let home = homes.user_dir();
    let workspace = workspace_dirs.first().map(PathBuf::as_path);
    let lulu_global = homes.lulu.root().to_path_buf();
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
            // The log field stays `cap`: a log label is read outside the code.
            "cap" = MAX_SKILLS,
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
mod tests;
