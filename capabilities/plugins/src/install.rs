//! `lulu plugin add | list | new | remove`: installing and managing plugin
//! folders from outside a session, for every client that offers it.
//!
//! The folder is the registry (`ls ~/.lulu/plugins` is the truth), so this
//! module only moves folders: an install is two steps, [`prepare`] and
//! [`Prepared::apply`]. The first fetches into a private staging folder of
//! lulu's home, checks what landed with the loader and says what would be
//! installed; the second, once that is agreed to, renames it into place (by
//! way of a hidden folder of the plugin root, which discovery skips, as the
//! rename must be on one file system).
//! `remove` deletes a folder directly under a plugin root and nothing else.
//! `PLUGIN_DATA` lives outside the folder, so an update never touches it and a
//! removal leaves it unless asked.

use std::path::{Path, PathBuf};

use crate::discovery::{RootSpec, Roots};
use crate::plugin::Scope;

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
pub(crate) use parts_listing::{reaches_outside, shown_version};
pub use parts_listing::{
    FileChanges, FileDigests, HookPart, OutsidePart, PartsListing, ServerPart, ToolPart,
};
pub(crate) use plan::{outside_names, outside_sentence};
pub use plan::{
    Before, Consent, ConsentFlags, InstallPlan, PlanChanges, PlanKind, PlanLine, PlanRelease,
    PlanSandbox,
};
pub(crate) use prepared::parts_off;
pub use prepared::{prepare, PrepareRequest, Prepared};
pub use record::{InstallRecord, Origin};
pub use removal::{apply_removal_changes, Pending, Removed};
pub use report::{AddReport, Installed};
pub use scaffold::{hook_example, new_plugin, HOOK_COMMANDS};
pub(crate) use staging::forget_swaps;

/// Finish or undo the swaps that did not end in each plugin root that is
/// there, so that a plugin an interrupted update left moved aside is found by
/// its name.
pub(crate) fn settle_roots(roots: &Roots) {
    for spec in &roots.roots {
        if let Some(root) = standing_root(spec) {
            staging::settle(&root, &roots.installs_root);
        }
    }
}

/// The plugin folder of `spec`, when it and each folder on the way from its
/// base are real ones, as [`make_root`] makes them.
fn standing_root(spec: &RootSpec) -> Option<PathBuf> {
    let mut dir = spec.base.clone();
    for part in Path::new(spec.relative).components() {
        dir.push(part);
        if !std::fs::symlink_metadata(&dir).ok()?.file_type().is_dir() {
            return None;
        }
    }
    Some(dir)
}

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
    let staging = prepared::new_staging(roots)?;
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
