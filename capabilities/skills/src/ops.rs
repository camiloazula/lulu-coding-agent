//! Managing a skill from inside lulu, for every frontend: `/skills new`,
//! `remove`, `trust`, `untrust`, `on` and `off`, and what they say.
//!
//! Lulu writes its own folders (`<lulu home>/skills`, a workspace's
//! `.lulu/skills`) and never another agent's: a skill in a convention folder
//! (`.claude/skills`, `.agents/skills`, `.codex/skills`) or in a folder the
//! user added (`/skills folder add`) is switched and trusted like any other,
//! and never created or removed here. The folders themselves are the user's
//! to switch, add and remove (`/skills folder on|off|add|remove`). What changes
//! the config comes back as [`Change`]s for the client to write through its
//! own config path, then the client reloads the agent, as a sheet's flip does.
//!
//! [`run`] is the one flow every client goes through: it reads the form
//! against the session's [`Place`] and says what to do next ([`Step`]): open
//! the client's sheet, save changes and reload, ask before a removal, or say
//! why nothing was done. A client only draws the question and writes the
//! config its own way. [`pick`] is the form for a folder chosen in a client's own
//! chooser.

use std::path::{Path, PathBuf};

use capabilities_core::PluginSkillRoot;
use config::{Config, Profile, StorageDirs};

use crate::discovery::{
    folders_for_profile, LULU_GLOBAL_RELATIVE, LULU_PROJECT_RELATIVE, MAX_SKILLS,
};
use crate::folders::FolderPath;
use crate::sheet::{entries, find, folder_label, folder_rows, Change, Entry, FolderRow};
use crate::skill::{sha256_hex, Folder, SkillRoot};
use crate::trust::{switch_key, switch_key_for_dir, trust_key};
use capabilities_core::skill_md::validate_name;

/// What `/skills` was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// The sheet, its filter holding the text (`reload` lands on Reload).
    Open(String),
    /// A new skill in lulu's global folder, or the workspace's (`--project`).
    New { name: String, project: bool },
    /// Remove a skill from lulu's folders; a client asks first.
    Remove(String),
    /// Trust a project skill for good, or take the pin away.
    Trust { name: String, trust: bool },
    /// Turn a skill on or off.
    Switch { name: String, on: bool },
    /// Read skills from one more folder, global or project.
    FolderAdd(String),
    /// Stop reading a folder the user added.
    FolderRemove(String),
    /// Turn a listed folder on or off.
    FolderSwitch { path: String, on: bool },
    /// The words did not make a command: say how to write one.
    Usage,
}

/// How the forms of `/skills` are written.
pub const USAGE: &str = "Usage: /skills [text], or /skills new <name> [--project], \
     remove <name>, trust <name>, untrust <name>, on <name>, off <name>, \
     folder add <path>, folder remove <path>, folder on <path>, folder off <path>";

/// Read what follows `/skills`. A first word that is not a verb is the
/// sheet's filter text, as it always was.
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
        "new" => {
            let project = words[1..].contains(&"--project");
            let names: Vec<&&str> = words[1..]
                .iter()
                .filter(|word| **word != "--project")
                .collect();
            match names.as_slice() {
                [name] => Command::New {
                    name: (**name).to_string(),
                    project,
                },
                _ => Command::Usage,
            }
        }
        "remove" => named(Command::Remove),
        "trust" => named(|name| Command::Trust { name, trust: true }),
        "untrust" => named(|name| Command::Trust { name, trust: false }),
        "on" => named(|name| Command::Switch { name, on: true }),
        "off" => named(|name| Command::Switch { name, on: false }),
        "folder" => parse_folder(arg),
        _ => Command::Open(arg.trim().to_string()),
    }
}

/// Read what follows `/skills folder`: a verb, then the rest of the line as
/// the path, which may hold spaces.
fn parse_folder(arg: &str) -> Command {
    let (_, after_folder) = split_word(arg);
    let (verb, path) = split_word(after_folder);
    if path.is_empty() {
        return Command::Usage;
    }
    let path = path.to_string();
    match verb.to_ascii_lowercase().as_str() {
        "add" => Command::FolderAdd(path),
        "remove" => Command::FolderRemove(path),
        "on" => Command::FolderSwitch { path, on: true },
        "off" => Command::FolderSwitch { path, on: false },
        _ => Command::Usage,
    }
}

/// The first word of `text` and the rest of it, trimmed.
fn split_word(text: &str) -> (&str, &str) {
    let text = text.trim();
    match text.find(char::is_whitespace) {
        Some(at) => (&text[..at], text[at..].trim()),
        None => (text, ""),
    }
}

/// Where a `/skills` form acts: the config in use, the session's profile, and
/// the agent's own workspace folders (the ones its skills capability reads),
/// so what a form writes is what the agent reads. `plugin_roots` are the
/// plugins whose skills it reads too (the plugins capability's answer under
/// `config`).
#[derive(Debug, Clone, Copy)]
pub struct Place<'a> {
    pub config: &'a Config,
    pub profile: Profile,
    pub workspace_dirs: &'a [PathBuf],
    pub plugin_roots: &'a [PluginSkillRoot],
}

impl Place<'_> {
    /// The skills the session's profile finds here, with their trust and
    /// switches.
    #[must_use]
    pub fn entries(&self) -> Vec<Entry> {
        entries(
            self.config,
            self.profile,
            self.workspace_dirs,
            self.plugin_roots,
        )
    }

    /// The folders the session lists, with the skills each holds and its
    /// switch.
    #[must_use]
    pub fn folder_rows(&self) -> Vec<FolderRow> {
        folder_rows(
            self.config,
            self.profile,
            self.workspace_dirs,
            self.plugin_roots,
            &self.entries(),
        )
    }
}

/// What a client does next for a `/skills` form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    /// Open the client's Skills sheet, its search holding the text.
    Open(String),
    /// Write the changes to the config, reload the agent, then say the words.
    Save(Saved),
    /// Ask before the skill is removed; on a yes, [`Removal::confirm`].
    Ask(Removal),
    /// Nothing was done; say why.
    Refuse(String),
}

/// A form that changed something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    /// What the config takes, in order.
    pub changes: Vec<Change>,
    /// What the client says once the agent has it.
    pub words: String,
    /// The `SKILL.md` of a skill just written, for a client that opens it.
    pub created: Option<PathBuf>,
}

/// A removal waiting on its question: the skill, by its name and its own
/// folder, so a yes removes the skill that was asked about and no other.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removal {
    pub name: String,
    /// The skill's folder.
    pub dir: PathBuf,
    /// What a client asks.
    pub question: String,
    /// Where the skill is, under the question (`.lulu/skills`).
    pub detail: String,
}

