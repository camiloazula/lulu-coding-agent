//! Managing a plugin from inside lulu, for every frontend: `/plugins reload`,
//! `on`, `off`, `trust`, `untrust` and `remove`, and what they say.
//!
//! Lulu removes only a plugin folder that is a direct child of a plugin root
//! (`<lulu home>/plugins`, a workspace's `.lulu/plugins`), and never the
//! plugin's data folder. What changes the config comes back as [`Change`]s
//! for the client to write through its own config path; the client then
//! reloads the agent, as the skills' forms do, and a reload scans the plugin
//! folders again, so a change reaches the hooks, the skills and the servers in
//! one step.
//!
//! [`run`] is the one flow every client goes through: it reads the form
//! against the session's [`Place`] and says what to do next ([`PluginFormNext`]): save
//! changes and reload, ask before a removal, or say why nothing was done. A
//! client only draws the question and writes the config its own way.

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use config::{Config, Profile, StorageDirs};

use crate::config_access::PluginsConfigExt as _;
use crate::discovery::{discover, Roots, DATA_FOLDER};
use crate::plugin::{Discovered, Found, Scope};
use crate::skill_roots::session_skill_roots_in;
use crate::status::{state_of, PluginState};
use crate::trust::{content_hash, hash_pinned};
use capabilities_core::workspace_fs::slash_spelled;
use capabilities_core::PluginSkillRoot;

/// What `/plugins` was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// The list, its filter holding the text.
    Open(String),
    /// Trust a project plugin for good, or take the pin away.
    Trust { name: String, trust: bool },
    /// Turn a plugin on or off.
    Switch { name: String, on: bool },
    /// Remove a plugin's folder; a client asks first.
    Remove(String),
    /// Scan the plugin folders again.
    Reload,
    /// The words did not make a command: say how to write one.
    Usage,
}

/// How the forms of `/plugins` are written.
pub const USAGE: &str = "Usage: /plugins [text], or /plugins reload, on <name>, off <name>, \
     trust <name>, untrust <name>, remove <name>";

/// Read what follows `/plugins`. A first word that is not a verb is the list's
/// filter text.
#[must_use]
pub fn parse(arg: &str) -> Command {
    let words: Vec<&str> = arg.split_whitespace().collect();
    let Some(first) = words.first() else {
        return Command::Open(String::new());
    };
    let named = |make: fn(String) -> Command| match words.as_slice() {
        [_, name] => make((*name).to_string()),
        _ => Command::Usage,
    };
    match first.to_ascii_lowercase().as_str() {
        "reload" => {
            if words.len() == 1 {
                Command::Reload
            } else {
                Command::Usage
            }
        }
        "remove" => named(Command::Remove),
        "trust" => named(|name| Command::Trust { name, trust: true }),
        "untrust" => named(|name| Command::Trust { name, trust: false }),
        "on" => named(|name| Command::Switch { name, on: true }),
        "off" => named(|name| Command::Switch { name, on: false }),
        _ => Command::Open(arg.trim().to_string()),
    }
}

/// A change `/plugins` asks the config for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// Trust the project plugin whose folder has this content hash, for good.
    Pin { key: String, hash: String },
    /// Take the pin away: the plugin asks before it loads again.
    Unpin { key: String },
    /// Turn the plugin with this switch key on.
    On { key: String },
    /// Turn the plugin with this switch key off.
    Off { key: String },
}

impl Change {
    /// Write the change into `cfg`.
    pub fn apply(&self, cfg: &mut Config) {
        match self {
            Self::Pin { key, hash } => cfg.set_plugin_trust_pin(key.clone(), hash.clone()),
            Self::Unpin { key } => cfg.remove_plugin_trust_pin(key),
            Self::On { key } => cfg.set_plugin_on(key, true),
            Self::Off { key } => cfg.set_plugin_on(key, false),
        }
    }
}

