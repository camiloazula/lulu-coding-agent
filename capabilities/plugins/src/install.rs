//! `lulu plugin add | list | new | remove`: installing and managing plugin
//! folders from outside a session, for every client that offers it.
//!
//! The folder is the registry (`ls ~/.lulu/plugins` is the truth), so this
//! module only moves folders: `add` fetches into a hidden staging folder
//! inside the plugin root (same file system, and discovery skips names that
//! start with a dot), checks what landed with the loader, and renames it into
//! place; `remove` deletes a folder directly under a plugin root and nothing
//! else. `PLUGIN_DATA` lives outside the folder, so an update never touches
//! it and a removal leaves it unless asked.

use std::path::{Path, PathBuf};

use crate::discovery::{discover, RootSpec, Roots, DATA_FOLDER};
use crate::manifest::valid_name;
use crate::plugin::{Discovered, Plugin, Scope};
use crate::probe::{self, Report};
use crate::source::{self, plain_subdir, GitRules, Source};

mod error;
mod list_lines;
mod removal;
mod report;
mod scaffold;
pub(crate) mod semver;
pub use error::InstallError;
pub use list_lines::{find_plugin, list_lines};
pub use removal::{apply_removal_changes, Pending, Removed};
pub use report::{AddReport, Installed};
pub use scaffold::{hook_example, new_plugin, HOOK_COMMANDS};
use semver::is_greater;

/// A folder `add` makes inside the plugin root and removes when it is dropped.
struct Staging {
    dir: PathBuf,
}

impl Staging {
    fn new(root: &Path) -> Result<Self, InstallError> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.subsec_nanos());
        let dir = root.join(format!(".install-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&dir).map_err(|error| InstallError::Staging {
            root: root.to_path_buf(),
            error,
        })?;
        Ok(Self { dir })
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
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

/// What `add` is asked to install, where, and how.
#[derive(Debug, Clone, Copy)]
pub struct AddRequest<'a> {
    /// Where the plugin comes from.
    pub source: &'a Source,
    /// The registry a plugin named by its name is looked up in.
    pub registry: &'a str,
    /// The plugin roots, and where plugins keep their data and checks.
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

/// Install the plugin `source` names into the plugin root of `scope` (the
/// fields of `request`), check it and report. A global plugin is probed (its
/// hooks run); a project plugin only has its schema half checked, because
/// nothing of an untrusted plugin runs.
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
        roots,
        scope,
        secret_env,
        sandbox,
        ..
    } = request;
    let root = make_root(roots, scope)?;
    let staging = Staging::new(&root)?;
    let StagedCopy {
        folder,
        copy: staged,
        roots: stage_roots,
    } = stage(request, &staging).await?;
    let (name, incoming_version) = candidate(&stage_roots, folder)?;
    if scope == Scope::Project {
        refuse_global_name(roots, &name)?;
    }

    let target = root.join(&name);
    let installed = put_in_place(
        request,
        &root,
        &name,
        &staged,
        &target,
        incoming_version.as_deref(),
    )?;

    let Some(found) = discover(roots)
        .into_iter()
        .find(|entry| entry.dir == target)
    else {
        return Err(InstallError::Lost { name });
    };
    let run_hooks = scope == Scope::Global;
    let check = probe::check(&found, roots, run_hooks, secret_env, sandbox).await;
    let Discovered::Loaded(plugin) = &found.discovered else {
        return Err(InstallError::Unloadable { name });
    };
    Ok(add_report(plugin, name, scope, target, installed, check))
}

/// The plugin a source holds, copied into a stage that is a plugin root of
/// its own.
struct StagedCopy {
    /// The name of the folder the source holds the plugin in.
    folder: String,
    /// Where the copy is.
    copy: PathBuf,
    /// The stage's roots: the stage, and the real data and checks roots.
    roots: Roots,
}

