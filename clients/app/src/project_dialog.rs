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
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    fn defined(primary: &Path, other: &Path) -> Config {
        Config {
            projects: vec![ProjectConfig {
                name: "lulu".to_string(),
                folders: vec![primary.to_path_buf(), other.to_path_buf()],
                guides: None,
            }],
            ..Config::default()
        }
    }

    #[test]
    fn a_folder_with_no_project_creates_one_named_after_it() {
        let draft = Draft::of(&Config::default(), Path::new("/work/coco-mcp"));
        assert!(!draft.editing);
        assert_eq!(draft.name, "coco-mcp");
        assert_eq!(draft.folders, [PathBuf::from("/work/coco-mcp")]);
        assert_eq!(
            (draft.title(), draft.confirm()),
            ("Create project", "Create")
        );
    }

    #[test]
    fn a_worktree_of_the_primary_is_the_primarys_dialog_even_with_no_record() {
        let dir = tempfile::tempdir().unwrap();
        let primary = dir.path().join("coco");
        let tree = primary.join(".lulu/worktrees/3fa2c1d0");
        std::fs::create_dir_all(&tree).unwrap();
        let draft = Draft::of(&Config::default(), &tree);
        assert_eq!(draft.folders, std::slice::from_ref(&primary));
        assert_eq!(
            draft.name, "coco",
            "named after the primary, not the worktree"
        );
        assert!(!draft.editing);
    }

    #[test]
    fn a_projects_primary_edits_its_record() {
        let (a, b) = (Path::new("/work/lulu"), Path::new("/work/guards"));
        let draft = Draft::of(&defined(a, b), a);
        assert!(draft.editing);
        assert_eq!(draft.name, "lulu");
        assert_eq!(draft.folders, [a.to_path_buf(), b.to_path_buf()]);
        assert_eq!((draft.title(), draft.confirm()), ("Edit project", "Save"));
    }

    #[test]
    fn the_first_folder_added_is_the_primary_and_the_rest_follow_it_once() {
        let mut draft = Draft {
            name: "mine".to_string(),
            ..Draft::default()
        };
        draft.add(&Config::default(), PathBuf::from("/work/a"));
        assert_eq!(draft.name, "mine", "a name typed is kept");
        draft.add(&Config::default(), PathBuf::from("/work/b"));
        draft.add(&Config::default(), PathBuf::from("/work/b"));
        assert_eq!(
            draft.folders,
            [PathBuf::from("/work/a"), PathBuf::from("/work/b")]
        );

        let mut empty = Draft::default();
        empty.add(&Config::default(), PathBuf::from("/work/c"));
        assert_eq!(empty.name, "c", "no name typed: the folder's");

        let (a, b) = (Path::new("/work/lulu"), Path::new("/work/guards"));
        let mut found = Draft::default();
        found.add(&defined(a, b), a.to_path_buf());
        assert!(found.editing, "a primary with a record edits it");
        assert_eq!(found.folders.len(), 2);
    }

    #[test]
    fn open_project_cannot_open_until_its_main_folder_is_chosen() {
        let none = Config::default();
        let mut draft = Draft::opening();
        assert!(!draft.can_confirm());
        draft.choose_main(&none, PathBuf::from("/work/a"));
        assert!(draft.can_confirm());
        // The other folders and a name are the dialog's; Choose… again starts
        // over with the folder chosen, still Open project's.
        draft.add(&none, PathBuf::from("/work/b"));
        draft.choose_main(&none, PathBuf::from("/work/c"));
        assert_eq!(draft.folders, [PathBuf::from("/work/c")]);
        assert_eq!(draft.name, "c");
        assert!(draft.opening && !draft.writes_record());
        // Create and Edit are always ready.
        assert!(Draft::default().can_confirm());
    }

    #[test]
    fn the_primary_cannot_be_removed_and_the_others_can() {
        let mut draft = Draft::of(&Config::default(), Path::new("/work/a"));
        draft.add(&Config::default(), PathBuf::from("/work/b"));
        draft.remove(0);
        draft.remove(5);
        assert_eq!(draft.folders.len(), 2);
        draft.remove(1);
        assert_eq!(draft.folders, [PathBuf::from("/work/a")]);
    }

    #[test]
    fn only_a_change_of_folders_changes_what_new_sessions_get() {
        let (a, b) = (Path::new("/work/lulu"), Path::new("/work/guards"));
        let mut renamed = Draft::of(&defined(a, b), a);
        renamed.name = "lulu, renamed".to_string();
        assert!(!renamed.folders_changed(), "a rename alone");
        renamed.remove(1);
        assert!(renamed.folders_changed());
        let named = Draft::of(&Config::default(), a);
        assert!(
            !named.folders_changed(),
            "naming a folder alone gives it no other folder"
        );
    }

    #[test]
    fn a_refusal_is_said_in_the_sdks_words_and_a_change_clears_it() {
        let mut draft = Draft::of(&Config::default(), Path::new("/work/a"));
        draft.name = "  ".to_string();
        let mut config = Config::default();
        let refused = agent::project::set(&mut config, draft.record()).unwrap_err();
        draft.refused(&refused);
        assert_eq!(
            draft.error.as_deref(),
            Some("The project is not saved: it has no name.")
        );
        assert!(config.projects.is_empty());
        draft.add(&Config::default(), PathBuf::from("/work/b"));
        assert_eq!(draft.error, None);
    }

    /// Open project: no folder, then the primary picked and opened as it is,
    /// writes nothing; a name or a folder changed writes the record; a primary
    /// with a record is filled in and, opened as it is, writes nothing either.
    #[test]
    fn open_project_writes_a_record_only_when_something_was_changed() {
        let none = Config::default();
        let mut draft = Draft::opening();
        assert_eq!((draft.title(), draft.confirm()), ("Open project", "Open"));
        assert!(draft.folders.is_empty() && !draft.editing);

        draft.add(&none, PathBuf::from("/work/coco-mcp"));
        assert_eq!(draft.name, "coco-mcp", "named after the folder");
        assert!(draft.opening, "still the Open dialog");
        assert!(!draft.writes_record(), "the folder alone: nothing written");

        // A folder added: the record is written.
        let mut more = draft.clone();
        more.add(&none, PathBuf::from("/work/guards"));
        assert!(more.writes_record());
        // A name given, one folder.
        let mut named = draft.clone();
        named.name = "coco".to_string();
        assert!(named.writes_record());
        // A name spaced as it was is not a change.
        let mut spaced = draft.clone();
        spaced.name = " coco-mcp ".to_string();
        assert!(!spaced.writes_record());

        // A primary that has a record: filled in, Open's button, and written
        // only for a change.
        let (a, b) = (Path::new("/work/lulu"), Path::new("/work/guards"));
        let mut found = Draft::opening();
        found.add(&defined(a, b), a.to_path_buf());
        assert!(found.editing && found.opening);
        assert_eq!(found.name, "lulu");
        assert_eq!(found.folders, [a, b]);
        assert_eq!((found.title(), found.confirm()), ("Open project", "Open"));
        assert!(!found.writes_record());
        found.remove(1);
        assert!(found.writes_record(), "a folder taken off");

        // Create and Edit always write.
        assert!(Draft::of(&none, Path::new("/work/x")).writes_record());
        assert!(Draft::of(&defined(a, b), a).writes_record());
    }
}