/// How a client counts the skills a session reads: the names of `profile`'s
/// skills in `workspace_dirs` under a config (whose skill folders are on), the
/// plugins' skill roots included. A client passes
/// `capability_skills::skill_names`, so the forms count as `/skills reload`
/// does and this crate does not depend on the skills one; a client that keeps
/// its skills in homes of its own passes a closure over them
/// (`capability_skills::skill_names_in`).
pub type SkillNames<'a> =
    &'a dyn Fn(&Config, Profile, &[PathBuf], &[PluginSkillRoot]) -> Vec<String>;

/// Where a `/plugins` form acts: the config in use, the home the frontend's
/// plugins live in, the session's profile (the skills it reads) and the
/// agent's workspace folders (the ones its plugins capability reads), so what
/// a form writes, and removes, is what the agent reads.
#[derive(Clone)]
pub struct Place<'a> {
    pub config: &'a Config,
    /// The home whose `plugins` folder holds the global plugins: Lulu's own
    /// (`StorageDirs::lulu_home()`) for a frontend that serves the user.
    pub home: StorageDirs,
    pub profile: Profile,
    pub workspace_dirs: &'a [PathBuf],
    /// How the skills are counted for the words a form ends with
    /// (`Reloaded skills: N added, N removed.`); `None` where no skills
    /// capability is built, and the words then leave the skills out.
    pub skill_names: Option<SkillNames<'a>>,
}

impl Place<'_> {
    fn roots(&self) -> Roots {
        Roots::in_storage(&self.home, self.workspace_dirs)
    }

    /// The plugins found here, in the order the dispatcher runs them, each
    /// project plugin the config pins hashed so its state can be told.
    #[must_use]
    pub fn found(&self) -> Vec<Found> {
        let mut found = discover(&self.roots());
        hash_pinned(&mut found, &self.config.plugins_trusted_pins());
        found
    }

    /// The names of the skills the session reads under `cfg`; `None`
    /// when the client counts no skills.
    fn skill_names(&self, cfg: &Config) -> Option<HashSet<String>> {
        let count = self.skill_names?;
        let roots = session_skill_roots_in(cfg, &self.roots());
        Some(
            count(cfg, self.profile, self.workspace_dirs, &roots)
                .into_iter()
                .collect(),
        )
    }
}

/// What a client does next for a `/plugins` form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PluginFormNext {
    /// Show the list, its filter holding the text.
    Open(String),
    /// Write the changes to the config, reload the agent, then say the words.
    Save(Saved),
    /// Ask before the plugin is removed; on a yes, [`Removal::confirm`].
    Ask(Removal),
    /// Nothing was done; say why.
    Refuse(String),
}

/// A form that changed something, or looked again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// What the config takes, in order. Empty for a reload.
    pub changes: Vec<Change>,
    /// What the client says once the agent has it.
    pub words: String,
}

/// A removal waiting on its question: the plugin, by its name and its own
/// folder, so a yes removes the plugin that was asked about and no other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub name: String,
    /// The plugin's folder.
    pub dir: PathBuf,
    /// What a client asks.
    pub question: String,
    /// Where the plugin is, under the question (`.lulu/plugins`).
    pub detail: String,
}

impl Removal {
    /// The removal of `found`, or why lulu does not remove it: its folder is
    /// not a plugin folder of a plugin root.
    ///
    /// # Errors
    ///
    /// The folder is not a real folder directly under a plugin root.
    pub fn of(found: &Found, roots: &Roots) -> Result<Self, PluginOpError> {
        if !is_plugin_folder(&found.dir, &found.name, roots) {
            return Err(PluginOpError::NotRemovable {
                path: found.dir.clone(),
            });
        }
        Ok(Self {
            name: found.name.clone(),
            dir: found.dir.clone(),
            question: remove_question(&found.name),
            detail: folder_label(&found.dir, found.scope),
        })
    }