/// Fetch `request`'s source into `staging`, and copy the plugin it holds into
/// a stage of its own.
async fn stage(request: AddRequest<'_>, staging: &Staging) -> Result<StagedCopy, InstallError> {
    let AddRequest {
        source,
        registry,
        roots,
        scope,
        ..
    } = request;
    // Git blocks while it fetches: it runs off the async thread.
    let (folder, from) = {
        let (source, registry, dir) = (source.clone(), registry.to_owned(), staging.dir.clone());
        tokio::task::spawn_blocking(move || fetch(&source, &registry, &dir))
            .await
            .map_err(|error| InstallError::FetchStopped { error })??
    };
    if !valid_name(&folder) || (scope == Scope::Global && folder == DATA_FOLDER) {
        return Err(InstallError::NotPluginName { folder });
    }
    let stage_base = staging.dir.join("stage");
    let staged = stage_base.join("plugins").join(&folder);
    std::fs::create_dir_all(stage_base.join("plugins"))
        .map_err(|error| InstallError::StageFolder { error })?;
    source::copy_tree(&from, &staged)?;
    let stage_roots = Roots {
        roots: vec![RootSpec {
            base: stage_base,
            relative: "plugins",
            scope,
        }],
        data_root: roots.data_root.clone(),
        checks_root: roots.checks_root.clone(),
    };
    Ok(StagedCopy {
        folder,
        copy: staged,
        roots: stage_roots,
    })
}

/// The plugin the stage holds, as the loader reads it: its name and the
/// version it declares, or why it is refused.
fn candidate(
    stage_roots: &Roots,
    folder: String,
) -> Result<(String, Option<String>), InstallError> {
    let Some(candidate) = discover(stage_roots).into_iter().next() else {
        return Err(InstallError::NothingFound { folder });
    };
    let incoming_version = match &candidate.discovered {
        Discovered::Loaded(plugin) => plugin.manifest.version.clone(),
        Discovered::Rejected(rejection) => {
            return Err(InstallError::Rejected {
                folder,
                reason: rejection.reason.clone(),
            });
        }
        Discovered::Shadowed => return Err(InstallError::Shadowed { folder }),
    };
    Ok((candidate.name, incoming_version))
}

/// A project plugin may not take the name of a global one.
fn refuse_global_name(roots: &Roots, name: &str) -> Result<(), InstallError> {
    if let Ok(global) = spec_of(roots, Scope::Global) {
        let taken = global.base.join(global.relative).join(name);
        // Anything of the name, a link included, is the global plugin's.
        if std::fs::symlink_metadata(taken).is_ok() {
            return Err(InstallError::GlobalWins {
                name: name.to_owned(),
            });
        }
    }
    Ok(())
}

/// Put the staged copy at `target`: renamed into place when nothing is there,
/// swapped for the plugin that is when [`decide`] lets it.
fn put_in_place(
    request: AddRequest<'_>,
    root: &Path,
    name: &str,
    staged: &Path,
    target: &Path,
    incoming_version: Option<&str>,
) -> Result<Installed, InstallError> {
    let AddRequest { roots, force, .. } = request;
    let installed = match std::fs::symlink_metadata(target) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::rename(staged, target).map_err(|error| InstallError::Place { error })?;
            Installed::New
        }
        Err(error) => {
            return Err(InstallError::LookAtTarget {
                path: target.to_path_buf(),
                error,
            })
        }
        Ok(metadata) => {
            if !metadata.file_type().is_dir() || metadata.file_type().is_symlink() {
                return Err(InstallError::NotPluginFolder {
                    path: target.to_path_buf(),
                });
            }
            let installed_version = discover(roots)
                .into_iter()
                .find(|entry| entry.dir == target)
                .and_then(|entry| {
                    entry
                        .plugin()
                        .and_then(|plugin| plugin.manifest.version.clone())
                });
            let decision = decide(name, installed_version.as_deref(), incoming_version, force)?;
            swap(root, name, staged, target)?;
            decision
        }
    };
    Ok(installed)
}

