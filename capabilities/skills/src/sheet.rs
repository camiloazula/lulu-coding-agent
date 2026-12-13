//! What the Skills sheet (`/skills`) lists and does, for every frontend that
//! draws one: the Agent Skills the session's profile finds, by folder, each
//! with its switch, its trust, its folder and the words that say them.
//!
//! Every skill is switched on or off, a global one too: nothing is locked. An
//! off skill is listed here and nowhere else (no index, no `/name`, no
//! `use_skill`). Trust is apart from the switch: a project skill asks before
//! it loads until it is trusted, a global one never asks, and the note under
//! a row says which. The Folders rows say where skills are read from and how
//! many each holds, then Reload reads them again. Every convention's folder is
//! listed under every profile, on or off as the user chose, and the user adds
//! folders of their own. A client draws the rows and carries out the
//! [`Change`] a row asks for.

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
/// Whose a folder the user added is, as a row's note says it.
pub const ADDED_BY_YOU: &str = "a folder you added";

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
        folder_label(folder, self.skill.workspace.as_deref(), &self.skill.folder)
    }

    /// Whose a folder is, when it is not lulu's: a convention's, one the user
    /// added, or a plugin's. Lulu reads it and never writes it.
    #[must_use]
    pub fn managed_by(&self) -> Option<String> {
        match &self.skill.folder {
            Folder::Lulu => None,
            Folder::Convention => Some(managed_by(&self.folder_label()).to_string()),
            Folder::Added => Some(ADDED_BY_YOU.to_string()),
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
    /// Read skills from the folder spelled `path`, or stop: the user's switch
    /// of a convention's folder, or a folder they add.
    Folder { path: String, on: bool },
    /// Forget the folder spelled `path` the user added; the folder itself is
    /// untouched.
    FolderRemove { path: String },
}

impl Change {
    /// Write the change into `cfg`.
    pub fn apply(&self, cfg: &mut Config) {
        match self {
            Self::Pin { key, hash } => cfg.set_skill_trust_pin(key.clone(), hash.clone()),
            Self::Unpin { key } => cfg.remove_skill_trust_pin(key),
            Self::On { key } => cfg.set_skill_on(key, true),
            Self::Off { key } => cfg.set_skill_on(key, false),
            Self::Folder { path, on } => cfg.set_skill_folder(path, *on),
            Self::FolderRemove { path } => cfg.remove_skill_folder(path),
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
    let mut found: Vec<Entry> = discover_for_profile(cfg, profile, workspace_dirs, plugin_roots)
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

/// A folder the session lists as a place to read skills from, under the
/// Folders heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderRow {
    /// The folder as a person reads it (`~/.lulu/skills`, `.claude/skills`).
    pub label: String,
    /// How many of the listed skills are in it.
    pub count: usize,
    /// Whether the folder is there at all.
    pub exists: bool,
    /// Whether skills are read from it; an off folder is listed and nothing
    /// more.
    pub on: bool,
    /// Whose it is: lulu's own, a convention's, one the user added, or a
    /// plugin's.
    pub folder: Folder,
    /// The spelled path the config keeps a switchable folder (a convention's,
    /// or one the user added) by; `None` for lulu's own and a plugin's.
    pub key: Option<String>,
}

impl FolderRow {
    /// The row's id.
    #[must_use]
    pub fn id(&self) -> String {
        format!("folder:{}", self.label)
    }

    /// What the row says of it: `off`, `missing`, `2 skills`, `1 skill`,
    /// `none`.
    #[must_use]
    pub fn words(&self) -> String {
        match (self.on, self.exists, self.count) {
            (false, _, _) => "off".to_string(),
            (true, false, _) => "missing".to_string(),
            (true, true, 0) => "none".to_string(),
            (true, true, 1) => "1 skill".to_string(),
            (true, true, count) => format!("{count} skills"),
        }
    }

    /// The change that turns the folder off when it is on, and on when it is
    /// off; `None` for lulu's own folders and a plugin's, which have no
    /// switch here.
    #[must_use]
    pub fn switch(&self) -> Option<Change> {
        Some(Change::Folder {
            path: self.key.clone()?,
            on: !self.on,
        })
    }

    /// Whether the user may remove the row: it is a folder they added.
    #[must_use]
    pub fn removable(&self) -> bool {
        self.folder == Folder::Added
    }

    /// The change that forgets a folder the user added; `None` when the row
    /// is not removable ([`Self::removable`]).
    #[must_use]
    pub fn remove(&self) -> Option<Change> {
        if !self.removable() {
            return None;
        }
        Some(Change::FolderRemove {
            path: self.key.clone()?,
        })
    }
}

/// The folders `profile` lists in `workspace_dirs`, lulu's first in each
/// kind, each with how many of `found` it holds and whether `cfg` has it on.
#[must_use]
pub fn folder_rows(
    cfg: &Config,
    profile: Profile,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
    found: &[Entry],
) -> Vec<FolderRow> {
    folders_for_profile(cfg, profile, workspace_dirs, plugin_roots)
        .into_iter()
        .map(|folder| FolderRow {
            label: folder.label,
            count: found
                .iter()
                .filter(|entry| entry.skill.dir.parent() == Some(folder.path.as_path()))
                .count(),
            exists: folder.path.is_dir(),
            on: folder.on,
            folder: folder.folder,
            key: folder.key,
        })
        .collect()
}

/// A skill folder as a person reads it: a project one relative to its
/// `workspace` (`<workspace>/.lulu/skills` is `.lulu/skills`, whatever its
/// depth), a global one from the home (`~/.claude/skills`).
///
/// A plugin's folder (`<home>/plugins/<name>/skills`, or a project plugin's
/// `<workspace>/.lulu/plugins/<name>/skills`) is written from the home when it
/// is lulu's, and from its workspace, four levels up, when it is a project's.
pub(crate) fn folder_label(folder: &Path, workspace: Option<&Path>, whose: &Folder) -> String {
    if matches!(whose, Folder::Plugin(_)) && !folder.starts_with(StorageDirs::lulu_home().root()) {
        if let Some(workspace) = folder.ancestors().nth(4) {
            if let Ok(relative) = folder.strip_prefix(workspace) {
                return relative.display().to_string();
            }
        }
    }
    if let Some(relative) = workspace.and_then(|workspace| folder.strip_prefix(workspace).ok()) {
        return relative.display().to_string();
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
        crate::tests::scratch_home();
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
                workspace: None,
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
        crate::tests::scratch_home();
        let workspace = tempfile::tempdir().unwrap();
        write_skill(workspace.path(), ".lulu/skills", "one");
        write_skill(workspace.path(), ".lulu/skills", "two");
        let dirs = [workspace.path().to_path_buf()];
        let found = entries(&Config::default(), Profile::Claude, &dirs, &[]);
        let rows = folder_rows(&Config::default(), Profile::Claude, &dirs, &[], &found);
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
                (".agents/skills".to_string(), "off".to_string()),
                (".codex/skills".to_string(), "off".to_string()),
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
        crate::tests::scratch_home();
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
        let plugin = crate::tests::scratch_home().join("plugins/sheet-notes");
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
        let rows = folder_rows(&Config::default(), Profile::Off, &dirs, &[root], &found);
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
            folder_label(&folder, None, &Folder::Plugin("notes".to_string())),
            ".lulu/plugins/notes/skills"
        );
    }

    /// A project folder the user added is shown relative to its workspace at
    /// any depth, its skills ask before they load, and the pin is keyed
    /// `{workspace}:{name}` as every project skill's is: a pin written for a
    /// `.agents/skills` skill before folders were the user's still matches.
    #[test]
    fn an_added_project_folder_of_any_depth_is_untrusted_until_pinned_by_the_workspace_key() {
        let workspace = tempfile::tempdir().unwrap();
        write_skill(workspace.path(), "a/b/c/skills", "deep");
        write_skill(workspace.path(), "tools", "shallow");
        write_skill(workspace.path(), ".agents/skills", "plain");
        let dirs = [workspace.path().to_path_buf()];
        let mut cfg = Config::default();
        cfg.set_skill_folder("a/b/c/skills", true);
        cfg.set_skill_folder("tools", true);

        let deep = entry_named(&cfg, &dirs, "deep");
        assert_eq!(deep.skill.folder, Folder::Added);
        assert_eq!(deep.trust, SkillTrustState::Untrusted);
        assert_eq!(deep.folder_label(), "a/b/c/skills");
        assert_eq!(
            deep.detail(),
            "Asks before it loads · a/b/c/skills · a folder you added"
        );
        assert_eq!(entry_named(&cfg, &dirs, "shallow").folder_label(), "tools");
        let key = format!("{}:deep", workspace.path().display());
        assert_eq!(skill_trust_key(&deep.skill), Some(key.clone()));
        assert!(
            !deep.removable(),
            "lulu never removes a skill in a folder you added"
        );

        deep.trust_change(true).unwrap().apply(&mut cfg);
        assert!(cfg.skills_trusted_pins().contains_key(&key));
        assert!(entry_named(&cfg, &dirs, "deep").pinned());

        // A pin as it was written for a convention folder's skill.
        let plain = entry_named(&cfg, &dirs, "plain");
        cfg.set_skill_trust_pin(
            format!("{}:plain", workspace.path().display()),
            plain.skill.content_hash,
        );
        assert!(entry_named(&cfg, &dirs, "plain").pinned());
    }

    /// The Folders rows carry their switch, and a folder the user added its
    /// removal; lulu's own folders and a plugin's have neither.
    #[test]
    fn the_folder_rows_switch_and_the_ones_the_user_added_remove() {
        crate::tests::scratch_home();
        let workspace = tempfile::tempdir().unwrap();
        write_skill(workspace.path(), "tools", "one");
        let plugin = crate::tests::scratch_home().join("plugins/row-notes");
        let root = plugin_root(&plugin, "rows", &["two"]);
        let dirs = [workspace.path().to_path_buf()];
        let mut cfg = Config::default();
        cfg.set_skill_folder("tools", true);
        let found = entries(&cfg, Profile::Agents, &dirs, std::slice::from_ref(&root));
        let rows = folder_rows(&cfg, Profile::Agents, &dirs, &[root], &found);
        let row = |label: &str| rows.iter().find(|row| row.label == label).unwrap();

        let lulu = row(".lulu/skills");
        assert!(lulu.on && lulu.key.is_none());
        assert!(lulu.switch().is_none() && !lulu.removable() && lulu.remove().is_none());
        let rows_plugin = rows
            .iter()
            .find(|row| row.folder == Folder::Plugin("rows".to_string()))
            .unwrap();
        assert!(rows_plugin.switch().is_none() && rows_plugin.remove().is_none());

        let own = row(".agents/skills");
        assert!(own.on && own.folder == Folder::Convention && !own.removable());
        assert_eq!(
            own.switch(),
            Some(Change::Folder {
                path: ".agents/skills".to_string(),
                on: false
            })
        );
        let claude = row(".claude/skills");
        assert!(!claude.on);
        assert_eq!(claude.words(), "off", "off comes before missing");
        assert_eq!(
            claude.switch(),
            Some(Change::Folder {
                path: ".claude/skills".to_string(),
                on: true
            })
        );
        assert!(
            claude.remove().is_none(),
            "a convention's folder is only switched"
        );

        let added = row("tools");
        assert_eq!(added.folder, Folder::Added);
        assert_eq!((added.count, added.words()), (1, "1 skill".to_string()));
        assert!(added.removable());
        added.remove().unwrap().apply(&mut cfg);
        assert!(cfg.skills_folders().is_empty());
        let after = folder_rows(&cfg, Profile::Agents, &dirs, &[], &[]);
        assert!(after.iter().all(|row| row.label != "tools"));
    }
}