    /// The question was answered yes: remove the plugin it asked about, if
    /// `place` still lists it by that name in that folder.
    #[must_use]
    pub fn confirm(&self, place: &Place<'_>) -> PluginFormNext {
        let found = place.found();
        let Some(entry) = found
            .iter()
            .find(|entry| entry.name == self.name && entry.dir == self.dir)
        else {
            return PluginFormNext::Refuse(format!(
                "Plugin {} changed before it was removed; nothing was removed.",
                self.name
            ));
        };
        let roots = place.roots();
        if let Err(error) = Self::of(entry, &roots) {
            return PluginFormNext::Refuse(error.to_string());
        }
        let skills_before = place.skill_names(place.config);
        // Windows deletes no running program's file, and no folder a program
        // runs in: the plugin's servers end first.
        if cfg!(windows) {
            capabilities_core::stop_programs_in(&self.dir);
        }
        if let Err(error) = delete_folder(&self.dir, &self.name) {
            return PluginFormNext::Refuse(format!("Not removed: {error}."));
        }
        // What a check found was of the folder that is gone.
        crate::check::CheckRecord::forget(&roots.checks_root, &entry.switch_key());
        crate::install::InstallRecord::forget(&roots.installs_root, &entry.switch_key());
        let mut changes = vec![Change::On {
            key: entry.switch_key(),
        }];
        if let Some(key) = entry.trust_key() {
            changes.push(Change::Unpin { key });
        }
        let data = roots.data_root.join(&self.name);
        let kept = if data.exists() {
            format!(" Its data stays in {}.", data.display())
        } else {
            String::new()
        };
        let skills = skills_words(place, skills_before, &changes);
        PluginFormNext::Save(Saved {
            words: format!("Removed plugin {}.{kept}{skills}", self.name),
            changes,
        })
    }
}

/// Delete the plugin folder `dir`. Windows deletes no folder a program still
/// runs in (an `async` hook of the plugin may), and a delete that fails half
/// way can take the manifest, so that no retry finds the plugin. It renames no
/// such folder either, and a refused rename changes nothing: there the folder
/// is first renamed to a name discovery skips.
fn delete_folder(dir: &Path, name: &str) -> std::io::Result<()> {
    if !cfg!(windows) {
        return std::fs::remove_dir_all(dir);
    }
    let aside = dir.with_file_name(format!(".remove-{name}-{}", std::process::id()));
    std::fs::rename(dir, &aside)?;
    // The plugin is gone from its root whatever happens now.
    if let Err(error) = std::fs::remove_dir_all(&aside) {
        tracing::warn!(folder = %aside.display(), "a removed plugin's files are left: {error}");
    }
    Ok(())
}

/// What a client asks before it removes a plugin.
#[must_use]
pub fn remove_question(name: &str) -> String {
    format!("Remove plugin {name}? Its folder is deleted; its data folder stays.")
}

/// The words for a name no listed plugin has.
#[must_use]
pub fn unknown(name: &str) -> String {
    PluginOpError::Unknown {
        name: name.to_owned(),
    }
    .to_string()
}

/// Carry out `command` against `place`: what each form does and says, the same
/// in every client.
#[must_use]
pub fn run(command: Command, place: &Place<'_>) -> PluginFormNext {
    match command {
        Command::Open(text) => PluginFormNext::Open(text),
        Command::Usage => PluginFormNext::Refuse(USAGE.to_string()),
        Command::Reload => PluginFormNext::Save(reload(place)),
        Command::Remove(name) => match find(&place.found(), &name) {
            None => PluginFormNext::Refuse(unknown(&name)),
            Some(found) => match Removal::of(found, &place.roots()) {
                Ok(removal) => PluginFormNext::Ask(removal),
                Err(error) => PluginFormNext::Refuse(error.to_string()),
            },
        },
        Command::Trust { name, trust: on } => saved(trust(&name, on, place)),
        Command::Switch { name, on } => saved(switch(&name, on, place)),
    }
}

fn saved(result: Result<Saved, PluginOpError>) -> PluginFormNext {
    match result {
        Ok(saved) => PluginFormNext::Save(saved),
        Err(error) => PluginFormNext::Refuse(error.to_string()),
    }
}

/// The plugin named `name`: a project plugin a global one shadows has the
/// global plugin's name, so the one that runs is the one found.
#[must_use]
pub fn find<'a>(found: &'a [Found], name: &str) -> Option<&'a Found> {
    found
        .iter()
        .filter(|entry| entry.name == name)
        .find(|entry| !matches!(entry.discovered, Discovered::Shadowed))
        .or_else(|| found.iter().find(|entry| entry.name == name))
}

