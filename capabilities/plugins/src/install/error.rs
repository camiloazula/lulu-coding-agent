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
    /// What was fetched is not the release the registry lists.
    #[error(
        "{name} {asked} was asked for, and the plugin.json fetched says {found}: nothing was \
         installed"
    )]
    VersionMismatch {
        name: String,
        asked: String,
        found: String,
    },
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
    /// The blocking task that fetched a plugin stopped before it answered.
    #[error("the fetch stopped: {error}")]
    FetchStopped { error: tokio::task::JoinError },
    /// The blocking task that fetched the registry's index stopped before it
    /// answered.
    #[error("the fetch stopped: {error}")]
    IndexFetchStopped { error: tokio::task::JoinError },
    #[error(
        "`{folder}` is not a plugin name (1 to 64 of a-z, 0-9, `-` and `.`, and not `data`): \
             the plugin's folder, or for a repository its name, must be its name; \
             name the folder with `#<plugin>`"
    )]
    NotPluginName { folder: String },
    #[error("cannot make a staging folder: {error}")]
    StageFolder { error: std::io::Error },
    /// Discovery found nothing in the staged folder.
    #[error("{folder} holds no plugin")]
    NothingFound { folder: String },
    /// Discovery found the staged plugin shadowed.
    #[error("{folder} holds no plugin")]
    Shadowed { folder: String },
    /// `reason` is the loader's, as the plugin's row shows it.
    #[error("{folder} is not a plugin lulu can install: {reason}")]
    Rejected { folder: String, reason: String },
    #[error(
        "a global plugin named {name} exists, and it wins over a project plugin of the same name: \
                     the project one would do nothing"
    )]
    GlobalWins { name: String },
    /// A new plugin's folder could not be moved into place.
    #[error("cannot move the plugin into place: {error}")]
    Place { error: std::io::Error },
    /// Where the plugin goes cannot be looked at.
    #[error("cannot look at {}: {error}", .path.display())]
    LookAtTarget {
        path: PathBuf,
        error: std::io::Error,
    },
    #[error(
        "{} is not a plugin folder (it is a link or a file); remove it by hand",
        .path.display()
    )]
    NotPluginFolder { path: PathBuf },
    #[error("{name} was installed but cannot be found again")]
    Lost { name: String },
    #[error("{name} was installed but cannot be loaded")]
    Unloadable { name: String },
    #[error(
        "`{name}` is not a plugin name: 1 to 64 of a-z, 0-9, `-` and `.`, starting and ending with a letter or digit (and not `data`)"
    )]
    BadName { name: String },
    #[error("{} already exists", .path.display())]
    Exists { path: PathBuf },
    /// A new plugin's file could not be written as JSON.
    #[error(transparent)]
    Encode(serde_json::Error),
    #[error("cannot write {relative}: {error}")]
    Write {
        relative: &'static str,
        error: std::io::Error,
    },
    /// A new plugin's folder cannot be made.
    #[error("cannot make {}: {error}", .path.display())]
    MakePlugin {
        path: PathBuf,
        error: std::io::Error,
    },
    /// A folder inside a new plugin cannot be made.
    #[error(transparent)]
    MakePart(std::io::Error),
    /// A `/plugins` form refused the removal: its words, whole, as it
    /// wrote them for the person ([`crate::ops::PluginFormNext::Refuse`]).
    #[error("{0}")]
    Refused(String),
    #[error("nothing was removed: the plugin changed since it was asked about")]
    Changed,
    #[error("the install was not agreed to, so nothing was installed")]
    NotAgreed,
    /// `--yes` alone, for a plugin with a server outside the OS sandbox.
    #[error(
        "{servers} would run outside the OS sandbox, which --yes does not agree to: pass \
         --allow-outside-sandbox as well"
    )]
    OutsideSandboxNotAgreed { servers: String },
    #[error("that answer was for another install")]
    ConsentForAnother,
    #[error("the fetched copy is gone, so nothing was installed: fetch it again")]
    StageGone,
    #[error("the fetched copy changed after it was read, so nothing was installed")]
    StageChanged,
    #[error(
        "plugin {name} changed since the install was shown, so nothing was installed: fetch it \
         again"
    )]
    InstalledChanged { name: String },
    /// A refusal of an install that had first put back a plugin an earlier
    /// update left moved aside.
    #[error("{error}\n{words}")]
    AfterPutBack {
        words: String,
        error: Box<InstallError>,
    },
    #[error("another install is running in {}: try again when it ends", .root.display())]
    Busy { root: PathBuf },
    #[error("cannot lock {}: {error}", .path.display())]
    Lock {
        path: PathBuf,
        error: std::io::Error,
    },
    /// A folder whose content cannot be hashed cannot be held to what was
    /// shown.
    #[error(
        "{} is too large, or holds what is neither a file nor a folder, so it cannot be checked: \
         nothing was installed",
        .path.display()
    )]
    Unhashable { path: PathBuf },
}

/// A plugin's version, or that it has none.
fn known(version: Option<&str>) -> &str {
    version.unwrap_or("no version")
}