impl Removal {
    /// The removal of `entry`, or why lulu does not remove it: it is in
    /// another agent's folder.
    ///
    /// # Errors
    ///
    /// The skill is not in one of lulu's folders; in words to show.
    pub fn of(entry: &Entry) -> Result<Self, String> {
        if !entry.removable() {
            return Err(format!(
                "{} is in {}, {}; lulu removes only the skills in its own folders.",
                entry.skill.name,
                entry.folder_label(),
                entry
                    .managed_by()
                    .unwrap_or_else(|| "not lulu's".to_string())
            ));
        }
        Ok(Self {
            name: entry.skill.name.clone(),
            dir: entry.skill.dir.clone(),
            question: remove_question(&entry.skill.name),
            detail: entry.folder_label(),
        })
    }

    /// The question was answered yes: remove the skill it asked about, if
    /// `place` still lists it by that name in that folder.
    #[must_use]
    pub fn confirm(&self, place: &Place<'_>) -> Step {
        let found = place.entries();
        let Some(entry) = found
            .iter()
            .find(|entry| entry.skill.name == self.name && entry.skill.dir == self.dir)
        else {
            return Step::Refuse(format!(
                "Skill {} changed before it was removed; nothing was removed.",
                self.name
            ));
        };
        match remove_entry(entry) {
            Ok(removed) => Step::Save(Saved {
                words: removed.words(),
                changes: removed.changes,
                created: None,
            }),
            Err(words) => Step::Refuse(words),
        }
    }
}

/// Carry out `command` against `place`: what each form does and says, the
/// same in every client.
#[must_use]
pub fn run(command: Command, place: &Place<'_>) -> Step {
    let found = || place.entries();
    let saved = |result: Result<(Change, String), String>| match result {
        Ok((change, words)) => Step::Save(Saved {
            changes: vec![change],
            words,
            created: None,
        }),
        Err(words) => Step::Refuse(words),
    };
    match command {
        Command::Open(text) => Step::Open(text),
        Command::Usage => Step::Refuse(USAGE.to_string()),
        Command::New { name, project } => match create(&name, project, place) {
            Ok(created) => Step::Save(Saved {
                words: created.words(),
                created: Some(created.skill_md),
                changes: created.changes,
            }),
            Err(words) => Step::Refuse(words),
        },
        Command::Remove(name) => match find(&found(), &name) {
            None => Step::Refuse(unknown(&name)),
            Some(entry) => match Removal::of(entry) {
                Ok(removal) => Step::Ask(removal),
                Err(words) => Step::Refuse(words),
            },
        },
        Command::Trust { name, trust: on } => saved(trust(&name, on, &found())),
        Command::Switch { name, on } => saved(switch(&name, on, &found())),
        Command::FolderAdd(path) => saved(folder_add(&path, place)),
        Command::FolderRemove(path) => saved(folder_remove(&path, &place.folder_rows())),
        Command::FolderSwitch { path, on } => saved(folder_switch(&path, on, &place.folder_rows())),
    }
}

/// What a folder chosen in a client's own chooser comes to, the same in every
/// client that has one (a typed path is [`Command::FolderAdd`], and keeps its
/// own rule: an absolute path is global).
///
/// A folder inside the session's first workspace folder is added as a project
/// folder, by its path from the workspace, so that picking a repository's
/// content never makes it always trusted; any other is a global folder (spelled
/// `~/…` under the home), and with no workspace every one is. A folder already
/// listed, whatever its spelling, is not added again: an off one a switch owns
/// is turned on (the words of `/skills folder on`), and one that is on, lulu's
/// own or a plugin's is refused in words that name its row. Everything else is
/// [`Command::FolderAdd`] and says its words.
#[must_use]
pub fn pick(path: &Path, place: &Place<'_>) -> Step {
    let spelled = match picked_spelling(path, place) {
        Ok(spelled) => spelled,
        Err(words) => return Step::Refuse(words),
    };
    let rows = place.folder_rows();
    let listed = listed_folder(&spelled, &rows)
        .map(|(folder, listed)| listed.or_else(|| located_row(&folder, place, &rows)));
    match listed {
        Err(words) => Step::Refuse(words),
        Ok(None) => run(Command::FolderAdd(spelled), place),
        Ok(Some(row)) => match (&row.folder, row.on) {
            (Folder::Convention | Folder::Added, false) => run(
                Command::FolderSwitch {
                    path: row.label.clone(),
                    on: true,
                },
                place,
            ),
            (Folder::Convention | Folder::Added, true) => {
                Step::Refuse(format!("{} is listed already.", row.label))
            }
            (Folder::Lulu, _) => Step::Refuse(format!(
                "{} is lulu's own folder; lulu always reads it.",
                row.label
            )),
            (Folder::Plugin(_), _) => Step::Refuse(format!(
                "{} is a plugin's folder; its skills follow the plugin.",
                row.label
            )),
        },
    }
}

/// How a chosen folder is written as a folder to read skills from: its path
/// from the workspace when it is inside the first workspace folder (as that
/// folder is spelled, or really), else the path itself. The spelling is kept
/// only when it names the folder chosen, read back as the config reads it: a
/// folder inside the workspace named `~` would otherwise come back as the
/// home's, global, and a name the spelling trims or cannot hold as another
/// folder.
///
/// A folder in another of the session's workspace folders is refused: lulu
/// reads project skills only in the first, and as a global folder that
/// project's content would be always trusted.
///
/// # Errors
///
/// The folder is the workspace itself, which holds the project and is no
/// skills folder; it is in another workspace folder; or its spelling names
/// another folder, or none; in words to show.
fn picked_spelling(path: &Path, place: &Place<'_>) -> Result<String, String> {
    let workspace = place.workspace_dirs.first();
    let inside = workspace.and_then(|workspace| within(path, workspace));
    if let (None, Some(first)) = (&inside, workspace) {
        if let Some(other) = place.workspace_dirs[1..]
            .iter()
            .find(|other| within(path, other).is_some())
        {
            return Err(format!(
                "{} is in {}, another folder of this project; lulu reads project skills only in {}.",
                path.display(),
                other.display(),
                first.display()
            ));
        }
    }
    let (spelled, kind, at) = match (inside, workspace) {
        (Some(relative), _) if relative.as_os_str().is_empty() => {
            return Err(format!(
                "{} is the project itself; choose a folder inside it, or one outside.",
                path.display()
            ));
        }
        (Some(relative), Some(workspace)) => (
            relative.display().to_string(),
            SkillRoot::Project,
            workspace.join(relative),
        ),
        _ => (
            path.display().to_string(),
            SkillRoot::Global,
            path.to_path_buf(),
        ),
    };
    let folder = FolderPath::parse(&spelled)?;
    let names_it = folder.kind() == kind
        && folder
            .locate(
                std::env::home_dir().as_deref(),
                workspace.map(PathBuf::as_path),
            )
            .is_some_and(|(base, relative)| base.join(relative) == at);
    if !names_it {
        return Err(format!(
            "{} has a name lulu cannot keep as a skills folder; choose another folder.",
            path.display()
        ));
    }
    Ok(spelled)
}

