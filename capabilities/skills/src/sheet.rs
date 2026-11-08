//! What the Skills sheet (`/skills`) lists and does, for every frontend that
//! draws one: the Agent Skills the session's profile finds, by folder, each
//! with its switch, its trust, its folder and the words that say them.
//!
//! Every skill is switched on or off, a global one too: nothing is locked. An
//! off skill is listed here and nowhere else (no index, no `/name`, no
//! `use_skill`). Trust is apart from the switch: a project skill asks before
//! it loads until it is trusted, a global one never asks, and the note under
//! a row says which. The Folders rows say where skills are read from and how
//! many each holds, then Reload reads them again. A client draws the rows and
//! carries out the [`Change`] a row asks for.

use std::path::{Path, PathBuf};

use capabilities_core::PluginSkillRoot;
use config::{Config, Profile, StorageDirs};

use crate::discovery::folders_for_profile;
use crate::skill::Folder;
use crate::trust::{skill_trust_key, switch_key, trust_state_from_config, SkillTrustState};
use crate::{discover_for_profile, Skill, SkillRoot, SkillsConfigExt as _};

/// The reload row's id; a skill's is [`Entry::id`], a folder's [`FolderRow::id`].
pub const RELOAD_ID: &str = "reload";
/// The reload row's label.
pub const RELOAD_LABEL: &str = "Reload";
/// What the reload row says it does.
pub const RELOAD_DESCRIPTION: &str = "Look for skills again";
/// The heading the folder rows and the reload row sit under.
pub const FOLDERS_GROUP: &str = "Folders";
/// The line under the sheet.
pub const NOTE: &str =
    "Project skills ask before they load until you trust them; global skills are always trusted.";
/// What a client says once the folders were read again.
pub const REFRESHED: &str = "Skills refreshed.";

/// One skill the sheet lists.
#[derive(Debug, Clone)]
pub struct Entry {
    pub skill: Skill,
    pub trust: SkillTrustState,
    /// Whether it is on: not in the config's off list.
    pub on: bool,
}

impl Entry {
    /// The row's id: its root and its name, since a project skill and a
    /// global one may share a name.
    #[must_use]
    pub fn id(&self) -> String {
        format!("{}:{}", self.skill.root.as_str(), self.skill.name)
    }

