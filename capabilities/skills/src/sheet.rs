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

use capabilities_core::workspace_fs::slash_spelled;
use capabilities_core::PluginSkillRoot;
use config::{Config, Profile};

use crate::discovery::{discover_for_profile_in, folders_for_profile_in};
use crate::homes::SkillHomes;
use crate::skill::Folder;
use crate::trust::{skill_trust_key, switch_key, trust_state_from_config, SkillTrustState};
use crate::{Skill, SkillRoot, SkillsConfigExt as _};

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
    /// The homes it was found under, which its folder is written from.
    pub homes: SkillHomes,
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
        folder_label(
            &self.homes,
            folder,
            self.skill.workspace.as_deref(),
            &self.skill.folder,
        )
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
    entries_in(
        &SkillHomes::machine(),
        cfg,
        profile,
        workspace_dirs,
        plugin_roots,
    )
}

/// [`entries`] under `homes`.
#[must_use]
pub fn entries_in(
    homes: &SkillHomes,
    cfg: &Config,
    profile: Profile,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
) -> Vec<Entry> {
    let off = cfg.skills_off();
    let mut found: Vec<Entry> =
        discover_for_profile_in(homes, cfg, profile, workspace_dirs, plugin_roots)
            .into_iter()
            .map(|skill| {
                let trust = trust_state_from_config(&skill, cfg);
                let on = !off.contains(&switch_key(&skill));
                Entry {
                    skill,
                    trust,
                    on,
                    homes: homes.clone(),
                }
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
    folder_rows_in(
        &SkillHomes::machine(),
        cfg,
        profile,
        workspace_dirs,
        plugin_roots,
        found,
    )
}

/// [`folder_rows`] under `homes`.
#[must_use]
pub fn folder_rows_in(
    homes: &SkillHomes,
    cfg: &Config,
    profile: Profile,
    workspace_dirs: &[PathBuf],
    plugin_roots: &[PluginSkillRoot],
    found: &[Entry],
) -> Vec<FolderRow> {
    folders_for_profile_in(homes, cfg, profile, workspace_dirs, plugin_roots)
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
pub(crate) fn folder_label(
    homes: &SkillHomes,
    folder: &Path,
    workspace: Option<&Path>,
    whose: &Folder,
) -> String {
    if matches!(whose, Folder::Plugin(_)) && !folder.starts_with(homes.lulu.root()) {
        if let Some(workspace) = folder.ancestors().nth(4) {
            if let Ok(relative) = folder.strip_prefix(workspace) {
                return slash_spelled(relative);
            }
        }
    }
    if let Some(relative) = workspace.and_then(|workspace| folder.strip_prefix(workspace).ok()) {
        return slash_spelled(relative);
    }
    tilde(homes, folder)
}

/// `path` with the user's home directory written `~`.
fn tilde(homes: &SkillHomes, path: &Path) -> String {
    match homes
        .user_dir()
        .and_then(|home| path.strip_prefix(home).ok())
    {
        Some(rest) => slash_spelled(&Path::new("~").join(rest)),
        None => slash_spelled(path),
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
mod tests;