/// `path` from `dir` when it is `dir` or inside it, as the two are spelled
/// or where they really are (a link, another case on a volume that ignores
/// it).
fn within(path: &Path, dir: &Path) -> Option<PathBuf> {
    path.strip_prefix(dir)
        .map(Path::to_path_buf)
        .ok()
        .or_else(|| {
            let (path, dir) = (path.canonicalize().ok()?, dir.canonicalize().ok()?);
            path.strip_prefix(dir).ok().map(Path::to_path_buf)
        })
}

/// The listed folder a typed `path` names, matched through its canonical
/// spelling, with that spelling.
fn listed_folder<'a>(
    path: &str,
    rows: &'a [FolderRow],
) -> Result<(FolderPath, Option<&'a FolderRow>), String> {
    let spelled = FolderPath::parse(path)?;
    let row = rows.iter().find(|row| row.label == spelled.spelled());
    Ok((spelled, row))
}

/// The listed row of the folder `folder` is at, whatever it is spelled: an
/// absolute path that is the workspace's `.lulu/skills`, a plugin's folder or
/// a convention's project folder is that row.
fn located_row<'a>(
    folder: &FolderPath,
    place: &Place<'_>,
    rows: &'a [FolderRow],
) -> Option<&'a FolderRow> {
    let (base, relative) = folder.locate(
        std::env::home_dir().as_deref(),
        place.workspace_dirs.first().map(PathBuf::as_path),
    )?;
    let at = base.join(relative);
    let label = folders_for_profile(
        place.config,
        place.profile,
        place.workspace_dirs,
        place.plugin_roots,
    )
    .into_iter()
    .find(|listed| listed.path == at)?
    .label;
    rows.iter().find(|row| row.label == label)
}

/// Read skills from the folder `path`, which need not exist yet.
///
/// # Errors
///
/// The path is no folder a skill can be read from, or it is listed already,
/// by this spelling or another; in words to show.
pub(crate) fn folder_add(path: &str, place: &Place<'_>) -> Result<(Change, String), String> {
    let rows = place.folder_rows();
    let (folder, listed) = listed_folder(path, &rows)?;
    let spelled = folder.spelled();
    if let Some(row) = listed.or_else(|| located_row(&folder, place, &rows)) {
        let label = &row.label;
        return Err(match (&row.folder, row.on) {
            (Folder::Convention, false) => format!(
                "{spelled} is a folder lulu already lists; turn it on with /skills folder on {label}."
            ),
            (Folder::Lulu, _) => {
                format!("{spelled} is lulu's own folder; lulu always reads it.")
            }
            (Folder::Plugin(_), _) => {
                format!("{spelled} is a plugin's folder; /plugins manages it.")
            }
            (Folder::Convention | Folder::Added, _) if label == spelled => {
                format!("{spelled} is listed already.")
            }
            (Folder::Convention | Folder::Added, _) => {
                format!("{spelled} is listed already, as {label}.")
            }
        });
    }
    let words = match folder.kind() {
        SkillRoot::Global => {
            format!("Reading skills from {spelled}: always trusted, in every project.")
        }
        SkillRoot::Project => format!(
            "Reading skills from {spelled} in each project: its skills ask before they load."
        ),
    };
    Ok((
        Change::Folder {
            path: spelled.to_string(),
            on: true,
        },
        words,
    ))
}

/// Stop reading the folder `path`, which the user added.
///
/// # Errors
///
/// The path is no folder, is not listed, or is not one the user added (a
/// convention's folder is turned off, lulu's own and a plugin's are not
/// theirs to remove); in words to show.
pub(crate) fn folder_remove(path: &str, rows: &[FolderRow]) -> Result<(Change, String), String> {
    let (folder, listed) = listed_folder(path, rows)?;
    let spelled = folder.spelled();
    let Some(row) = listed else {
        return Err(not_listed(spelled));
    };
    let Some(change) = row.remove() else {
        return Err(match &row.folder {
            Folder::Lulu => {
                format!("{spelled} is lulu's own folder; lulu always reads it and cannot remove it.")
            }
            Folder::Plugin(_) => format!("{spelled} is a plugin's folder; /plugins manages it."),
            Folder::Convention | Folder::Added => format!(
                "{spelled} is a folder lulu lists and cannot remove; turn it off with /skills folder off {spelled}."
            ),
        });
    };
    Ok((
        change,
        format!("No longer reading skills from {spelled}; the folder itself is untouched."),
    ))
}

/// Turn the listed folder `path` on or off.
///
/// # Errors
///
/// The path is no folder or is not listed, or its folder has no switch here:
/// lulu's own is always read and a plugin's follows the plugin; in words to
/// show.
pub(crate) fn folder_switch(
    path: &str,
    on: bool,
    rows: &[FolderRow],
) -> Result<(Change, String), String> {
    let (folder, listed) = listed_folder(path, rows)?;
    let spelled = folder.spelled();
    let Some(row) = listed else {
        return Err(not_listed(spelled));
    };
    let Some(Change::Folder { path: key, .. }) = row.switch() else {
        return Err(match &row.folder {
            Folder::Plugin(_) => {
                format!("{spelled} is a plugin's folder; switch the plugin in /plugins.")
            }
            _ => format!("{spelled} is lulu's own folder: lulu always reads its own folders."),
        });
    };
    let words = if on {
        format!("Skills folder {spelled} is on.")
    } else {
        format!("Skills folder {spelled} is off: its skills are not read.")
    };
    Ok((Change::Folder { path: key, on }, words))
}

/// The words for a folder no row lists.
fn not_listed(spelled: &str) -> String {
    format!("{spelled} is not a listed skills folder; add it with /skills folder add {spelled}.")
}

/// A skill lulu wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Created {
    pub name: String,
    /// Its `SKILL.md`, for the client to open or print.
    pub skill_md: PathBuf,
    /// What the config takes: the skill on (a key an earlier skill of its
    /// folder left off is cleared), and for a project skill its pin: lulu
    /// wrote it, and the pin is to this content, so an edit by anyone asks
    /// again.
    pub changes: Vec<Change>,
}

impl Created {
    /// What a client says.
    #[must_use]
    pub fn words(&self) -> String {
        format!(
            "Created skill {} at {}; edit its SKILL.md.",
            self.name,
            self.skill_md.display()
        )
    }
}

/// The `SKILL.md` lulu writes for a new skill.
fn template(name: &str) -> String {
    format!(
        "---\nname: {name}\ndescription: Say in one line when this skill should be used.\n---\n\
         Write the steps the agent follows when it uses this skill.\n"
    )
}

