//! Which project a folder is, decided once for every frontend
//! (`docs/design/projects.md`): the user's record of projects
//! ([`config::Config::projects`]), the one rule that finds a folder's project
//! ([`Project::find`]), the folders a session in it works in
//! ([`Project::sources`]), and the edits the app's dialog makes ([`set`],
//! [`remove`]).
//!
//! A project is found by its primary folder, exactly, or by a worktree of it:
//! being another project's source, or a folder inside a primary, finds
//! nothing. A folder with no project is an implicit one, itself alone, which
//! is what every session was before projects.
//!
//! Folders are compared as the file system names them where it can, as the
//! worktrees are ([`crate::worktree`]). Nothing here writes a file: a client
//! saves the config it changed through its config writer.

use std::path::{Path, PathBuf};

use config::{Config, ProjectConfig};

use crate::present;
use crate::worktree::{self, same_folder};

/// A folder's project. One struct for both kinds, with [`Self::defined`]
/// telling them apart, because every frontend reads a name and folders the
/// same way whichever it is: only what is shown (the welcome, `/status`)
/// asks whether the user defined it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    /// What the user called it; an implicit project's is its folder's name.
    pub name: String,
    /// Its folders, the primary first. An implicit project has the one.
    pub folders: Vec<PathBuf>,
    /// Whether it is an entry of the user's config (`false`: the implicit
    /// project of a folder no entry names, of which nothing is written).
    pub defined: bool,
}

impl Project {
    /// The project of `folder`: the usable entry of `config` whose primary is
    /// `folder`, or whose primary owns the worktree `folder` is
    /// (`<primary>/.lulu/worktrees/<name>`, the worktree's own folder);
    /// else the implicit project of `folder`. An entry [`unusable`] names is
    /// never found.
    #[must_use]
    pub fn find(config: &Config, folder: &Path) -> Self {
        let owner = worktree_owner(folder);
        usable(config)
            .find(|entry| {
                let primary = &entry.folders[0];
                same_folder(primary, folder)
                    || owner
                        .as_deref()
                        .is_some_and(|owner| same_folder(owner, primary))
            })
            .map_or_else(
                || Self::implicit(folder),
                |entry| Self {
                    name: entry.name.trim().to_string(),
                    folders: entry.folders.clone(),
                    defined: true,
                },
            )
    }

    /// The implicit project of `folder`: named after it (the whole path when
    /// it has no name of its own, as `/` has none), with it alone.
    fn implicit(folder: &Path) -> Self {
        let name = folder.file_name().map_or_else(
            || folder.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        Self {
            name,
            folders: vec![folder.to_path_buf()],
            defined: false,
        }
    }

    /// The folders a session that runs in `cwd` works in, for the io
    /// capability: `cwd` first (relative paths and the shell start there),
    /// then every other folder of the project, in order. In a worktree of
    /// the primary the worktree stands in for it, and the primary is left
    /// out; the other sources are not branched. No folder comes twice.
    #[must_use]
    pub fn sources(&self, cwd: &Path) -> Vec<PathBuf> {
        let in_worktree = self.folders.first().is_some_and(|primary| {
            worktree_owner(cwd).is_some_and(|owner| same_folder(&owner, primary))
        });
        let others = self.folders.iter().skip(usize::from(in_worktree));
        let mut sources = vec![cwd.to_path_buf()];
        for folder in others {
            if !sources.iter().any(|known| same_folder(known, folder)) {
                sources.push(folder.clone());
            }
        }
        sources
    }
}

/// The workspace `folder` is a worktree of, when it is one: its own folder
/// under `.lulu/worktrees`, not a folder inside it (a project is found by its
/// primary exactly, and a worktree stands in for the primary).
fn worktree_owner(folder: &Path) -> Option<PathBuf> {
    let (owner, name) = worktree::of_cwd(folder)?;
    same_folder(&worktree::folder_of(&owner, &name), folder).then_some(owner)
}

/// Why an entry of the config cannot be used, if it cannot: `earlier` are
/// the usable entries before it, each with its place in the list, whose
/// primaries it may not take.
fn problem(entry: &ProjectConfig, earlier: &[(usize, &ProjectConfig)]) -> Option<String> {
    if let Some(why) = shape_problem(entry) {
        return Some(why.why());
    }
    let primary = &entry.folders[0];
    earlier
        .iter()
        .find(|(_, other)| same_folder(&other.folders[0], primary))
        .map(|(position, other)| {
            present::project_primary_taken(
                &primary.display().to_string(),
                &present::project_entry(&other.name, *position),
            )
        })
}

/// What is wrong with an entry on its own (its name and folders), with no
/// look at the disk: an entry whose folders are not there today (a disk not
/// mounted) is still the user's project.
fn shape_problem(entry: &ProjectConfig) -> Option<ProjectError> {
    if entry.name.trim().is_empty() {
        return Some(ProjectError::NoName);
    }
    if entry.folders.is_empty() {
        return Some(ProjectError::NoFolders);
    }
    entry
        .folders
        .iter()
        .find(|folder| !folder.is_absolute())
        .map(|folder| ProjectError::RelativeFolder(folder.clone()))
}

/// The entries of `config` the SDK uses, in order: each with a name and
/// absolute folders, and a primary no earlier usable entry has.
fn usable(config: &Config) -> impl Iterator<Item = &ProjectConfig> {
    checked(config)
        .into_iter()
        .filter_map(|(entry, problem)| problem.is_none().then_some(entry))
}

/// Every entry of `config` with why it is skipped, if it is.
fn checked(config: &Config) -> Vec<(&ProjectConfig, Option<String>)> {
    let mut kept: Vec<(usize, &ProjectConfig)> = Vec::new();
    config
        .projects
        .iter()
        .enumerate()
        .map(|(index, entry)| {
            let why = problem(entry, &kept);
            if why.is_none() {
                kept.push((index + 1, entry));
            }
            (entry, why)
        })
        .collect()
}

/// One notice per entry of the user's projects the SDK skips (no name, no
/// folders, a relative folder, a primary an earlier entry already has), each
/// naming the entry and why: the frontends show them once at start, as they
/// show what a project file may not set. The words hold names and paths from
/// a file, so a client passes them through its sanitiser.
#[must_use]
pub fn unusable(config: &Config) -> Vec<String> {
    checked(config)
        .into_iter()
        .enumerate()
        .filter_map(|(index, (entry, why))| {
            why.map(|why| {
                present::project_skipped(&present::project_entry(&entry.name, index + 1), &why)
            })
        })
        .collect()
}

/// Why [`set`] or [`remove`] changed nothing. The words are
/// [`unusable`]'s ([`present`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectError {
    /// The name is empty (or only spaces).
    NoName,
    /// No folder is listed.
    NoFolders,
    /// A folder is not an absolute path.
    RelativeFolder(PathBuf),
    /// A folder is not a folder on this machine (a file, or not there).
    NotAFolder(PathBuf),
    /// No project has this primary folder.
    NotFound(PathBuf),
}

