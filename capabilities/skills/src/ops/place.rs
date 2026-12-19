//! Where a `/skills` form acts.

use std::path::PathBuf;

use capabilities_core::PluginSkillRoot;
use config::{Config, Profile};

use crate::homes::SkillHomes;
use crate::sheet::{entries_in, folder_rows_in, Entry, FolderRow};

/// Where a `/skills` form acts: the config in use, the homes the frontend's
/// skills live under, the session's profile, and the agent's own workspace
/// folders (the ones its skills capability reads), so what a form writes is
/// what the agent reads. `plugin_roots` are the plugins whose skills it reads
/// too (the plugins capability's answer under `config`).
#[derive(Debug, Clone)]
pub struct Place<'a> {
    pub config: &'a Config,
    /// The homes whose skill folders the forms read and write: the machine's
    /// (`SkillHomes::machine()`) for a frontend that serves the user.
    pub homes: SkillHomes,
    pub profile: Profile,
    pub workspace_dirs: &'a [PathBuf],
    pub plugin_roots: &'a [PluginSkillRoot],
}

impl Place<'_> {
    /// The skills the session's profile finds here, with their trust and
    /// switches.
    #[must_use]
    pub fn entries(&self) -> Vec<Entry> {
        entries_in(
            &self.homes,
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
        folder_rows_in(
            &self.homes,
            self.config,
            self.profile,
            self.workspace_dirs,
            self.plugin_roots,
            &self.entries(),
        )
    }
}