/// Write a new skill named `name` in lulu's global folder, or with
/// `project` in the first workspace folder's `.lulu/skills`.
///
/// # Errors
///
/// The name is not one a skill may have; a skill of that name is listed
/// already, or a folder of that kind holds one under any profile (lulu's
/// folders win a name clash, so the new skill would hide it); there is no
/// workspace for a project skill; lulu's folder is a link, or holds as many
/// skills as lulu reads; or the file could not be written. Each in words to
/// show.
pub(crate) fn create(name: &str, project: bool, place: &Place<'_>) -> Result<Created, String> {
    validate_name(name).map_err(|error| format!("Not created: {error}."))?;
    if let Some(entry) = find(&place.entries(), name) {
        return Err(taken(name, &entry.folder_label()));
    }
    let kind = if project {
        SkillRoot::Project
    } else {
        SkillRoot::Global
    };
    // Every folder is listed under every profile, on or off: lulu's skill
    // would hide one in any of them once it is on.
    for folder in folders_for_profile(place.config, place.profile, place.workspace_dirs, &[]) {
        if folder.kind == kind && std::fs::symlink_metadata(folder.path.join(name)).is_ok() {
            return Err(taken(name, &folder.label));
        }
    }
    let (base, relative) = if project {
        let workspace = place
            .workspace_dirs
            .first()
            .ok_or("No project to put a project skill in.")?;
        (workspace.clone(), LULU_PROJECT_RELATIVE)
    } else {
        (
            StorageDirs::lulu_home().root().to_path_buf(),
            LULU_GLOBAL_RELATIVE,
        )
    };
    let root = real_folder(&base, relative)?;
    let held = std::fs::read_dir(&root).map_or(0, |entries| entries.flatten().count());
    if held >= MAX_SKILLS {
        return Err(format!(
            "{} holds {MAX_SKILLS} skills, the most lulu reads; remove one first.",
            folder_label(&root, project.then_some(base.as_path()), &Folder::Lulu)
        ));
    }
    let dir = root.join(name);
    let text = template(name);
    let skill_md = dir.join("SKILL.md");
    secure_storage::ensure_private_dir(&dir)
        .and_then(|()| secure_storage::write_private_atomic(&skill_md, text.as_bytes()))
        .map_err(|error| format!("Not created: {error}."))?;
    let mut changes = vec![Change::On {
        key: switch_key_for_dir(&dir),
    }];
    if project {
        // `base` is the workspace its discovery keys the pin by.
        changes.push(Change::Pin {
            key: trust_key(&base, name),
            hash: sha256_hex(text.as_bytes()),
        });
    }
    Ok(Created {
        name: name.to_string(),
        skill_md,
        changes,
    })
}

/// The words for a name a folder holds already.
fn taken(name: &str, folder: &str) -> String {
    format!("A skill named {name} is already in {folder}; pick another name.")
}

/// `base`'s `relative` folder, made when it is missing: never through a link,
/// since discovery reads no folder that is one and a skill written there
/// would never be listed.
fn real_folder(base: &Path, relative: &str) -> Result<PathBuf, String> {
    let mut at = base.to_path_buf();
    for part in Path::new(relative).components() {
        at.push(part);
        if std::fs::symlink_metadata(&at).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return Err(format!(
                "{} is a link; lulu writes skills only in a real folder.",
                at.display()
            ));
        }
    }
    Ok(at)
}

/// A skill lulu removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    pub name: String,
    /// What the config no longer needs: its trust pin and its off entry.
    pub changes: Vec<Change>,
}

impl Removed {
    /// What a client says.
    #[must_use]
    pub fn words(&self) -> String {
        format!("Removed skill {}.", self.name)
    }
}

/// What a client asks before it removes a skill.
#[must_use]
pub fn remove_question(name: &str) -> String {
    format!("Remove skill {name}? Its folder is deleted.")
}

/// What a client asks before it stops reading a folder the user added
/// (`label` as its row shows it). Nothing on disk is touched, and the folder
/// can be added back.
#[must_use]
pub fn folder_remove_question(label: &str) -> String {
    format!("Stop reading skills from {label}? The folder stays on disk.")
}

/// The words for a name no listed skill has.
#[must_use]
pub fn unknown(name: &str) -> String {
    format!("No skill named {name}; /skills lists them.")
}

/// Delete the folder of `entry`, which must be in one of lulu's own folders.
///
/// # Errors
///
/// It is in another agent's folder, or the folder could not be deleted; each
/// in words to show.
pub(crate) fn remove_entry(entry: &Entry) -> Result<Removed, String> {
    let removal = Removal::of(entry)?;
    let real_dir = std::fs::symlink_metadata(&removal.dir).is_ok_and(|meta| meta.is_dir());
    if !real_dir {
        return Err(format!(
            "{} is not a folder lulu can remove.",
            removal.dir.display()
        ));
    }
    std::fs::remove_dir_all(&removal.dir).map_err(|error| format!("Not removed: {error}."))?;
    let mut changes = vec![Change::On {
        key: switch_key(&entry.skill),
    }];
    if let Some(unpin) = entry.trust_change(false) {
        changes.push(unpin);
    }
    Ok(Removed {
        name: removal.name,
        changes,
    })
}

/// Trust the project skill `name` for good, or take its pin away.
///
/// # Errors
///
/// No listed skill has the name, or its trust is no choice (a global skill,
/// or a project skill with no workspace to key a pin by).
pub(crate) fn trust(name: &str, trust: bool, found: &[Entry]) -> Result<(Change, String), String> {
    let entry = find(found, name).ok_or_else(|| unknown(name))?;
    if entry.skill.root == SkillRoot::Global {
        return Err(format!("{name} is a global skill: it is always trusted."));
    }
    let change = entry
        .trust_change(trust)
        .ok_or_else(|| format!("{name} has no project to keep its trust in."))?;
    let words = if trust {
        format!("Trusted skill {name}: it loads without asking.")
    } else {
        format!("Skill {name} asks before it loads again.")
    };
    Ok((change, words))
}