/// Whether `dir` is the plugin folder `name`: a real folder (never a link)
/// directly under a plugin root, and not the data folder.
fn is_plugin_folder(dir: &Path, name: &str, roots: &Roots) -> bool {
    if dir.file_name().is_none_or(|last| last != name) || name == DATA_FOLDER {
        return false;
    }
    let in_root = roots
        .roots
        .iter()
        .any(|root| dir.parent() == Some(root.base.join(root.relative).as_path()));
    in_root
        && std::fs::symlink_metadata(dir)
            .is_ok_and(|meta| meta.file_type().is_dir() && !meta.file_type().is_symlink())
}

/// A plugin folder as a person reads it: a project plugin's from its
/// workspace (`.lulu/plugins/<name>`), a global one's from the home.
#[must_use]
pub fn folder_label(dir: &Path, scope: Scope) -> String {
    let folder = dir.parent().unwrap_or(dir);
    if scope == Scope::Project {
        if let Some(workspace) = folder.parent().and_then(Path::parent) {
            if let Ok(relative) = folder.strip_prefix(workspace) {
                return slash_spelled(relative);
            }
        }
    }
    match std::env::home_dir()
        .and_then(|home| folder.strip_prefix(home).ok().map(Path::to_path_buf))
    {
        Some(rest) => slash_spelled(&Path::new("~").join(rest)),
        None => slash_spelled(folder),
    }
}

/// `Reloaded skills: 1 added, 0 removed.`: the skills the session reads after
/// `changes`, against the ones it read before (`before`). The skills
/// capability's own reload says the same words.
fn skills_words(place: &Place<'_>, before: Option<HashSet<String>>, changes: &[Change]) -> String {
    let Some(before) = before else {
        return String::new();
    };
    let mut after = place.config.clone();
    for change in changes {
        change.apply(&mut after);
    }
    let after = place.skill_names(&after).unwrap_or_default();
    format!(
        " Reloaded skills: {} added, {} removed.",
        after.difference(&before).count(),
        before.difference(&after).count()
    )
}

/// Scan again, and say what was found, and which trusted project plugins
/// changed since they were trusted (they ask again).
fn reload(place: &Place<'_>) -> Saved {
    let found = place.found();
    let off = place.config.plugins_off();
    let pins = place.config.plugins_trusted_pins();
    let on = found
        .iter()
        .filter(|entry| state_of(entry, &off, &pins) == PluginState::On)
        .count();
    let mut words = format!("Reloaded plugins: {} found, {on} on.", found.len());
    for entry in &found {
        let pinned = entry.trust_key().is_some_and(|key| pins.contains_key(&key));
        if pinned && state_of(entry, &off, &pins) == PluginState::Untrusted {
            let _ = write!(
                words,
                " {} changed since you trusted it: it asks again (/plugins trust {}).",
                entry.name, entry.name
            );
        }
    }
    Saved {
        changes: Vec::new(),
        words,
    }
}

/// Trust the project plugin `name` for good, or take its pin away.
///
/// # Errors
///
/// No listed plugin has the name, it is a global plugin (always trusted, never
/// untrusted), shadowed or rejected, or its folder cannot be hashed.
pub(crate) fn trust(name: &str, trust: bool, place: &Place<'_>) -> Result<Saved, PluginOpError> {
    let found = place.found();
    let entry = find(&found, name).ok_or_else(|| PluginOpError::Unknown {
        name: name.to_owned(),
    })?;
    match &entry.discovered {
        Discovered::Shadowed => {
            return Err(PluginOpError::Shadowed {
                name: name.to_owned(),
            })
        }
        Discovered::Rejected(rejection) => {
            return Err(PluginOpError::TrustRejected {
                name: name.to_owned(),
                reason: rejection.reason.clone(),
            });
        }
        Discovered::Loaded(_) => {}
    }
    let key = match entry.trust_key() {
        Some(key) if entry.scope == Scope::Project => key,
        _ => {
            let name = name.to_owned();
            return Err(if trust {
                PluginOpError::GlobalTrusted { name }
            } else {
                PluginOpError::GlobalUntrusted { name }
            });
        }
    };
    let skills_before = place.skill_names(place.config);
    let change = if trust {
        let hash = content_hash(&entry.dir).ok_or_else(|| PluginOpError::Unhashable {
            name: name.to_owned(),
        })?;
        Change::Pin { key, hash }
    } else {
        Change::Unpin { key }
    };
    let changes = vec![change];
    let skills = skills_words(place, skills_before, &changes);
    let words = if trust {
        format!("Trusted plugin {name}: its hooks, skills and servers run without asking.{skills}")
    } else {
        format!("Plugin {name} asks before it loads again: nothing of it runs.{skills}")
    };
    Ok(Saved { changes, words })
}

