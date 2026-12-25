//! Bringing what `add` names into the staging folder: a folder where it is, a
//! clone of a repository, or the release a registry's name resolves to.

use std::path::{Path, PathBuf};

use crate::registry::{Release, ReleaseSource};
use crate::source::{self, plain_subdir, GitRules, Source};

use super::InstallError;

/// What a source was fetched to.
pub(super) struct Fetched {
    /// The name the plugin's folder goes by.
    pub(super) folder: String,
    /// The folder to copy it from.
    pub(super) dir: PathBuf,
    /// The version the plugin fetched must say it is: the registry's release.
    pub(super) asked: Option<String>,
}

/// Bring the folder `source` names into `staging`. This blocks while git runs.
pub(super) fn fetch(
    source: &Source,
    registry: &str,
    staging: &Path,
) -> Result<Fetched, InstallError> {
    match source {
        Source::Path(path) => folder_at(path),
        Source::Git {
            url,
            subdir,
            git_ref,
        } => {
            let clone = staging.join("clone");
            source::clone_shallow(url, git_ref.as_deref(), &clone, GitRules::TYPED)?;
            let (folder, dir) = inside_clone(&clone, subdir.as_deref(), url)?;
            Ok(Fetched {
                folder,
                dir,
                asked: None,
            })
        }
        Source::Name { name, tag } => {
            let fetched = crate::registry::fetch(registry, &staging.join("registry"))?;
            let found = fetched.release_of(name, tag.as_deref())?;
            release(name, &found, staging)
        }
    }
}

/// The release a registry's name resolved to.
fn release(name: &str, found: &ReleaseSource, staging: &Path) -> Result<Fetched, InstallError> {
    let ReleaseSource {
        url,
        subdir,
        release,
        rules,
    } = found;
    let clone = staging.join("clone");
    match release {
        Release::Pinned { commit, .. } => source::fetch_commit(url, commit, &clone, *rules)?,
        Release::Tagged { tag, .. } => {
            source::clone_shallow(url, Some(tag), &clone, *rules)?;
        }
        Release::DefaultBranch => {
            source::clone_shallow(url, None, &clone, *rules)?;
        }
    }
    let (_, dir) = inside_clone(&clone, subdir.as_deref(), url)?;
    Ok(Fetched {
        // A registry name is the plugin's name, whatever its folder is.
        folder: name.to_owned(),
        dir,
        asked: release.version().map(str::to_owned),
    })
}

/// The folder at `path`, which is a real one.
fn folder_at(path: &Path) -> Result<Fetched, InstallError> {
    let metadata =
        std::fs::symlink_metadata(path).map_err(|error| InstallError::PathUnreadable {
            path: path.to_path_buf(),
            error,
        })?;
    if metadata.file_type().is_symlink() {
        return Err(InstallError::PathLink {
            path: path.to_path_buf(),
        });
    }
    if !metadata.is_dir() {
        return Err(InstallError::PathNotFolder {
            path: path.to_path_buf(),
        });
    }
    let folder = dunce::canonicalize(path)
        .ok()
        .and_then(|real| {
            real.file_name()
                .map(|last| last.to_string_lossy().into_owned())
        })
        .ok_or_else(|| InstallError::NoFolderName {
            path: path.to_path_buf(),
        })?;
    Ok(Fetched {
        folder,
        dir: path.to_path_buf(),
        asked: None,
    })
}

/// The plugin folder inside a fresh clone: `subdir`, or the clone itself, and
/// the name it goes by. No component of `subdir` may be a link or leave the
/// clone.
fn inside_clone(
    clone: &Path,
    subdir: Option<&str>,
    url: &str,
) -> Result<(String, PathBuf), InstallError> {
    let Some(subdir) = subdir else {
        let folder = source::repository_name(url).ok_or_else(|| InstallError::Unnameable {
            url: source::shown_address(url),
        })?;
        return Ok((folder, clone.to_path_buf()));
    };
    if !plain_subdir(subdir) {
        return Err(InstallError::SubdirOutside {
            subdir: subdir.to_owned(),
        });
    }
    let mut dir = clone.to_path_buf();
    for part in Path::new(subdir).components() {
        dir.push(part);
        let metadata = std::fs::symlink_metadata(&dir).map_err(|_| InstallError::NoSubdir {
            subdir: subdir.to_owned(),
        })?;
        if metadata.file_type().is_symlink() {
            return Err(InstallError::SubdirLink {
                subdir: subdir.to_owned(),
            });
        }
        if !metadata.is_dir() {
            return Err(InstallError::SubdirNotFolder {
                subdir: subdir.to_owned(),
            });
        }
    }
    let folder = Path::new(subdir)
        .file_name()
        .map(|last| last.to_string_lossy().into_owned())
        .ok_or_else(|| InstallError::SubdirNoName {
            subdir: subdir.to_owned(),
        })?;
    Ok((folder, dir))
}