    /// The group heading it sits under.
    #[must_use]
    pub const fn group(&self) -> &'static str {
        match self.skill.root {
            SkillRoot::Project => "Project",
            SkillRoot::Global => "Global",
        }
    }

    /// The change that turns it off when it is on, and on when it is off.
    #[must_use]
    pub fn switch(&self) -> Change {
        let key = switch_key(&self.skill);
        if self.on {
            Change::Off { key }
        } else {
            Change::On { key }
        }
    }

    /// Whether its trust is a choice: a project skill with a workspace to
    /// key its pin by. A global skill is always trusted.
    #[must_use]
    pub fn can_trust(&self) -> bool {
        self.skill.root == SkillRoot::Project && skill_trust_key(&self.skill).is_some()
    }

    /// Whether the config pins it trusted. A grant for this session only is
    /// not a pin.
    #[must_use]
    pub fn pinned(&self) -> bool {
        self.trust == SkillTrustState::Trusted
    }

    /// The change that trusts it for good (`trust`) or takes the pin away;
    /// `None` when its trust is no choice ([`Self::can_trust`]).
    #[must_use]
    pub fn trust_change(&self, trust: bool) -> Option<Change> {
        if !self.can_trust() {
            return None;
        }
        let key = skill_trust_key(&self.skill)?;
        Some(if trust {
            Change::Pin {
                key,
                hash: self.skill.content_hash.clone(),
            }
        } else {
            Change::Unpin { key }
        })
    }

    /// What its trust means.
    #[must_use]
    pub const fn trust_words(&self) -> &'static str {
        match (self.skill.root, self.trust) {
            (SkillRoot::Global, _) => "Always trusted",
            (SkillRoot::Project, SkillTrustState::Trusted) => "Trusted: loads without asking",
            (SkillRoot::Project, SkillTrustState::Session) => "Trusted for this session",
            (SkillRoot::Project, SkillTrustState::Untrusted) => "Asks before it loads",
        }
    }

    /// The folder it was found in, as a person reads it: a project skill's
    /// relative to its workspace (`.lulu/skills`), a global one's from the
    /// home (`~/.lulu/skills`).
    #[must_use]
    pub fn folder_label(&self) -> String {
        let folder = self.skill.dir.parent().unwrap_or(&self.skill.dir);
        folder_label(folder, self.skill.root, &self.skill.folder)
    }

    /// Whose a folder is, when it is not lulu's: a convention's, or a
    /// plugin's. Lulu reads it and never writes it.
    #[must_use]
    pub fn managed_by(&self) -> Option<String> {
        match &self.skill.folder {
            Folder::Lulu => None,
            Folder::Convention => Some(managed_by(&self.folder_label()).to_string()),
            Folder::Plugin(name) => Some(format!("plugin {name}")),
        }
    }

    /// The plugin the skill comes from, when it is a plugin's.
    #[must_use]
    pub fn plugin(&self) -> Option<&str> {
        match &self.skill.folder {
            Folder::Plugin(name) => Some(name),
            _ => None,
        }
    }

    /// Whether lulu may remove it: it is in one of lulu's own folders.
    #[must_use]
    pub fn removable(&self) -> bool {
        self.skill.folder == Folder::Lulu
    }

    /// Its `SKILL.md`, to open or print.
    #[must_use]
    pub fn skill_md(&self) -> PathBuf {
        self.skill.dir.join("SKILL.md")
    }

    /// The note under its row: its trust, its folder, and whose the folder
    /// is when it is not lulu's (`Asks before it loads · .lulu/skills`,
    /// `Always trusted · ~/.claude/skills · managed by Claude Code`).
    #[must_use]
    pub fn detail(&self) -> String {
        let mut detail = format!("{} · {}", self.trust_words(), self.folder_label());
        if let Some(whose) = self.managed_by() {
            detail.push_str(" · ");
            detail.push_str(&whose);
        }
        detail
    }
}

/// A change a Skills sheet asks the config for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Trust the project skill whose content has this hash, for good.
    Pin { key: String, hash: String },
    /// Take the pin away: the skill asks before it loads again.
    Unpin { key: String },
    /// Turn the skill on.
    On { key: String },
    /// Turn the skill off.
    Off { key: String },
}

impl Change {
    /// Write the change into `cfg`.
    pub fn apply(&self, cfg: &mut Config) {
        match self {
            Self::Pin { key, hash } => cfg.set_skill_trust_pin(key.clone(), hash.clone()),
            Self::Unpin { key } => cfg.remove_skill_trust_pin(key),
            Self::On { key } => cfg.set_skill_on(key, true),
            Self::Off { key } => cfg.set_skill_on(key, false),
        }
    }
}

/// The skills `profile` finds in the session's folders and in the folders of
/// the plugins in `plugin_roots`, project skills first, then global ones, each
/// with its trust and its switch under `cfg`.
#[must_use]
pub fn entries(
    cfg: &Config,
    profile: Profile,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
) -> Vec<Entry> {
    let off = cfg.skills_off();
    let mut found: Vec<Entry> = discover_for_profile(profile, workspace_dirs, plugin_roots)
        .into_iter()
        .map(|skill| {
            let trust = trust_state_from_config(&skill, cfg);
            let on = !off.contains(&switch_key(&skill));
            Entry { skill, trust, on }
        })
        .collect();
    // Project skills first (`SkillRoot` orders Global before Project).
    found.sort_by_key(|entry| std::cmp::Reverse(entry.skill.root));
    found
}

