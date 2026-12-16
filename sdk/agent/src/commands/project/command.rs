//! `/project` for the terminal (`docs/design/projects.md`): what it shows and
//! the three edits it makes, each through [`super::set`], so its refusals are
//! the app's dialog's, in the SDK's words.
//!
//! The project is the one of the folder the session runs in, by its primary:
//! in a worktree, the primary the worktree is of. Nothing is written here:
//! [`run`] changes the config it is handed and says so ([`ProjectAnswer::Saved`]),
//! and the client saves it to the user's config alone, never to a repository's
//! `.lulu/config.yaml`. The folders a session works in were fixed when it
//! started, so what is saved reaches the next start, and the words say so.

use std::path::{Path, PathBuf};

use config::{Config, ProjectConfig};

use super::{owning_primary, set, Project, ProjectError};
use crate::present;
use crate::sessions::worktree::same_folder;

/// What `/project` was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectRequest {
    /// `/project`: show the project.
    Show,
    /// `/project add <path>`: a source folder for the project.
    Add(String),
    /// `/project remove <path>`: take a source folder off the project.
    Remove(String),
    /// `/project new <name>`: this folder becomes the primary of a new project.
    New(String),
}

impl ProjectRequest {
    /// The request a line after `/project` makes; [`ProjectError::Usage`],
    /// whose words are its usage, when it makes none. The rest of the line is the path or the name, as
    /// typed (it may hold spaces).
    pub fn parse(arg: &str) -> Result<Self, ProjectError> {
        let arg = arg.trim();
        if arg.is_empty() {
            return Ok(Self::Show);
        }
        let (word, rest) = match arg.split_once(char::is_whitespace) {
            Some((word, rest)) => (word, rest.trim()),
            None => (arg, ""),
        };
        match (word.to_lowercase().as_str(), rest.is_empty()) {
            ("show", true) => Ok(Self::Show),
            ("add", false) => Ok(Self::Add(rest.to_string())),
            ("remove", false) => Ok(Self::Remove(rest.to_string())),
            ("new", false) => Ok(Self::New(rest.to_string())),
            _ => Err(ProjectError::Usage),
        }
    }
}

/// The path a user typed as a folder: without the quotes a pasted path comes
/// in, spaces around it or a trailing `/`; an absolute one with its `.` and
/// `..` resolved and, where it exists, as the file system names it (so the
/// record holds the folder, not the spelling, and `remove` finds it by either).
/// A relative path stays relative: it is refused, not placed.
fn tidy(typed: &str) -> PathBuf {
    let mut text = typed.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = text
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            text = inner.trim();
        }
    }
    let path = Path::new(text);
    if !path.is_absolute() {
        return PathBuf::from(text.trim_end_matches('/'));
    }
    let mut lexical = PathBuf::new();
    for part in path.components() {
        match part {
            std::path::Component::ParentDir => {
                lexical.pop();
            }
            std::path::Component::CurDir => {}
            other => lexical.push(other.as_os_str()),
        }
    }
    lexical.canonicalize().unwrap_or(lexical)
}

/// What a request came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectAnswer {
    /// The project, to be shown; nothing changed.
    Show(String),
    /// The config holds the change: the client saves it, then says `words`.
    Saved { words: String },
    /// Refused, in the SDK's words; the config is as it was.
    Refused(String),
}

/// Do `request` for the session that runs in `cwd` against `cfg` (the
/// user's own, which holds the projects), `in_effect` being the folders the
/// session started with, `home` shortening the paths shown. The config is
/// changed only when the outcome is [`ProjectAnswer::Saved`].
pub fn run(
    cfg: &mut Config,
    cwd: &Path,
    in_effect: &[PathBuf],
    home: Option<&Path>,
    request: ProjectRequest,
) -> ProjectAnswer {
    let primary = owning_primary(cwd);
    let project = Project::find(cfg, &primary);
    let mut folders = project.folders.clone();
    let record = match request {
        ProjectRequest::Show => {
            let saved = project.sources(cwd);
            return ProjectAnswer::Show(present::project_report(
                &project.name,
                project.defined,
                &project.folders,
                &saved,
                in_effect,
                home,
            ));
        }
        ProjectRequest::Add(path) => {
            folders.push(tidy(&path));
            // `guides` unset: `set` keeps the entry's own scope.
            ProjectConfig {
                name: project.name,
                folders,
                guides: None,
            }
        }
        ProjectRequest::Remove(path) => {
            let folder = tidy(&path);
            if !folder.is_absolute() {
                return refused(ProjectError::RelativeFolder(folder));
            }
            let Some(at) = folders
                .iter()
                .position(|source| same_folder(source, &folder))
            else {
                return refused(ProjectError::NotASource(folder));
            };
            if at == 0 {
                return refused(ProjectError::RemovePrimary(folder));
            }
            folders.remove(at);
            // `guides` unset: `set` keeps the entry's own scope.
            ProjectConfig {
                name: project.name,
                folders,
                guides: None,
            }
        }
        ProjectRequest::New(name) => {
            if project.defined {
                return refused(ProjectError::PrimaryTaken {
                    folder: primary,
                    entry: present::project_entry(&project.name, 0),
                });
            }
            // `guides` unset: `set` keeps the entry's own scope.
            ProjectConfig {
                name,
                folders: vec![primary],
                guides: None,
            }
        }
    };
    let name = record.name.trim().to_string();
    // A copy to try the change on: `set` leaves the config as it was when
    // it refuses, but a client reads "saved" off the outcome alone.
    let mut changed = cfg.clone();
    match set(&mut changed, record) {
        Ok(()) => {
            *cfg = changed;
            ProjectAnswer::Saved {
                words: present::project_saved_restart(&name),
            }
        }
        Err(error) => refused(error),
    }
}

fn refused(error: ProjectError) -> ProjectAnswer {
    ProjectAnswer::Refused(error.to_string())
}

#[cfg(test)]
mod tests;