/// What `add` reports of `plugin`, installed at `dir` and checked.
fn add_report(
    plugin: &Plugin,
    name: String,
    scope: Scope,
    dir: PathBuf,
    installed: Installed,
    check: Report,
) -> AddReport {
    AddReport {
        name,
        scope,
        dir,
        installed,
        version: plugin.manifest.version.clone(),
        hooks: plugin
            .hooks
            .entries
            .iter()
            .map(|(point, spec)| {
                format!(
                    "{}  {}{}",
                    point.as_str(),
                    spec.command.join(" "),
                    if spec.is_async { "  (async)" } else { "" }
                )
            })
            .collect(),
        skills: plugin.skills.clone(),
        servers: plugin
            .mcp_servers
            .iter()
            .map(capabilities_core::PluginMcpServer::id)
            .collect(),
        outside_sandbox: plugin
            .hooks
            .outside_sandbox
            .iter()
            .filter(|declared| {
                plugin
                    .mcp_servers
                    .iter()
                    .any(|server| server.name == declared.server)
            })
            .map(|declared| format!("{}/{}: {}", plugin.name, declared.server, declared.why))
            .collect(),
        secrets: plugin
            .server_secrets()
            .iter()
            .map(capabilities_core::ServerSecrets::asks_for)
            .collect(),
        check,
    }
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
    let staging = Staging::new(&root)?;
    Ok(crate::registry::fetch(
        registry,
        &staging.dir.join("registry"),
    )?)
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

/// Whether an installed plugin may be replaced by the incoming one.
fn decide(
    name: &str,
    installed: Option<&str>,
    incoming: Option<&str>,
    force: bool,
) -> Result<Installed, InstallError> {
    if force {
        return Ok(Installed::Replaced);
    }
    if let (Some(installed), Some(incoming)) = (installed, incoming) {
        if is_greater(incoming, installed) {
            return Ok(Installed::Updated {
                from: Some(installed.to_owned()),
                to: Some(incoming.to_owned()),
            });
        }
    }
    Err(InstallError::NotGreater {
        name: name.to_owned(),
        installed: installed.map(str::to_owned),
        incoming: incoming.map(str::to_owned),
    })
}

/// Put `staged` where `target` is, keeping the old folder until the new one is
/// in place so a failure leaves the old plugin as it was.
fn swap(root: &Path, name: &str, staged: &Path, target: &Path) -> Result<(), InstallError> {
    let old = root.join(format!(".old-{name}-{}", std::process::id()));
    std::fs::rename(target, &old).map_err(|error| InstallError::MoveAside {
        name: name.to_owned(),
        error,
    })?;
    if let Err(error) = std::fs::rename(staged, target) {
        let _ = std::fs::rename(&old, target);
        return Err(InstallError::Swap { error });
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

/// Bring the folder `source` names into `staging` and say what the plugin is
/// called there: its folder's name. Returns that name and the folder to copy.
fn fetch(
    source: &Source,
    registry: &str,
    staging: &Path,
) -> Result<(String, PathBuf), InstallError> {
    match source {
        Source::Path(path) => {
            let metadata =
                std::fs::symlink_metadata(path).map_err(|error| InstallError::PathUnreadable {
                    path: path.clone(),
                    error,
                })?;
            if metadata.file_type().is_symlink() {
                return Err(InstallError::PathLink { path: path.clone() });
            }
            if !metadata.is_dir() {
                return Err(InstallError::PathNotFolder { path: path.clone() });
            }
            let folder = dunce::canonicalize(path)
                .ok()
                .and_then(|real| {
                    real.file_name()
                        .map(|last| last.to_string_lossy().into_owned())
                })
                .ok_or_else(|| InstallError::NoFolderName { path: path.clone() })?;
            Ok((folder, path.clone()))
        }
        Source::Git {
            url,
            subdir,
            git_ref,
        } => {
            let clone = staging.join("clone");
            source::clone_shallow(url, git_ref.as_deref(), &clone, GitRules::TYPED)?;
            let (folder, dir) = inside_clone(&clone, subdir.as_deref(), url)?;
            Ok((folder, dir))
        }
        Source::Name { name, tag } => {
            let index = crate::registry::fetch(registry, &staging.join("registry"))?;
            let Source::Git {
                url,
                subdir,
                git_ref,
            } = index.source_of(name, tag.as_deref(), registry)?
            else {
                return Err(InstallError::NoRepository);
            };
            let clone = staging.join("clone");
            source::clone_shallow(&url, git_ref.as_deref(), &clone, GitRules::TYPED)?;
            let (_, dir) = inside_clone(&clone, subdir.as_deref(), &url)?;
            // A registry name is the plugin's name, whatever its folder is.
            Ok((name.clone(), dir))
        }
    }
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
