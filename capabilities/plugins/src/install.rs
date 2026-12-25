//! `lulu plugin add | list | new | remove`: installing and managing plugin
//! folders from outside a session, for every client that offers it.
//!
//! The folder is the registry (`ls ~/.lulu/plugins` is the truth), so this
//! module only moves folders: an install is two steps, [`prepare`] and
//! [`Prepared::apply`]. The first fetches into a hidden staging folder inside
//! the plugin root (same file system, and discovery skips names that start
//! with a dot), checks what landed with the loader and says what would be
//! installed; the second, once that is agreed to, renames it into place.
//! `remove` deletes a folder directly under a plugin root and nothing else.
//! `PLUGIN_DATA` lives outside the folder, so an update never touches it and a
//! removal leaves it unless asked.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::discovery::{RootSpec, Roots};
use crate::plugin::Scope;
use crate::source::Source;

mod error;
mod fetch;
mod list_lines;
mod parts_listing;
mod plan;
mod prepared;
mod record;
mod removal;
mod report;
mod scaffold;
pub(crate) mod semver;
mod staging;
pub use error::InstallError;
pub use list_lines::{find_plugin, list_lines};
pub use parts_listing::{
    FileChanges, FileDigests, HookPart, OutsidePart, PartsListing, ServerPart,
};
pub use plan::{
    Before, Consent, ConsentFlags, InstallPlan, PlanChanges, PlanKind, PlanLine, PlanRelease,
    PlanSandbox,
};
pub use prepared::{prepare, PrepareRequest, Prepared};
pub use record::{InstallRecord, Origin};
pub use removal::{apply_removal_changes, Pending, Removed};
pub use report::{AddReport, Installed};
pub use scaffold::{hook_example, new_plugin, HOOK_COMMANDS};
use staging::Staging;

/// The root plugins of `scope` are read from.
fn spec_of(roots: &Roots, scope: Scope) -> Result<&RootSpec, InstallError> {
    roots
        .roots
        .iter()
        .find(|root| root.scope == scope)
        .ok_or(match scope {
            Scope::Project => InstallError::NoProjectFolder,
            Scope::Global => InstallError::NoGlobalFolder,
        })
}

/// The folder plugins of `scope` live in, made when it is missing. Each
/// folder from the root's base down is a real folder or is made as one: a
/// link on the way (a repository's own `.lulu` pointing at the home's, say)
/// refuses, so a project plugin can never land where the global ones live,
/// and nothing lands where discovery would not read it.
fn make_root(roots: &Roots, scope: Scope) -> Result<PathBuf, InstallError> {
    let spec = spec_of(roots, scope)?;
    std::fs::create_dir_all(&spec.base).map_err(|error| InstallError::MakeBase {
        path: spec.base.clone(),
        error,
    })?;
    let real_folder = |dir: &Path| -> Result<bool, InstallError> {
        match std::fs::symlink_metadata(dir) {
            Ok(meta) if meta.file_type().is_dir() && !meta.file_type().is_symlink() => Ok(true),
            Ok(_) => Err(InstallError::NotRealFolder {
                path: dir.to_path_buf(),
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(InstallError::LookAtFolder {
                path: dir.to_path_buf(),
                error,
            }),
        }
    };
    let mut dir = spec.base.clone();
    for part in Path::new(spec.relative).components() {
        dir.push(part);
        if real_folder(&dir)? {
            continue;
        }
        match std::fs::create_dir(&dir) {
            Ok(()) => {}
            // Made by someone else meanwhile: it must still be a real folder.
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
                real_folder(&dir)?;
            }
            Err(error) => return Err(InstallError::MakeFolder { path: dir, error }),
        }
    }
    Ok(dir)
}

/// What `add` is asked to install, where, and how.
#[derive(Debug, Clone, Copy)]
pub struct AddRequest<'a> {
    /// Where the plugin comes from.
    pub source: &'a Source,
    /// The registry a plugin named by its name is looked up in.
    pub registry: &'a str,
    /// The plugin roots, and where plugins keep their data and records.
    pub roots: &'a Roots,
    /// The plugin root it goes into.
    pub scope: Scope,
    /// Whether it replaces an installed plugin of the same name whatever the
    /// two versions say.
    pub force: bool,
    /// The variables of lulu's environment its secrets may be read from.
    pub secret_env: &'a [String],
    /// The sandbox its hooks are probed in; `None` probes them outside one.
    pub sandbox: Option<&'a capabilities_core::sandbox::Settings>,
}

/// [`prepare`] and [`Prepared::apply`] in one, agreeing to whatever the plan
/// says: for a caller whose user already asked for exactly this install and is
/// shown nothing before it.
///
/// An installed plugin of the same name is replaced only by a greater `SemVer`
/// `version` (in place, `PLUGIN_DATA` kept) or with `force`.
///
/// # Errors
///
/// Nothing was installed: the source cannot be fetched, holds no valid plugin,
/// or would overwrite one without the right to. A plugin
/// that installed and fails its check is an [`AddReport`] that
/// [`failed`](AddReport::failed), not an error.
pub async fn add(request: AddRequest<'_>) -> Result<AddReport, InstallError> {
    let AddRequest {
        source,
        registry,
        roots,
        scope,
        force,
        secret_env,
        sandbox,
    } = request;
    let prepared = prepare(PrepareRequest {
        source,
        registry,
        roots,
        scope,
        force,
        sandbox,
        pins: &HashMap::new(),
    })
    .await?;
    let consent = prepared.plan().agreed_by_answer();
    prepared.apply(consent, secret_env).await
}

/// The folder plugins of `scope` live in, made when it is missing: what a
/// client shows when asked to open the plugins folder.
///
/// # Errors
///
/// There is no such folder, or it cannot be made.
pub fn plugins_folder(roots: &Roots, scope: Scope) -> Result<PathBuf, InstallError> {
    make_root(roots, scope)
}

/// Fetch the registry at `registry` and read its index. Blocks while git
/// runs: a client calls [`fetch_registry`] from async code.
///
/// # Errors
///
/// The registry cannot be fetched or read.
pub fn fetch_index(registry: &str, roots: &Roots) -> Result<crate::registry::Index, InstallError> {
    let root = make_root(roots, Scope::Global)?;
    let staging = Staging::new(&root, &roots.installs_root)?;
    Ok(crate::registry::fetch(registry, &staging.dir.join("registry"))?.index)
}

/// [`fetch_index`] off the async thread: what a window awaits so it never
/// blocks on a clone.
///
/// # Errors
///
/// The registry cannot be fetched or read.
pub async fn fetch_registry(
    registry: String,
    roots: Roots,
) -> Result<crate::registry::Index, InstallError> {
    tokio::task::spawn_blocking(move || fetch_index(&registry, &roots))
        .await
        .map_err(|error| InstallError::IndexFetchStopped { error })?
}

/// `lulu plugin search`: fetch the registry at `registry` and return one line
/// for each plugin whose name, description, hooks or language holds every one
/// of `words`. Nothing is installed.
///
/// # Errors
///
/// The registry cannot be fetched or read.
pub fn search(
    registry: &str,
    words: &[String],
    roots: &Roots,
) -> Result<Vec<String>, InstallError> {
    let index = fetch_index(registry, roots)?;
    Ok(index
        .search(words)
        .into_iter()
        .map(|(name, entry)| crate::registry::search_line(name, entry))
        .collect())
}
