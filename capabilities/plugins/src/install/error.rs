//! Why `lulu plugin add | new | remove` did nothing, or could not finish.

use std::path::PathBuf;

use crate::registry::RegistryError;
use crate::source::SourceError;

/// Why a plugin was not installed, made or removed, or its folder cannot be
/// found: what a person reads is its `Display`.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum InstallError {
    /// The plugin's source cannot be read or got.
    #[error(transparent)]
    Source(#[from] SourceError),
    /// The registry cannot be fetched or read, or does not list the plugin.
    #[error(transparent)]
    Registry(#[from] RegistryError),
    #[error("cannot make a staging folder in {}: {error}", .root.display())]
    Staging {
        root: PathBuf,
        error: std::io::Error,
    },
    #[error("there is no project folder to put a project plugin in")]
    NoProjectFolder,
    #[error("there is no global plugin folder")]
    NoGlobalFolder,
    /// The base folder of a plugin root cannot be made.
    #[error("cannot make {}: {error}", .path.display())]
    MakeBase {
        path: PathBuf,
        error: std::io::Error,
    },
    /// A folder on the way from a root's base to its plugins cannot be made.
    #[error("cannot make {}: {error}", .path.display())]
    MakeFolder {
        path: PathBuf,
        error: std::io::Error,
    },
    #[error("{} is a link or a file: lulu puts no plugin through it", .path.display())]
    NotRealFolder { path: PathBuf },
    /// A folder on the way from a root's base to its plugins cannot be
    /// looked at.
    #[error("cannot look at {}: {error}", .path.display())]
    LookAtFolder {
        path: PathBuf,
        error: std::io::Error,
    },
    #[error(
        "plugin {name} is already installed (version: {}) and the new one (version: {}) is not a greater \
         SemVer: pass --force to replace it",
        known(.installed.as_deref()),
        known(.incoming.as_deref())
    )]
    NotGreater {
        name: String,
        installed: Option<String>,
        incoming: Option<String>,
    },
    #[error("cannot move the installed {name} aside: {error}")]
    MoveAside { name: String, error: std::io::Error },
    /// The new folder of an update could not take the old one's place; the
    /// old one was put back.
    #[error("cannot move the plugin into place: {error}")]
    Swap { error: std::io::Error },
    /// The folder named cannot be looked at.
    #[error("{}: {error}", .path.display())]
    PathUnreadable {
        path: PathBuf,
        error: std::io::Error,
    },
    #[error(
        "{} is a link: lulu does not follow links, so name the folder itself",
        .path.display()
    )]
    PathLink { path: PathBuf },
    #[error("{} is not a folder", .path.display())]
    PathNotFolder { path: PathBuf },
    #[error("{} has no folder name", .path.display())]
    NoFolderName { path: PathBuf },
    #[error("the registry's index gave no repository")]
    NoRepository,
    #[error("cannot name a plugin after {url}; name its folder with #<plugin>")]
    Unnameable { url: String },
    #[error(
        "`{subdir}` must be a folder inside the repository, written without `..` or a leading `/`"
    )]
    SubdirOutside { subdir: String },
    #[error("the repository has no folder `{subdir}`")]
    NoSubdir { subdir: String },
    #[error("`{subdir}` goes through a link: lulu does not follow links")]
    SubdirLink { subdir: String },
    #[error("`{subdir}` is not a folder in the repository")]
    SubdirNotFolder { subdir: String },
    #[error("`{subdir}` names no folder")]
    SubdirNoName { subdir: String },
    #[error("{name} is not a plugin name: its data was left")]
    DataName { name: String },
    /// The folder the plugins' data folders are in cannot be looked at.
    #[error("cannot look at {}: {error}", .path.display())]
    LookAtData {
        path: PathBuf,
        error: std::io::Error,
    },
    #[error(
        "{} is a link or a file, so lulu deletes nothing through it",
        .path.display()
    )]
    DataRootNotFolder { path: PathBuf },
    #[error("its data folder {} could not be removed: {error}", .path.display())]
    DataRemove {
        path: PathBuf,
        error: std::io::Error,
    },
}

/// A plugin's version, or that it has none.
fn known(version: Option<&str>) -> &str {
    version.unwrap_or("no version")
}