/// The entry named `name`: discovery keeps one skill of a name per profile.
#[must_use]
pub fn find<'a>(found: &'a [Entry], name: &str) -> Option<&'a Entry> {
    found.iter().find(|entry| entry.skill.name == name)
}

/// A folder the session reads skills from, under the Folders heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRow {
    /// The folder as a person reads it (`~/.lulu/skills`, `.claude/skills`).
    pub label: String,
    /// How many of the listed skills are in it.
    pub count: usize,
    /// Whether the folder is there at all.
    pub exists: bool,
    /// Whose it is: lulu's own, or a convention's.
    pub folder: Folder,
}

impl FolderRow {
    /// The row's id.
    #[must_use]
    pub fn id(&self) -> String {
        format!("folder:{}", self.label)
    }

    /// What the row says of it: `2 skills`, `1 skill`, `none`, `missing`.
    #[must_use]
    pub fn words(&self) -> String {
        match (self.exists, self.count) {
            (false, _) => "missing".to_string(),
            (true, 0) => "none".to_string(),
            (true, 1) => "1 skill".to_string(),
            (true, count) => format!("{count} skills"),
        }
    }
}

/// The folders `profile` reads in `workspace_dirs`, lulu's first in each
/// kind, each with how many of `found` it holds.
#[must_use]
pub fn folder_rows(
    profile: Profile,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
    found: &[Entry],
) -> Vec<FolderRow> {
    folders_for_profile(profile, workspace_dirs, plugin_roots)
        .into_iter()
        .map(|folder| FolderRow {
            label: folder_label(&folder.path, folder.kind, &folder.folder),
            count: found
                .iter()
                .filter(|entry| entry.skill.dir.parent() == Some(folder.path.as_path()))
                .count(),
            exists: folder.path.is_dir(),
            folder: folder.folder,
        })
        .collect()
}

/// A skill folder as a person reads it: a project one relative to its
/// workspace (`<workspace>/.lulu/skills` is `.lulu/skills`, two levels down),
/// a global one from the home (`~/.claude/skills`).
///
/// A plugin's folder (`<home>/plugins/<name>/skills`, or a project plugin's
/// `<workspace>/.lulu/plugins/<name>/skills`) is written from the home when it
/// is lulu's, and from its workspace, four levels up, when it is a project's.
pub(crate) fn folder_label(folder: &Path, root: SkillRoot, whose: &Folder) -> String {
    if matches!(whose, Folder::Plugin(_)) && !folder.starts_with(StorageDirs::lulu_home().root()) {
        if let Some(workspace) = folder.ancestors().nth(4) {
            if let Ok(relative) = folder.strip_prefix(workspace) {
                return relative.display().to_string();
            }
        }
    }
    if root == SkillRoot::Project {
        if let Some(workspace) = folder.parent().and_then(Path::parent) {
            if let Ok(relative) = folder.strip_prefix(workspace) {
                return relative.display().to_string();
            }
        }
    }
    tilde(folder)
}

/// `path` with the home directory written `~`.
fn tilde(path: &Path) -> String {
    match std::env::home_dir().and_then(|home| path.strip_prefix(home).ok().map(Path::to_path_buf))
    {
        Some(rest) => Path::new("~").join(rest).display().to_string(),
        None => path.display().to_string(),
    }
}