/// Turn the plugin `name` on or off.
///
/// # Errors
///
/// No listed plugin has the name, or [`switch_found`] refuses it.
pub(crate) fn switch(name: &str, on: bool, place: &Place<'_>) -> Result<Saved, PluginOpError> {
    let found = place.found();
    let entry = find(&found, name).ok_or_else(|| PluginOpError::Unknown {
        name: name.to_owned(),
    })?;
    let change = switch_found(entry, on)?;
    let skills_before = place.skill_names(place.config);
    let changes = vec![change];
    let skills = skills_words(place, skills_before, &changes);
    let pins = place.config.plugins_trusted_pins();
    let untrusted = on && state_of(entry, &HashSet::new(), &pins) == PluginState::Untrusted;
    let words = if on {
        let ask = if untrusted {
            format!(" It is untrusted: nothing of it runs until /plugins trust {name}.")
        } else {
            String::new()
        };
        format!("Plugin {name} is on.{ask}{skills}")
    } else {
        format!(
            "Plugin {name} is off: its hooks, skills and servers stop; its folder and data stay.{skills}"
        )
    };
    Ok(Saved { changes, words })
}

/// The change that turns `entry` on or off.
///
/// # Errors
///
/// A shadowed plugin does nothing, and a rejected one has nothing to switch.
pub fn switch_found(entry: &Found, on: bool) -> Result<Change, PluginOpError> {
    match &entry.discovered {
        Discovered::Shadowed => Err(PluginOpError::Shadowed {
            name: entry.name.clone(),
        }),
        Discovered::Rejected(rejection) => Err(PluginOpError::SwitchRejected {
            name: entry.name.clone(),
            reason: rejection.reason.clone(),
        }),
        Discovered::Loaded(_) => {
            let key = entry.switch_key();
            Ok(if on {
                Change::On { key }
            } else {
                Change::Off { key }
            })
        }
    }
}

/// Why a `/plugins` form did nothing: what the person reads is its
/// `Display`, which the form hands on as [`PluginFormNext::Refuse`].
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum PluginOpError {
    #[error("No plugin named {name}; /plugins lists them.")]
    Unknown { name: String },
    #[error(
        "{name} is shadowed by a global plugin of the same name; it does nothing and cannot be changed."
    )]
    Shadowed { name: String },
    /// `reason` is the loader's, as the plugin's row shows it.
    #[error("{name} was rejected ({reason}); it cannot be trusted.")]
    TrustRejected { name: String, reason: String },
    #[error("{name} is a global plugin: it is always trusted.")]
    GlobalTrusted { name: String },
    #[error("{name} is a global plugin: it is always trusted and cannot be untrusted.")]
    GlobalUntrusted { name: String },
    #[error(
        "{name}'s folder cannot be hashed (it is too large or unreadable); it cannot be trusted."
    )]
    Unhashable { name: String },
    /// `reason` is the loader's, as the plugin's row shows it.
    #[error("{name} was rejected ({reason}); there is nothing to switch.")]
    SwitchRejected { name: String, reason: String },
    #[error(
        "{} is not a folder lulu can remove: it removes only a plugin folder in a plugin root.",
        .path.display()
    )]
    NotRemovable { path: PathBuf },
}
