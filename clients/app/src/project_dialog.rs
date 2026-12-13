//! What the Create project and Edit project dialog holds (`app.md` §9.20),
//! without a window: a name and the folders, the first the primary, and why
//! the last save was refused. The record and the rule are the SDK's
//! (`agent::project`, `docs/design/projects.md`); the dialog only gathers
//! what `agent::project::set` is handed.

use std::path::{Path, PathBuf};

use agent::config::ProjectConfig;
use agent::project::Project;
use agent::Config;

/// The dialog's state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Draft {
    /// The user's config has a project with this primary: Save replaces it.
    /// Otherwise Create adds one.
    pub editing: bool,
    /// The dialog is Open project's (`⌘O`): it opens the primary as a
    /// project and writes a record only when something was changed
    /// ([`Self::writes_record`]).
    pub opening: bool,
    /// The name as typed.
    pub name: String,
    /// The folders, the primary first.
    pub folders: Vec<PathBuf>,
    /// Why the last save was refused, in the SDK's words.
    pub error: Option<String>,
    /// The folders a session in the primary works in now, before a save:
    /// the record's, or the folder alone; none for a dialog with no folder.
    pub before: Vec<PathBuf>,
    /// The name the primary's project has before a save: the record's, or the
    /// folder's own; empty for a dialog with no folder.
    pub before_name: String,
}

impl Draft {
    /// The project of `folder` as `config` has it: its record to edit, or,
    /// for a folder no project has, a new one with the folder as its primary
    /// and the folder's name. A worktree is its primary's session: the dialog
    /// is the primary's, never the worktree folder's own.
    #[must_use]
    pub fn of(config: &Config, folder: &Path) -> Self {
        let owner = agent::project::owning_primary(folder);
        let folder = owner.as_path();
        let project = Project::find(config, folder);
        let folders = if project.defined {
            project.folders
        } else {
            vec![folder.to_path_buf()]
        };
        Self {
            editing: project.defined,
            opening: false,
            before_name: project.name.clone(),
            name: project.name,
            before: folders.clone(),
            folders,
            error: None,
        }
    }

    /// Open project's dialog (`⌘O`, the sidebar's button): nothing in it
    /// until the main folder is chosen with Choose…, which fills it in as a
    /// folder with a project of its own, or with none, is. Open stays off
    /// until then ([`Self::can_confirm`]).
    #[must_use]
    pub fn opening() -> Self {
        Self {
            opening: true,
            ..Self::default()
        }
    }

    /// Whether pressing the dialog's button writes the user's record. Create
    /// project and Edit project always do; Open project only when the name or
    /// the folders differ from what the primary has already, so a folder
    /// picked and opened as it is stays an implicit project, with nothing
    /// written, and a project with a record opened as it is is not saved
    /// again.
    #[must_use]
    pub fn writes_record(&self) -> bool {
        !self.opening || self.folders != self.before || self.name.trim() != self.before_name.trim()
    }

    /// Whether the dialog's button can be pressed: Open project has nothing to
    /// open until its main folder is chosen; Create and Edit always can (a
    /// refusal is said under the name).
    #[must_use]
    pub fn can_confirm(&self) -> bool {
        !self.opening || !self.folders.is_empty()
    }

    /// The dialog's title.
    #[must_use]
    pub const fn title(&self) -> &'static str {
        if self.opening {
            "Open project"
        } else if self.editing {
            "Edit project"
        } else {
            "Create project"
        }
    }

    /// What the button that saves says.
    #[must_use]
    pub const fn confirm(&self) -> &'static str {
        if self.opening {
            "Open"
        } else if self.editing {
            "Save"
        } else {
            "Create"
        }
    }

    /// Add `folder`, chosen with Add folder…. The first is the primary: the
    /// dialog becomes that folder's project as `config` has it (its record,
    /// when it has one), keeping a name already typed for a new one. A folder
    /// already listed is not listed twice.
    pub fn add(&mut self, config: &Config, folder: PathBuf) {
        self.error = None;
        if self.folders.is_empty() {
            let typed = std::mem::take(&mut self.name);
            let opening = self.opening;
            *self = Self::of(config, &folder);
            self.opening = opening;
            if !self.editing && !typed.trim().is_empty() {
                self.name = typed;
            }
            return;
        }
        if !self.folders.contains(&folder) {
            self.folders.push(folder);
        }
    }

    /// `folder`, chosen with Choose… as the main folder of Open project: the
    /// first one fills the dialog in as [`Self::add`] does; a later one
    /// replaces the main folder, and the dialog becomes that folder's project
    /// as `config` has it, the other folders and the name of the one before
    /// left behind.
    pub fn choose_main(&mut self, config: &Config, folder: PathBuf) {
        if self.folders.is_empty() {
            self.add(config, folder);
            return;
        }
        let opening = self.opening;
        *self = Self::of(config, &folder);
        self.opening = opening;
    }

    /// Take the folder at `at` off the list; the primary stays.
    pub fn remove(&mut self, at: usize) {
        if at > 0 && at < self.folders.len() {
            self.folders.remove(at);
            self.error = None;
        }
    }

    /// The record a save hands `agent::project::set`.
    #[must_use]
    pub fn record(&self) -> ProjectConfig {
        ProjectConfig {
            name: self.name.clone(),
            folders: self.folders.clone(),
            guides: None,
        }
    }

    /// Whether a save changes the folders a new session in the primary works
    /// in: a rename alone does not, and says nothing about new sessions.
    #[must_use]
    pub fn folders_changed(&self) -> bool {
        self.folders != self.before
    }

    /// A save was refused: the dialog says why, in the SDK's words, with the
    /// control characters a name or a path from a file may hold left out.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn refused(&mut self, error: &impl std::fmt::Display) {
        self.error = Some(
            error
                .to_string()
                .chars()
                .filter(|c| !c.is_control())
                .collect(),
        );
    }
}

#[cfg(test)]
mod tests;
