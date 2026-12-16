//! How the skills capability fails: a folder a person typed that cannot be
//! one, and a skill `use_skill` could not load.

use model::ToolFault;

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
