//! How the skills capability fails: a folder a person typed that cannot be
//! one, a skill `use_skill` could not load, and a `/skills` form that did
//! nothing.

use std::path::PathBuf;

use capabilities_core::skill_md::SkillMdError;
use model::ToolFault;

use crate::discovery::MAX_SKILLS;

/// What a person is told when a typed folder cannot be one.
const SPELLING_WORDS: &str = "write a folder for every project as ~/… or an absolute path, \
     or a folder inside the workspace such as .claude/skills; `..` is not allowed";

/// Why typed text names no skills folder; in words to show.
#[derive(Debug, thiserror::Error)]
pub enum FolderPathError {
    #[error("The root folder is not a skills folder; name a folder in it.")]
    Root,
    #[error("Name a folder to read skills from.")]
    Empty,
    #[error("~ is the home directory itself; name a folder in it, such as ~/.claude/skills.")]
    HomeItself,
    /// A path that leaves its base (`..`) or names no folder.
    #[error("{text} is not a folder skills can be read from: {}.", SPELLING_WORDS)]
    NotAFolder { text: String },
}

/// Why `use_skill` did not load a skill; what the model reads.
#[derive(Debug, thiserror::Error)]
pub(crate) enum UseSkillError {
    #[error(
        "There is no skill named `{name}`, and no other skill either. Do the task without one."
    )]
    NoSkills { name: String },
    #[error("There is no skill named `{name}`. The skills are: {names}.")]
    NoSuchSkill { name: String, names: String },
    #[error("The `{name}` skill is switched off, so it did not load. Do the task without it, and say in your answer that the skill is off.")]
    SwitchedOff { name: String },
    #[error("The project skill `{name}` is not trusted by the user, so it did not load. Do the task without it, and say in your answer that the user can trust it in /skills.")]
    NotTrusted { name: String },
    #[error("The project skill `{name}` needs the user's approval and this run has nobody to ask, so it did not load. Do the task without it, and say in your answer what you could not do.")]
    NobodyToAsk { name: String },
    /// The person or the policy said no: their words, whole.
    #[error("{0}")]
    Denied(String),
    #[error("Could not read skill file '{file}': {error}")]
    SupportFile { file: String, error: std::io::Error },
    #[error("Could not read skill file: {error}")]
    Unreadable { error: std::io::Error },
    #[error("Skill support file is not valid UTF-8; use workspace tools for binary files inside the workspace.")]
    NotUtf8,
}

impl From<UseSkillError> for ToolFault {
    fn from(error: UseSkillError) -> Self {
        Self::failed(error)
    }
}

/// Why a `/skills` form did nothing: what the person reads, as a refusal.
#[derive(Debug, thiserror::Error)]
pub enum SkillOpError {
    #[error("{name} is in {folder}, {managed}; lulu removes only the skills in its own folders.")]
    NotLulus {
        name: String,
        folder: String,
        managed: String,
    },
    #[error("{}", crate::ops::unknown(.name))]
    Unknown { name: String },
    #[error(
        "{} is in {}, another folder of this project; lulu reads project skills only in {}.",
        .path.display(),
        .other.display(),
        .first.display()
    )]
    OtherWorkspaceFolder {
        path: PathBuf,
        other: PathBuf,
        first: PathBuf,
    },
    #[error("{} is the project itself; choose a folder inside it, or one outside.", .path.display())]
    TheProject { path: PathBuf },
    #[error(transparent)]
    Folder(#[from] FolderPathError),
    #[error("{} has a name lulu cannot keep as a skills folder; choose another folder.", .path.display())]
    NameNotKept { path: PathBuf },
    #[error(
        "{spelled} is a folder lulu already lists; turn it on with /skills folder on {label}."
    )]
    ListedOff { spelled: String, label: String },
    #[error("{spelled} is lulu's own folder; lulu always reads it.")]
    LulusOwn { spelled: String },
    /// A plugin's folder cannot be added or removed here.
    #[error("{spelled} is a plugin's folder; /plugins manages it.")]
    PluginsFolder { spelled: String },
    #[error("{spelled} is listed already.")]
    Listed { spelled: String },
    #[error("{spelled} is listed already, as {label}.")]
    ListedAs { spelled: String, label: String },
    #[error("{spelled} is not a listed skills folder; add it with /skills folder add {spelled}.")]
    NotListed { spelled: String },
    #[error("{spelled} is lulu's own folder; lulu always reads it and cannot remove it.")]
    LulusOwnKept { spelled: String },
    #[error("{spelled} is a folder lulu lists and cannot remove; turn it off with /skills folder off {spelled}.")]
    ListedKept { spelled: String },
    #[error("{spelled} is a plugin's folder; switch the plugin in /plugins.")]
    PluginSwitch { spelled: String },
    #[error("{spelled} is lulu's own folder: lulu always reads its own folders.")]
    LulusOwnSwitch { spelled: String },
    #[error("Not created: {error}.")]
    BadName { error: SkillMdError },
    #[error("A skill named {name} is already in {folder}; pick another name.")]
    Taken { name: String, folder: String },
    #[error("No project to put a project skill in.")]
    NoProject,
    #[error(
        "{folder} holds {} skills, the most lulu reads; remove one first.",
        MAX_SKILLS
    )]
    Full { folder: String },
    #[error("Not created: {error}.")]
    NotWritten { error: std::io::Error },
    #[error("{} is a link; lulu writes skills only in a real folder.", .at.display())]
    Link { at: PathBuf },
    #[error("{} is not a folder lulu can remove.", .dir.display())]
    NotRemovable { dir: PathBuf },
    #[error("Not removed: {error}.")]
    NotRemoved { error: std::io::Error },
    #[error("{name} is a global skill: it is always trusted.")]
    AlwaysTrusted { name: String },
    #[error("{name} has no project to keep its trust in.")]
    NoTrustProject { name: String },
}

impl SkillOpError {
    /// A name no listed skill has: [`crate::ops::unknown`]'s words.
    pub(crate) fn unknown(name: &str) -> Self {
        Self::Unknown {
            name: name.to_string(),
        }
    }

    /// A name a folder holds already.
    pub(crate) fn taken(name: &str, folder: &str) -> Self {
        Self::Taken {
            name: name.to_string(),
            folder: folder.to_string(),
        }
    }

    /// A folder no row lists.
    pub(crate) fn not_listed(spelled: &str) -> Self {
        Self::NotListed {
            spelled: spelled.to_string(),
        }
    }
}