/// Whose a convention folder is, by its name.
fn managed_by(label: &str) -> &'static str {
    if label.contains(".claude/") {
        "managed by Claude Code"
    } else if label.contains(".codex/") {
        "managed by Codex"
    } else {
        "shared with other agents"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_skill(workspace: &Path, folder: &str, name: &str) {
        let dir = workspace.join(folder).join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: Test skill\n---\nBody\n"),
        )
        .unwrap();
    }

    fn entry_named(cfg: &Config, dirs: &[PathBuf], name: &str) -> Entry {
        crate::scratch_home();
        entries(cfg, config::DEFAULT_PROFILE, dirs, &[])
            .into_iter()
            .find(|entry| entry.skill.name == name)
            .unwrap()
    }

    #[test]
    fn a_project_skill_asks_until_its_trust_is_pinned_and_then_unpinned() {
        let workspace = tempfile::tempdir().unwrap();
        write_skill(workspace.path(), ".agents/skills", "project");
        let dirs = [workspace.path().to_path_buf()];
        let mut cfg = Config::default();

        let entry = entry_named(&cfg, &dirs, "project");
        assert_eq!(entry.group(), "Project");
        assert_eq!(
            entry.detail(),
            "Asks before it loads · .agents/skills · shared with other agents"
        );
        assert!(entry.can_trust() && !entry.pinned());
        entry.trust_change(true).unwrap().apply(&mut cfg);
        assert!(cfg
            .skills_trusted_pins()
            .keys()
            .any(|key| key.ends_with(":project")));

        let entry = entry_named(&cfg, &dirs, "project");
        assert_eq!(entry.trust_words(), "Trusted: loads without asking");
        entry.trust_change(false).unwrap().apply(&mut cfg);
        assert!(cfg.skills_trusted_pins().is_empty());
    }

    #[test]
    fn every_skill_switches_on_and_off_a_global_one_too() {
        let mut cfg = Config::default();
        let global = Entry {
            skill: Skill {
                name: "global".to_string(),
                description: "d".to_string(),
                body: String::new(),
                body_truncated: false,
                dir: PathBuf::from("/nowhere/.claude/skills/global"),
                root: SkillRoot::Global,
                folder: Folder::Convention,
                content_hash: "h".to_string(),
            },
            trust: SkillTrustState::Trusted,
            on: true,
        };
        assert_eq!(global.group(), "Global");
        assert_eq!(global.id(), "global:global");
        assert!(!global.can_trust(), "a global skill is always trusted");
        assert_eq!(global.trust_change(true), None);
        assert_eq!(
            global.managed_by().as_deref(),
            Some("managed by Claude Code")
        );
        assert!(
            !global.removable(),
            "lulu never removes another agent's skill"
        );

        global.switch().apply(&mut cfg);
        assert!(
            cfg.skills_off().contains("/nowhere/.claude/skills/global"),
            "turned off, by its folder"
        );
        let off = Entry {
            on: false,
            ..global
        };
        off.switch().apply(&mut cfg);
        assert!(
            cfg.skills_off().is_empty(),
            "on again, and the list is gone"
        );
    }

    /// A skill is switched by its own folder: lulu's `review` off leaves the
    /// `.claude/skills/review` it hides on, for the profile that reads it
    /// alone.
    #[test]
    fn skills_of_one_name_in_two_folders_are_switched_apart() {
        let workspace = tempfile::tempdir().unwrap();
        write_skill(workspace.path(), ".lulu/skills", "review");
        write_skill(workspace.path(), ".claude/skills", "review");
        let dirs = [workspace.path().to_path_buf()];
        let mut cfg = Config::default();
        let entry = entry_named(&cfg, &dirs, "review");
        assert!(entry.on && entry.removable());
        assert_eq!(entry.folder_label(), ".lulu/skills");
        entry.switch().apply(&mut cfg);
        let off = cfg.skills_off();
        assert_eq!(off, [switch_key(&entry.skill)].into());
        assert!(!off.contains(
            &workspace
                .path()
                .join(".claude/skills/review")
                .display()
                .to_string()
        ));
        assert!(!entry_named(&cfg, &dirs, "review").on);
    }

    #[test]
    fn the_folder_rows_say_how_many_skills_each_folder_holds() {
        crate::scratch_home();
        let workspace = tempfile::tempdir().unwrap();
        write_skill(workspace.path(), ".lulu/skills", "one");
        write_skill(workspace.path(), ".lulu/skills", "two");
        let dirs = [workspace.path().to_path_buf()];
        let found = entries(&Config::default(), Profile::Claude, &dirs, &[]);
        let rows = folder_rows(Profile::Claude, &dirs, &[], &found);
        let project: Vec<(String, String)> = rows
            .iter()
            .filter(|row| !row.label.starts_with('~') && !row.label.starts_with('/'))
            .map(|row| (row.label.clone(), row.words()))
            .collect();
        assert_eq!(
            project,
            [
                (".lulu/skills".to_string(), "2 skills".to_string()),
                (".claude/skills".to_string(), "missing".to_string()),
            ]
        );
        assert_eq!(
            rows[0].folder,
            Folder::Lulu,
            "lulu's global folder comes first"
        );
    }

    #[test]
    fn project_skills_come_before_global_ones() {
        crate::scratch_home();
        let workspace = tempfile::tempdir().unwrap();
        write_skill(workspace.path(), ".agents/skills", "one");
        let found = entries(
            &Config::default(),
            config::DEFAULT_PROFILE,
            &[workspace.path().to_path_buf()],
            &[],
        );
        let roots: Vec<_> = found.iter().map(|entry| entry.skill.root).collect();
        let mut sorted = roots.clone();
        sorted.sort_by_key(|root| std::cmp::Reverse(*root));
        assert_eq!(roots, sorted);
    }

    /// A plugin's folder: `<plugin>/skills/<name>/SKILL.md`.
    fn plugin_root(dir: &Path, plugin: &str, skills: &[&str]) -> PluginSkillRoot {
        for name in skills {
            write_skill(dir, "skills", name);
        }
        PluginSkillRoot {
            plugin: plugin.to_string(),
            plugin_dir: dir.to_path_buf(),
        }
    }

    /// A fixture plugin with two skills shows them in the sheet with the
    /// plugin named: trusted as the plugin is, a folder lulu never writes.
    #[test]
    fn a_plugins_skills_are_listed_with_the_plugin_as_their_source() {
        // A global plugin: `<lulu home>/plugins/<folder>`.
        let plugin = crate::scratch_home().join("plugins/sheet-notes");
        let root = plugin_root(&plugin, "notes", &["one", "two"]);
        let dirs: [PathBuf; 0] = [];
        let found = entries(
            &Config::default(),
            Profile::Off,
            &dirs,
            std::slice::from_ref(&root),
        );
        let mine: Vec<&Entry> = found
            .iter()
            .filter(|entry| entry.plugin() == Some("notes"))
            .collect();
        assert_eq!(mine.len(), 2);
        let one = mine.iter().find(|entry| entry.skill.name == "one").unwrap();
        assert_eq!(one.skill.folder, Folder::Plugin("notes".to_string()));
        assert_eq!(one.trust, SkillTrustState::Trusted);
        assert!(!one.removable() && !one.can_trust());
        assert_eq!(one.managed_by().as_deref(), Some("plugin notes"));
        assert!(
            one.detail().starts_with("Always trusted · ")
                && one.detail().ends_with(" · plugin notes"),
            "{}",
            one.detail()
        );
        // Written from the home, as lulu's own global folder is, never as a
        // project plugin's.
        assert_eq!(one.folder_label(), tilde(&plugin.join("skills")));

        // The Folders rows list the plugin's folder with its count.
        let rows = folder_rows(Profile::Off, &dirs, &[root], &found);
        let row = rows
            .iter()
            .find(|row| row.folder == Folder::Plugin("notes".to_string()))
            .unwrap();
        assert_eq!(row.count, 2);
        assert_eq!(row.words(), "2 skills");
    }

    /// A project plugin's folder is written from its workspace, as a project
    /// skill's is.
    #[test]
    fn a_project_plugins_folder_reads_from_its_workspace() {
        let workspace = Path::new("/work/space");
        let folder = workspace.join(".lulu/plugins/notes/skills");
        assert_eq!(
            folder_label(
                &folder,
                SkillRoot::Global,
                &Folder::Plugin("notes".to_string())
            ),
            ".lulu/plugins/notes/skills"
        );
    }
}
