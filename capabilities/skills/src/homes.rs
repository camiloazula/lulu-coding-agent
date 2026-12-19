//! The two homes skills are found under, which a client names.

use std::path::{Path, PathBuf};

use config::StorageDirs;

/// The homes the skill folders sit under: a client serving the user passes
/// [`SkillHomes::machine`], and one that keeps its own (a protocol test)
/// passes folders of its own. The given homes cover skill discovery, the
/// skills sheet and the `/skills` forms; the agent's `SkillsCapability` still
/// reads the machine's homes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillHomes {
    /// Lulu's own home: its `skills` folder is lulu's global one, and the
    /// plugins under it are lulu's.
    pub lulu: StorageDirs,
    /// The user's home directory, which `~/.claude/skills` and the other
    /// folders written `~/…` sit under; `None` when there is none.
    pub user: Option<PathBuf>,
}

impl SkillHomes {
    /// The homes of this machine: Lulu's own (`StorageDirs::lulu_home()`) and
    /// the user's home directory.
    #[must_use]
    pub fn machine() -> Self {
        Self {
            lulu: StorageDirs::lulu_home(),
            user: std::env::home_dir(),
        }
    }

    /// The user's home directory, as the path functions take it.
    pub(crate) fn user_dir(&self) -> Option<&Path> {
        self.user.as_deref()
    }
}