impl ProjectError {
    /// The clause [`unusable`]'s notices give for the same problem (for
    /// [`Self::NotFound`], which no entry can be, its sentence).
    fn why(&self) -> String {
        match self {
            Self::NoName => present::PROJECT_NO_NAME.to_string(),
            Self::NoFolders => present::PROJECT_NO_FOLDERS.to_string(),
            Self::RelativeFolder(folder) => {
                present::project_relative_folder(&folder.display().to_string())
            }
            Self::NotAFolder(folder) => {
                present::project_not_a_folder(&folder.display().to_string())
            }
            Self::NotFound(folder) => present::project_not_found(&folder.display().to_string()),
        }
    }
}

impl std::fmt::Display for ProjectError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            // Nothing to save: the sentence is whole.
            Self::NotFound(_) => f.write_str(&self.why()),
            other => f.write_str(&present::project_not_saved(&other.why())),
        }
    }
}

impl std::error::Error for ProjectError {}

/// Add `project` to the user's projects, or replace the entry that has its
/// primary folder (the first such, in its place). Refused, with nothing
/// changed, when it has no name, no folders, or a folder that is not an
/// absolute path to a folder on this machine; its name is kept trimmed. A
/// primary that another project lists as a source is allowed: only the
/// primary finds a project.
pub fn set(config: &mut Config, project: ProjectConfig) -> Result<(), ProjectError> {
    if let Some(problem) = shape_problem(&project) {
        return Err(problem);
    }
    if let Some(folder) = project.folders.iter().find(|folder| !folder.is_dir()) {
        return Err(ProjectError::NotAFolder(folder.clone()));
    }
    let project = ProjectConfig {
        name: project.name.trim().to_string(),
        folders: project.folders,
    };
    let primary = &project.folders[0];
    match config.projects.iter_mut().find(|entry| {
        entry
            .folders
            .first()
            .is_some_and(|its| same_folder(its, primary))
    }) {
        Some(entry) => *entry = project,
        None => config.projects.push(project),
    }
    Ok(())
}

/// Remove the project whose primary folder is `primary` (every entry with it:
/// a later one would otherwise become the folder's project). Refused when no
/// entry has it.
pub fn remove(config: &mut Config, primary: &Path) -> Result<(), ProjectError> {
    let before = config.projects.len();
    config.projects.retain(|entry| {
        !entry
            .folders
            .first()
            .is_some_and(|its| same_folder(its, primary))
    });
    if config.projects.len() == before {
        return Err(ProjectError::NotFound(primary.to_path_buf()));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