/// Turn the skill `name` on or off.
///
/// # Errors
///
/// No listed skill has the name.
pub(crate) fn switch(name: &str, on: bool, found: &[Entry]) -> Result<(Change, String), String> {
    let entry = find(found, name).ok_or_else(|| unknown(name))?;
    let key = switch_key(&entry.skill);
    Ok(if on {
        (Change::On { key }, format!("Skill {name} is on."))
    } else {
        (
            Change::Off { key },
            format!("Skill {name} is off: /skills lists it, and nothing else offers it."),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SkillsConfigExt as _;

    #[test]
    fn the_forms_of_skills_are_read_and_anything_else_is_the_filter() {
        assert_eq!(parse(""), Command::Open(String::new()));
        assert_eq!(parse("reload"), Command::Open("reload".to_string()));
        assert_eq!(parse("rev"), Command::Open("rev".to_string()));
        assert_eq!(
            parse("new review"),
            Command::New {
                name: "review".to_string(),
                project: false
            }
        );
        assert_eq!(
            parse("new --project review"),
            Command::New {
                name: "review".to_string(),
                project: true
            }
        );
        assert_eq!(
            parse("remove review"),
            Command::Remove("review".to_string())
        );
        assert_eq!(
            parse("untrust review"),
            Command::Trust {
                name: "review".to_string(),
                trust: false
            }
        );
        assert_eq!(
            parse("off review"),
            Command::Switch {
                name: "review".to_string(),
                on: false
            }
        );
        assert_eq!(parse("new"), Command::Usage);
        assert_eq!(parse("remove a b"), Command::Usage);
    }

    fn place<'a>(cfg: &'a Config, profile: Profile, dirs: &'a [PathBuf]) -> Place<'a> {
        crate::tests::scratch_home();
        Place {
            config: cfg,
            profile,
            workspace_dirs: dirs,
            plugin_roots: &[],
        }
    }

    /// `place` with the plugins whose skills are read.
    fn place_with<'a>(
        cfg: &'a Config,
        dirs: &'a [PathBuf],
        plugin_roots: &'a [PluginSkillRoot],
    ) -> Place<'a> {
        Place {
            plugin_roots,
            ..place(cfg, Profile::Agents, dirs)
        }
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

    fn write_skill(dir: &Path, name: &str) {
        let dir = dir.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: d\n---\nbody\n"),
        )
        .unwrap();
    }

    fn new(name: &str) -> Command {
        Command::New {
            name: name.to_string(),
            project: true,
        }
    }

    #[test]
    fn a_project_skill_is_created_pinned_listed_and_removed_with_its_config() {
        let workspace = tempfile::tempdir().unwrap();
        let dirs = [workspace.path().to_path_buf()];
        let mut cfg = Config::default();

        let created = saved(
            run(new("review"), &place(&cfg, Profile::Off, &dirs)),
            &mut cfg,
        );
        let skill_md = created.created.unwrap();
        assert!(skill_md.ends_with(".lulu/skills/review/SKILL.md"));
        assert!(created.words.starts_with("Created skill review at "));

        let found = place(&cfg, Profile::Off, &dirs).entries();
        let entry = find(&found, "review").unwrap();
        assert!(
            entry.pinned(),
            "lulu wrote it, so it is trusted to that content"
        );
        assert!(entry.on && entry.removable());

        let again = refused(run(new("review"), &place(&cfg, Profile::Off, &dirs)));
        assert!(again.contains("already in .lulu/skills"), "{again}");
        let bad = refused(run(new("Bad Name"), &place(&cfg, Profile::Off, &dirs)));
        assert!(bad.starts_with("Not created"), "{bad}");

        let off = Command::Switch {
            name: "review".to_string(),
            on: false,
        };
        let words = saved(run(off, &place(&cfg, Profile::Off, &dirs)), &mut cfg).words;
        assert!(words.starts_with("Skill review is off"));
        assert_eq!(cfg.skills_off(), [switch_key(&entry.skill)].into());

        let remove = Command::Remove("review".to_string());
        let Step::Ask(removal) = run(remove.clone(), &place(&cfg, Profile::Off, &dirs)) else {
            panic!("a removal asks first");
        };
        assert_eq!(removal.question, remove_question("review"));
        assert_eq!(removal.detail, ".lulu/skills");
        assert!(skill_md.exists(), "nothing is removed before the yes");
        let gone = saved(removal.confirm(&place(&cfg, Profile::Off, &dirs)), &mut cfg);
        assert_eq!(gone.words, "Removed skill review.");
        assert!(!skill_md.exists(), "its folder is gone");
        assert!(cfg.skills_off().is_empty() && cfg.skills_trusted_pins().is_empty());
        assert_eq!(
            refused(run(remove, &place(&cfg, Profile::Off, &dirs))),
            unknown("review")
        );
    }

    #[test]
    fn lulu_never_removes_a_convention_skill() {
        let workspace = tempfile::tempdir().unwrap();
        write_skill(&workspace.path().join(".claude/skills"), "theirs");
        let dirs = [workspace.path().to_path_buf()];
        let mut cfg = Config::default();
        let at = place(&cfg, Profile::Claude, &dirs);
        let words = refused(run(Command::Remove("theirs".to_string()), &at));
        assert!(words.contains("managed by Claude Code"), "{words}");
        assert!(workspace
            .path()
            .join(".claude/skills/theirs/SKILL.md")
            .exists());
        let trust = Command::Trust {
            name: "theirs".to_string(),
            trust: true,
        };
        let pinned = saved(run(trust, &at), &mut cfg);
        assert!(
            matches!(pinned.changes.as_slice(), [Change::Pin { .. }]),
            "it is trusted like any other"
        );
    }

    /// A new skill would win a name clash, so a name another profile's
    /// folder of that kind holds is refused: the Claude profile's
    /// `.claude/skills/review` is not hidden by a skill made under Off.
    #[test]
    fn a_new_skill_never_hides_another_profiles_skill() {
        let workspace = tempfile::tempdir().unwrap();
        write_skill(&workspace.path().join(".claude/skills"), "review");
        let dirs = [workspace.path().to_path_buf()];
        let cfg = Config::default();
        let words = refused(run(new("review"), &place(&cfg, Profile::Off, &dirs)));
        assert!(words.contains("already in .claude/skills"), "{words}");
        assert!(!workspace.path().join(".lulu").exists());
    }

    /// Discovery reads no folder that is a link, so lulu writes none there:
    /// a skill written through it would never be listed.
    #[cfg(unix)]
    #[test]
    fn a_new_skill_is_never_written_through_a_link() {
        let workspace = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(elsewhere.path(), workspace.path().join(".lulu")).unwrap();
        let dirs = [workspace.path().to_path_buf()];
        let cfg = Config::default();
        let words = refused(run(new("review"), &place(&cfg, Profile::Off, &dirs)));
        assert!(words.contains("is a link"), "{words}");
        assert!(std::fs::read_dir(elsewhere.path())
            .unwrap()
            .next()
            .is_none());
    }

    /// A folder that holds as many skills as discovery reads takes no more:
    /// the new one would never be listed.
    #[test]
    fn a_full_folder_takes_no_new_skill() {
        let workspace = tempfile::tempdir().unwrap();
        let folder = workspace.path().join(".lulu/skills");
        for at in 0..MAX_SKILLS {
            write_skill(&folder, &format!("s{at:02}"));
        }
        let dirs = [workspace.path().to_path_buf()];
        let cfg = Config::default();
        let words = refused(run(new("zzz"), &place(&cfg, Profile::Off, &dirs)));
        assert!(words.contains("the most lulu reads"), "{words}");
    }

    /// A yes removes the skill the question named, by its folder: when
    /// another skill of the name took its place in the list meanwhile,
    /// nothing is removed.
    #[test]
    fn a_removal_removes_only_the_skill_it_asked_about() {
        let workspace = tempfile::tempdir().unwrap();
        let dirs = [workspace.path().to_path_buf()];
        let mut cfg = Config::default();
        saved(
            run(new("shadowed"), &place(&cfg, Profile::Off, &dirs)),
            &mut cfg,
        );
        let Step::Ask(removal) = run(
            Command::Remove("shadowed".to_string()),
            &place(&cfg, Profile::Off, &dirs),
        ) else {
            panic!("a removal asks first");
        };
        // A global skill of the name wins the clash before the answer.
        let global = crate::tests::scratch_home().join(LULU_GLOBAL_RELATIVE);
        write_skill(&global, "shadowed");
        let words = refused(removal.confirm(&place(&cfg, Profile::Off, &dirs)));
        std::fs::remove_dir_all(global.join("shadowed")).unwrap();
        assert!(words.contains("nothing was removed"), "{words}");
        assert!(removal.dir.join("SKILL.md").exists());
    }

    fn folder_command(text: &str) -> Command {
        parse(&format!("folder {text}"))
    }

    #[test]
    fn the_folder_forms_are_read_with_the_rest_of_the_line_as_the_path() {
        assert_eq!(
            folder_command("add ~/My Skills/x"),
            Command::FolderAdd("~/My Skills/x".to_string())
        );
        assert_eq!(
            folder_command("Remove   .claude/skills "),
            Command::FolderRemove(".claude/skills".to_string())
        );
        assert_eq!(
            folder_command("on tools"),
            Command::FolderSwitch {
                path: "tools".to_string(),
                on: true
            }
        );
        assert_eq!(
            folder_command("OFF  a b"),
            Command::FolderSwitch {
                path: "a b".to_string(),
                on: false
            }
        );
        for usage in [
            "folder",
            "folder add",
            "folder  on ",
            "folder frob x",
            "folder x",
        ] {
            assert_eq!(parse(usage), Command::Usage, "{usage}");
        }
        assert!(USAGE.contains("folder add <path>") && USAGE.contains("folder off <path>"));
        assert_eq!(parse("folders"), Command::Open("folders".to_string()));
    }

    /// Every folder form against a workspace and one plugin: what each saves
    /// and says, and what it refuses and why.
    #[test]
    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    fn the_folder_forms_save_or_refuse_in_words() {
        let workspace = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let dirs = [workspace.path().to_path_buf()];
        let plugin = PluginSkillRoot {
            plugin: "notes".to_string(),
            plugin_dir: crate::tests::scratch_home().join("plugins/ops-notes"),
        };
        let mut cfg = Config::default();
        let roots = std::slice::from_ref(&plugin);
        let add = |path: &str| Command::FolderAdd(path.to_string());
        let remove = |path: &str| Command::FolderRemove(path.to_string());
        let switch = |path: &str, on| Command::FolderSwitch {
            path: path.to_string(),
            on,
        };
        let plugin_label = {
            let rows = place_with(&cfg, &dirs, roots).folder_rows();
            rows.iter()
                .find(|row| row.folder == Folder::Plugin("notes".to_string()))
                .unwrap()
                .label
                .clone()
        };

        // Add: global and project, each with its words and its change.
        let absolute = elsewhere.path().join("skills").display().to_string();
        let words = saved(
            run(
                add(&format!("{absolute}/")),
                &place_with(&cfg, &dirs, roots),
            ),
            &mut cfg,
        )
        .words;
        assert_eq!(
            words,
            format!("Reading skills from {absolute}: always trusted, in every project.")
        );
        let words = saved(
            run(add("./.github/skills/"), &place_with(&cfg, &dirs, roots)),
            &mut cfg,
        )
        .words;
        assert_eq!(
            words,
            "Reading skills from .github/skills in each project: its skills ask before they load."
        );
        saved(
            run(add("~/my-skills"), &place_with(&cfg, &dirs, roots)),
            &mut cfg,
        );
        assert_eq!(
            cfg.skills_folders()
                .iter()
                .map(|folder| (folder.path.as_str(), folder.on))
                .collect::<Vec<_>>(),
            [
                (absolute.as_str(), true),
                (".github/skills", true),
                ("~/my-skills", true)
            ]
        );
        let rows = place_with(&cfg, &dirs, roots).folder_rows();
        let added: Vec<&str> = rows
            .iter()
            .filter(|row| row.folder == Folder::Added)
            .map(|row| row.label.as_str())
            .collect();
        assert_eq!(added, [absolute.as_str(), "~/my-skills", ".github/skills"]);

        // Add refuses what it cannot or already lists, by any spelling: an
        // absolute path to a folder the workspace's rows list is that row.
        let doubled = format!("{absolute}//");
        let inside = |relative: &str| workspace.path().join(relative).display().to_string();
        let (own, claude, agents) = (
            inside(".lulu/skills"),
            inside(".claude/skills"),
            inside(".agents/skills/"),
        );
        for (typed, expected) in [
            (own.as_str(), "lulu's own folder"),
            (
                claude.as_str(),
                "turn it on with /skills folder on .claude/skills",
            ),
            (agents.as_str(), "listed already, as .agents/skills"),
            ("../x", "`..` is not allowed"),
            ("", "Usage"),
            ("~", "home directory"),
            (".github/skills", "listed already"),
            (doubled.as_str(), "listed already"),
            (
                ".claude/skills",
                "turn it on with /skills folder on .claude/skills",
            ),
            (
                "~/.claude/skills/",
                "turn it on with /skills folder on ~/.claude/skills",
            ),
            (".agents/skills", "listed already"),
            (".lulu/skills", "lulu's own folder"),
            (plugin_label.as_str(), "/plugins manages it"),
        ] {
            let words = refused(run(
                parse(&format!("folder add {typed}")),
                &place_with(&cfg, &dirs, roots),
            ));
            assert!(words.contains(expected), "{typed}: {words}");
        }

        // Remove: only a folder the user added.
        let words = saved(
            run(
                remove(&format!("{absolute}/")),
                &place_with(&cfg, &dirs, roots),
            ),
            &mut cfg,
        )
        .words;
        assert_eq!(
            words,
            format!("No longer reading skills from {absolute}; the folder itself is untouched.")
        );
        assert_eq!(
            folder_remove_question("~/my-skills"),
            "Stop reading skills from ~/my-skills? The folder stays on disk."
        );
        assert!(cfg
            .skills_folders()
            .iter()
            .all(|folder| folder.path != absolute));
        for (typed, expected) in [
            (
                ".claude/skills",
                "turn it off with /skills folder off .claude/skills",
            ),
            (".lulu/skills", "cannot remove it"),
            (plugin_label.as_str(), "/plugins manages it"),
            ("nowhere/else", "not a listed skills folder"),
            ("../x", "`..` is not allowed"),
        ] {
            let words = refused(run(remove(typed), &place_with(&cfg, &dirs, roots)));
            assert!(words.contains(expected), "{typed}: {words}");
        }

        // On and off: a convention's folder, one added, never lulu's or a plugin's.
        let words = saved(
            run(
                switch(".claude/skills", true),
                &place_with(&cfg, &dirs, roots),
            ),
            &mut cfg,
        )
        .words;
        assert_eq!(words, "Skills folder .claude/skills is on.");
        let words = saved(
            run(
                switch(".github/skills/", false),
                &place_with(&cfg, &dirs, roots),
            ),
            &mut cfg,
        )
        .words;
        assert_eq!(
            words,
            "Skills folder .github/skills is off: its skills are not read."
        );
        let kept: Vec<(String, bool)> = cfg
            .skills_folders()
            .into_iter()
            .map(|folder| (folder.path, folder.on))
            .collect();
        assert_eq!(
            kept,
            [
                (".github/skills".to_string(), false),
                ("~/my-skills".to_string(), true),
                (".claude/skills".to_string(), true),
            ]
        );
        let words = refused(run(
            switch(".lulu/skills", false),
            &place_with(&cfg, &dirs, roots),
        ));
        assert!(
            words.contains("lulu always reads its own folders"),
            "{words}"
        );
        let words = refused(run(
            switch(&plugin_label, true),
            &place_with(&cfg, &dirs, roots),
        ));
        assert!(words.contains("/plugins"), "{words}");
        let words = refused(run(
            switch("nowhere/else", true),
            &place_with(&cfg, &dirs, roots),
        ));
        assert!(
            words.contains("not a listed skills folder")
                && words.contains("/skills folder add nowhere/else"),
            "{words}"
        );
    }

    /// The folder `change` is the one change of.
    fn folder_change(step: Step) -> (Change, String) {
        let Step::Save(Saved {
            mut changes, words, ..
        }) = step
        else {
            panic!("expected a save, got {step:?}");
        };
        assert_eq!(changes.len(), 1, "{changes:?}");
        (changes.remove(0), words)
    }

    /// A folder chosen in a client's chooser: inside the workspace it is a
    /// project folder by its path from it, anywhere else a global one, and with
    /// no workspace every one is global.
    #[test]
    fn a_picked_folder_is_added_by_where_it_is() {
        let workspace = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let dirs = [workspace.path().to_path_buf()];
        let cfg = Config::default();

        let inside = workspace.path().join("tools/ai/skills");
        let (change, words) = folder_change(pick(&inside, &place(&cfg, Profile::Agents, &dirs)));
        assert_eq!(
            change,
            Change::Folder {
                path: "tools/ai/skills".to_string(),
                on: true
            }
        );
        assert_eq!(
            words,
            "Reading skills from tools/ai/skills in each project: its skills ask before they load."
        );

        let outside = elsewhere.path().join("skills");
        let spelled = outside.display().to_string();
        let (change, words) = folder_change(pick(&outside, &place(&cfg, Profile::Agents, &dirs)));
        assert_eq!(
            change,
            Change::Folder {
                path: spelled.clone(),
                on: true
            }
        );
        assert_eq!(
            words,
            format!("Reading skills from {spelled}: always trusted, in every project.")
        );

        // With no workspace a folder is global, however it is placed.
        let (change, _) = folder_change(pick(&inside, &place(&cfg, Profile::Agents, &[])));
        assert_eq!(
            change,
            Change::Folder {
                path: inside.display().to_string(),
                on: true
            }
        );

        // Under the home a global folder is spelled from it.
        if let Some(home) = std::env::home_dir() {
            let under = home.join("picked-skills");
            let (change, _) = folder_change(pick(&under, &place(&cfg, Profile::Agents, &dirs)));
            assert_eq!(
                change,
                Change::Folder {
                    path: "~/picked-skills".to_string(),
                    on: true
                }
            );
        }

        // The workspace itself is no skills folder, and a path that leaves it
        // is no project folder.
        let itself = refused(pick(workspace.path(), &place(&cfg, Profile::Agents, &dirs)));
        assert!(itself.contains("the project itself"), "{itself}");
        let leaving = workspace.path().join("../outside");
        let words = refused(pick(&leaving, &place(&cfg, Profile::Agents, &dirs)));
        assert!(words.contains("`..` is not allowed"), "{words}");
    }

    /// A workspace spelled through a link is still the workspace: the folder
    /// a chooser answers is inside it by its real location.
    #[cfg(unix)]
    #[test]
    fn a_picked_folder_inside_a_linked_workspace_is_a_project_folder() {
        let real = tempfile::tempdir().unwrap();
        let links = tempfile::tempdir().unwrap();
        let link = links.path().join("workspace");
        std::os::unix::fs::symlink(real.path(), &link).unwrap();
        std::fs::create_dir_all(real.path().join("docs/skills")).unwrap();
        let dirs = [link];
        let cfg = Config::default();
        let (change, _) = folder_change(pick(
            &real.path().join("docs/skills"),
            &place(&cfg, Profile::Agents, &dirs),
        ));
        assert_eq!(
            change,
            Change::Folder {
                path: "docs/skills".to_string(),
                on: true
            }
        );
    }

    /// A folder chosen through a link is placed by where it really is: a link
    /// outside the workspace to a folder inside it is a project folder, and a
    /// link inside the workspace stays a project folder, whatever it points
    /// at (discovery never follows it), so no link makes workspace content
    /// global.
    #[cfg(unix)]
    #[test]
    fn a_picked_link_never_makes_workspace_content_global() {
        let workspace = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(workspace.path().join("docs/skills")).unwrap();
        let outward = elsewhere.path().join("to-workspace");
        std::os::unix::fs::symlink(workspace.path().join("docs/skills"), &outward).unwrap();
        let inward = workspace.path().join("vendored");
        std::os::unix::fs::symlink(elsewhere.path(), &inward).unwrap();
        let to_itself = elsewhere.path().join("the-workspace");
        std::os::unix::fs::symlink(workspace.path(), &to_itself).unwrap();
        let dirs = [workspace.path().to_path_buf()];
        let cfg = Config::default();
        for (chosen, relative) in [(&outward, "docs/skills"), (&inward, "vendored")] {
            let (change, words) = folder_change(pick(chosen, &place(&cfg, Profile::Agents, &dirs)));
            assert_eq!(
                change,
                Change::Folder {
                    path: relative.to_string(),
                    on: true
                },
                "{}",
                chosen.display()
            );
            assert!(words.contains("ask before they load"), "{words}");
        }
        let words = refused(pick(&to_itself, &place(&cfg, Profile::Agents, &dirs)));
        assert!(words.contains("the project itself"), "{words}");
    }

    /// A folder in another of the project's workspace folders is refused, by
    /// where it really is: lulu reads project skills only in the first, and
    /// as a global folder that content would be always trusted.
    #[cfg(unix)]
    #[test]
    fn a_picked_folder_in_another_workspace_folder_is_refused() {
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let links = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(second.path().join("docs/skills")).unwrap();
        let through = links.path().join("second");
        std::os::unix::fs::symlink(second.path(), &through).unwrap();
        let dirs = [first.path().to_path_buf(), second.path().to_path_buf()];
        let cfg = Config::default();
        for chosen in [
            second.path().join("docs/skills"),
            through.join("docs/skills"),
            second.path().to_path_buf(),
        ] {
            let words = refused(pick(&chosen, &place(&cfg, Profile::Agents, &dirs)));
            assert_eq!(
                words,
                format!(
                    "{} is in {}, another folder of this project; lulu reads project skills only in {}.",
                    chosen.display(),
                    second.path().display(),
                    first.path().display()
                )
            );
            assert!(!words.contains("/skills folder"), "{words}");
        }
        // Inside the first it is still a project folder.
        let (change, _) = folder_change(pick(
            &first.path().join("docs/skills"),
            &place(&cfg, Profile::Agents, &dirs),
        ));
        assert_eq!(
            change,
            Change::Folder {
                path: "docs/skills".to_string(),
                on: true
            }
        );
    }

    /// A workspace folder whose name the config cannot hold as that project
    /// folder is refused, never kept as another folder: one named `~` would
    /// read back as the home's, global and always trusted, and a name with
    /// space around it as the trimmed one.
    #[test]
    fn a_picked_folder_whose_spelling_names_another_folder_is_refused() {
        let workspace = tempfile::tempdir().unwrap();
        let dirs = [workspace.path().to_path_buf()];
        let cfg = Config::default();
        for relative in ["~/skills", " skills", "skills "] {
            let chosen = workspace.path().join(relative);
            let step = pick(&chosen, &place(&cfg, Profile::Agents, &dirs));
            assert!(
                matches!(step, Step::Refuse(_)),
                "{relative:?} is no project folder it can be kept as: {step:?}"
            );
        }
        let words = refused(pick(
            &workspace.path().join("~/skills"),
            &place(&cfg, Profile::Agents, &dirs),
        ));
        assert!(words.contains("choose another folder"), "{words}");
    }

    /// On a file system that ignores case, a folder inside the workspace
    /// spelled in another case is still inside it: a project folder, never a
    /// global one.
    #[cfg(target_os = "macos")]
    #[test]
    fn a_picked_folder_in_another_case_is_still_inside_the_workspace() {
        let parent = tempfile::tempdir().unwrap();
        let workspace = parent.path().join("Workspace");
        std::fs::create_dir_all(workspace.join("Docs/skills")).unwrap();
        let shouted = parent.path().join("WORKSPACE/Docs/skills");
        if !shouted.exists() {
            return; // a volume that keeps case apart
        }
        let dirs = [workspace];
        let cfg = Config::default();
        let (change, _) = folder_change(pick(&shouted, &place(&cfg, Profile::Agents, &dirs)));
        assert_eq!(
            change,
            Change::Folder {
                path: "Docs/skills".to_string(),
                on: true
            }
        );
    }

    /// A folder already listed is never added twice: an off one that has a
    /// switch is turned on, and the rest are refused in words that name the
    /// row and send nobody to a command.
    #[test]
    fn a_picked_folder_already_listed_is_switched_on_or_refused() {
        let workspace = tempfile::tempdir().unwrap();
        let dirs = [workspace.path().to_path_buf()];
        let plugin = PluginSkillRoot {
            plugin: "notes".to_string(),
            plugin_dir: crate::tests::scratch_home().join("plugins/ops-notes"),
        };
        let roots = std::slice::from_ref(&plugin);
        let mut cfg = Config::default();
        let inside = |relative: &str| workspace.path().join(relative);

        // A convention's folder, off: turned on, in the words of `folder on`.
        let (change, words) = folder_change(pick(
            &inside(".claude/skills"),
            &place_with(&cfg, &dirs, roots),
        ));
        assert_eq!(
            change,
            Change::Folder {
                path: ".claude/skills".to_string(),
                on: true
            }
        );
        assert_eq!(words, "Skills folder .claude/skills is on.");
        change.apply(&mut cfg);

        // The same folder, now on, and one the profile reads.
        for relative in [".claude/skills", ".agents/skills/"] {
            let words = refused(pick(&inside(relative), &place_with(&cfg, &dirs, roots)));
            assert_eq!(
                words,
                format!("{} is listed already.", relative.trim_end_matches('/')),
                "{relative}"
            );
            assert!(!words.contains("/skills folder"), "{words}");
        }

        // A folder the user added: on is refused, off is turned on.
        let added = tempfile::tempdir().unwrap();
        let spelled = added.path().display().to_string();
        let (change, _) = folder_change(pick(added.path(), &place_with(&cfg, &dirs, roots)));
        change.apply(&mut cfg);
        let words = refused(pick(added.path(), &place_with(&cfg, &dirs, roots)));
        assert_eq!(words, format!("{spelled} is listed already."));
        Change::Folder {
            path: spelled.clone(),
            on: false,
        }
        .apply(&mut cfg);
        let (change, words) = folder_change(pick(added.path(), &place_with(&cfg, &dirs, roots)));
        assert_eq!(
            change,
            Change::Folder {
                path: spelled.clone(),
                on: true
            }
        );
        assert_eq!(words, format!("Skills folder {spelled} is on."));

        // Lulu's own folders and a plugin's: whose they are, and no switch.
        let own_global = crate::tests::scratch_home().join(LULU_GLOBAL_RELATIVE);
        for own in [inside(".lulu/skills"), own_global] {
            let words = refused(pick(&own, &place_with(&cfg, &dirs, roots)));
            assert!(words.contains("lulu's own folder"), "{words}");
            assert!(!words.contains("/skills folder"), "{words}");
        }
        let words = refused(pick(
            &plugin
                .plugin_dir
                .join(crate::discovery::PLUGIN_SKILLS_RELATIVE),
            &place_with(&cfg, &dirs, roots),
        ));
        assert!(
            words.contains("a plugin's folder") && !words.contains("manages"),
            "{words}"
        );
    }
}
