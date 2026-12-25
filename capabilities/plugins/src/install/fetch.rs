//! Bringing what an install names into the staging folder: a folder where it is, a
//! clone of a repository, or the release a registry's name resolves to.

use std::path::{Path, PathBuf};

use crate::registry::{Release, ReleaseSource};
use crate::source::{self, plain_subdir, GitRules, Source, Transport};

use super::{InstallError, Origin, PlanRelease};

/// The folder of a staging folder a plugin's repository is cloned into.
pub(super) const CLONE_DIR: &str = "clone";
/// The one the registry is.
pub(super) const REGISTRY_DIR: &str = "registry";

/// What a source was fetched to.
pub(super) struct Fetched {
    /// The name the plugin's folder goes by.
    pub(super) folder: String,
    /// The folder to copy it from.
    pub(super) dir: PathBuf,
    /// The version the plugin fetched must say it is: the registry's release.
    pub(super) asked: Option<String>,
    pub(super) provenance: Provenance,
}

/// Where what was fetched came from, as the plan says it and the install
/// record keeps it.
#[derive(Debug)]
pub(super) struct Provenance {
    pub(super) origin: Origin,
    /// The repository's address, without credentials.
    pub(super) url: Option<String>,
    pub(super) subdir: Option<String>,
    /// The tag asked for.
    pub(super) requested: Option<String>,
    pub(super) commit: Option<String>,
    /// Which release of the source it is.
    pub(super) release: PlanRelease,
    /// The transports git really used for the addresses the person gave: the
    /// repository's and the registry's. The person's git config may have
    /// rewritten either.
    pub(super) over: Vec<Transport>,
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
            let clone = staging.join(CLONE_DIR);
            let rules = GitRules::typed(url, &clone);
            let commit = source::clone_shallow(url, git_ref.as_deref(), &clone, rules)?;
            let (folder, dir) = inside_clone(&clone, subdir.as_deref(), url)?;
            Ok(Fetched {
                folder,
                dir,
                asked: None,
                provenance: Provenance {
                    origin: Origin::Repository,
                    url: Some(source::without_credentials(url)),
                    subdir: subdir.clone(),
                    requested: git_ref.clone(),
                    commit: Some(commit),
                    release: git_ref
                        .clone()
                        .map_or(PlanRelease::DefaultBranch, PlanRelease::Ref),
                    over: rules.over().into_iter().collect(),
                },
            })
        }
        Source::Name { name, tag } => {
            let fetched = crate::registry::fetch(registry, &staging.join(REGISTRY_DIR))?;
            let found = fetched.release_of(name, tag.as_deref())?;
            let origin = Origin::Registry {
                registry: source::without_credentials(registry),
                name: name.clone(),
            };
            let mut release = release(name, &found, origin, tag.clone(), staging)?;
            // The registry says what is installed: how it came counts too.
            release.provenance.over.extend(fetched.rules.over());
            Ok(release)
        }
    }
}

/// The release a registry's name resolved to.
fn release(
    name: &str,
    found: &ReleaseSource,
    origin: Origin,
    requested: Option<String>,
    staging: &Path,
) -> Result<Fetched, InstallError> {
    let ReleaseSource {
        url,
        subdir,
        release,
        rules,
    } = found;
    let clone = staging.join(CLONE_DIR);
    let commit = match release {
        Release::Pinned { commit, .. } => {
            source::fetch_commit(url, commit, &clone, *rules)?;
            commit.clone()
        }
        Release::Tagged { tag, .. } => source::clone_tag(url, tag, &clone, *rules)?,
        Release::DefaultBranch => source::clone_shallow(url, None, &clone, *rules)?,
    };
    let (_, dir) = inside_clone(&clone, subdir.as_deref(), url)?;
    Ok(Fetched {
        // A registry name is the plugin's name, whatever its folder is.
        folder: name.to_owned(),
        dir,
        asked: release.version().map(str::to_owned),
        provenance: Provenance {
            origin,
            url: Some(source::without_credentials(url)),
            subdir: subdir.clone(),
            requested,
            commit: Some(commit),
            release: match release {
                Release::Pinned { .. } => PlanRelease::Pinned,
                Release::Tagged { tag, .. } => PlanRelease::Tag(tag.clone()),
                Release::DefaultBranch => PlanRelease::DefaultBranch,
            },
            over: rules.over().into_iter().collect(),
        },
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
    let unnamed = || InstallError::NoFolderName {
        path: path.to_path_buf(),
    };
    let real = dunce::canonicalize(path).map_err(|_| unnamed())?;
    let folder = real
        .file_name()
        .map(|last| last.to_string_lossy().into_owned())
        .ok_or_else(unnamed)?;
    Ok(Fetched {
        folder,
        dir: path.to_path_buf(),
        asked: None,
        provenance: Provenance {
            origin: Origin::Folder { path: real },
            url: None,
            subdir: None,
            requested: None,
            commit: None,
            release: PlanRelease::Folder,
            over: Vec::new(),
        },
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
