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

use config::{Config, GuideScope, ProjectConfig};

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
    /// Whose guide files are named and required read (`guides:` of the entry;
    /// an implicit project has the primary's alone).
    pub guides: GuideScope,
}

impl Project {
    /// The project of `folder`, an absolute path: the usable entry of
    /// `config` whose primary is `folder`, or whose primary owns the worktree
    /// `folder` is (`<primary>/.lulu/worktrees/<name>`, the worktree's own
    /// folder), a worktree of a worktree included, up to the primary it was
    /// first made from; else the implicit project of `folder`. An entry
    /// [`unusable`] names is never found, and a relative `folder` finds none
    /// (it would be compared through the process's working directory).
    #[must_use]
    pub fn find(config: &Config, folder: &Path) -> Self {
        if !folder.is_absolute() {
            return Self::implicit(folder);
        }
        let entries: Vec<&ProjectConfig> = usable(config).collect();
        let candidates = std::iter::once(folder.to_path_buf()).chain(worktree_owners(folder));
        for candidate in candidates {
            if let Some(entry) = entries
                .iter()
                .find(|entry| same_folder(&entry.folders[0], &candidate))
            {
                return Self {
                    name: entry.name.trim().to_string(),
                    folders: entry.folders.clone(),
                    defined: true,
                    guides: entry.guide_scope(),
                };
            }
        }
        Self::implicit(folder)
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
            guides: GuideScope::default(),
        }
    }

    /// The folders a session that runs in `cwd` works in, for the io
    /// capability: `cwd` first (relative paths and the shell start there),
    /// then every other folder of the project, in order. In a worktree of
    /// the primary (or a worktree of one of its worktrees) the worktree
    /// stands in for it, and the primary is left out wherever the list has
    /// it: a write there would reach the checkout the worktree keeps apart.
    /// The other sources are not branched. No folder comes twice.
    #[must_use]
    pub fn sources(&self, cwd: &Path) -> Vec<PathBuf> {
        let primary = self.folders.first();
        let in_worktree = primary
            .is_some_and(|primary| worktree_owners(cwd).any(|owner| same_folder(&owner, primary)));
        let mut sources = vec![cwd.to_path_buf()];
        for folder in &self.folders {
            let is_primary = primary.is_some_and(|primary| same_folder(primary, folder));
            if in_worktree && is_primary {
                continue;
            }
            if !sources.iter().any(|known| same_folder(known, folder)) {
                sources.push(folder.clone());
            }
        }
        sources
    }
}

/// The workspaces `folder` is a worktree of, nearest first: the one it was
/// made from, then, when that is a worktree too, the one that was made from,
/// up to a folder that is no worktree. Each step is a worktree's own folder
/// under `.lulu/worktrees`, never a folder inside one (a project is found by
/// its primary exactly, and a worktree stands in for the primary).
fn worktree_owners(folder: &Path) -> impl Iterator<Item = PathBuf> {
    std::iter::successors(worktree_owner(folder), |owner| worktree_owner(owner))
}

/// The workspace `folder` is a worktree of, when it is one's own folder.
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
            // A folder not there today (a disk not mounted) is refused here
            // but kept in the file: say where it can be written.
            Self::NotAFolder(_) => write!(
                f,
                "{} {}",
                present::project_not_saved(&self.why()),
                present::PROJECT_EDIT_IN_FILE
            ),
            other => f.write_str(&present::project_not_saved(&other.why())),
        }
    }
}

impl std::error::Error for ProjectError {}

/// Add `project` to the user's projects, or replace the entry that has its
/// primary folder: the first such, in its place, and every later entry with
/// the same primary goes (it was skipped, and would be said so at every
/// start). Refused, with nothing changed, when it has no name, no folders, or
/// a folder that is not an absolute path to a folder on this machine; its
/// name is kept trimmed. A primary that another project lists as a source is
/// allowed: only the primary finds a project. An entry whose primary is not
/// absolute is never matched (it would be compared through the process's
/// working directory).
pub fn set(config: &mut Config, project: ProjectConfig) -> Result<(), ProjectError> {
    if let Some(problem) = shape_problem(&project) {
        return Err(problem);
    }
    if let Some(folder) = project.folders.iter().find(|folder| !folder.is_dir()) {
        return Err(ProjectError::NotAFolder(folder.clone()));
    }
    let primary = project.folders[0].clone();
    let mut project = Some(project);
    config.projects = std::mem::take(&mut config.projects)
        .into_iter()
        .filter_map(|entry| {
            if !has_primary(&entry, &primary) {
                return Some(entry);
            }
            // The first entry with the primary takes the new one; the rest go.
            // The entry it replaces is cloned and changed, not rebuilt from
            // a name and folders, so a setting the caller does not carry (a
            // dialog's record has only those two) stays as the file has it.
            let incoming = project.take()?;
            Some(replacing(entry, incoming))
        })
        .collect();
    if let Some(project) = project {
        config.projects.push(ProjectConfig {
            name: project.name.trim().to_string(),
            ..project
        });
    }
    Ok(())
}

/// `existing` with the name and folders of `incoming` (the name trimmed). A
/// setting `incoming` sets (`guides`) is taken; one it leaves unset stays as
/// `existing` has it.
fn replacing(existing: ProjectConfig, incoming: ProjectConfig) -> ProjectConfig {
    let mut kept = existing;
    kept.name = incoming.name.trim().to_string();
    kept.folders = incoming.folders;
    if incoming.guides.is_some() {
        kept.guides = incoming.guides;
    }
    kept
}

/// Remove the project whose primary folder is `primary` (every entry with it:
/// a later one would otherwise become the folder's project). Refused when no
/// entry has it; a relative `primary` matches none.
pub fn remove(config: &mut Config, primary: &Path) -> Result<(), ProjectError> {
    let before = config.projects.len();
    if primary.is_absolute() {
        config.projects.retain(|entry| !has_primary(entry, primary));
    }
    if config.projects.len() == before {
        return Err(ProjectError::NotFound(primary.to_path_buf()));
    }
    Ok(())
}

/// Whether `entry`'s primary is `primary`: only an absolute primary can be,
/// so a relative one in the file never matches through the working directory.
fn has_primary(entry: &ProjectConfig, primary: &Path) -> bool {
    entry
        .folders
        .first()
        .is_some_and(|its| its.is_absolute() && same_folder(its, primary))
}

#[cfg(test)]
mod tests;
