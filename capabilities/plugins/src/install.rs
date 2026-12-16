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

use std::collections::HashSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use config::Config;

use crate::config_access::PluginsConfigExt as _;
use crate::discovery::{discover, RootSpec, Roots, DATA_FOLDER};
use crate::manifest::{valid_name, MCP_SCHEMA_ID, SCHEMA_ID};
use crate::ops::{self, Change, Place, PluginFormNext, Removal};
use crate::plugin::{Discovered, Found, Scope};
use crate::probe::{self, Report};
use crate::semver::is_greater;
use crate::sheet;
use crate::source::{self, plain_subdir, Source};
use crate::trust::hash_pinned;

/// What `add` did to the plugin root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Installed {
    /// No plugin of that name was there.
    New,
    /// A greater `version` replaced the installed one, in place.
    Updated {
        from: Option<String>,
        to: Option<String>,
    },
    /// `--force` replaced what was there.
    Replaced,
}

/// A plugin `add` put in a plugin root, and what it checked.
#[derive(Debug, Clone)]
pub struct AddReport {
    pub name: String,
    pub scope: Scope,
    /// The plugin's folder.
    pub dir: PathBuf,
    pub installed: Installed,
    /// The manifest's `version`.
    pub version: Option<String>,
    /// Each hook as `before_tool  ./dev.lulu/gate`, an `async` one marked.
    pub hooks: Vec<String>,
    pub skills: Vec<String>,
    /// Servers by their `<plugin>/<server>` name.
    pub servers: Vec<String>,
    /// The servers its `outside_sandbox` lets out of the OS sandbox, each as
    /// `<plugin>/<server>: <why>`: said at install, as on the sheet.
    pub outside_sandbox: Vec<String>,
    /// The variables its servers declare a key in, each server as
    /// `<plugin>/<server>: BRAVE_API_KEY (Brave API key)`: what the person
    /// will be asked for, said before they are (and with `key_store: env`
    /// what they will be asked to allow lulu to read from its environment).
    pub secrets: Vec<String>,
    /// What the check found: the schema half always, the probe for a global
    /// plugin.
    pub check: Report,
}

impl AddReport {
    /// Whether the plugin is installed and a hook or a component the check
    /// found is broken: the folder stays so the author can fix it.
    #[must_use]
    pub fn failed(&self) -> bool {
        self.check.failed()
    }

    /// What to print: the check, then what was installed.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        let mut lines = self.check.lines();
        let label = ops::folder_label(&self.dir, self.scope);
        let version = self
            .version
            .as_deref()
            .map_or_else(String::new, |version| format!(" {version}"));
        let verb = match &self.installed {
            Installed::New => format!("Installed plugin {}{version}", self.name),
            Installed::Updated { from, to } => format!(
                "Updated plugin {} from {} to {}",
                self.name,
                from.as_deref().unwrap_or("an unversioned release"),
                to.as_deref().unwrap_or("an unversioned release")
            ),
            Installed::Replaced => format!("Replaced plugin {}{version}", self.name),
        };
        if self.failed() {
            lines.push(format!(
                "{} is in {label}/{} but its check failed: fix it, then run `lulu plugin check {}`.",
                self.name, self.name, self.name
            ));
        } else {
            lines.push(format!("{verb} in {label}/{}.", self.name));
        }
        lines.push(parts_line("hooks", &self.hooks));
        lines.push(parts_line("skills", &self.skills));
        lines.push(parts_line("servers", &self.servers));
        for outside in &self.outside_sandbox {
            lines.push(format!("Runs outside the OS sandbox: {outside}"));
        }
        for asked in &self.secrets {
            lines.push(format!("Asks for a key: {asked}"));
        }
        if self.scope == Scope::Project {
            lines.push(format!(
                "{} is a project plugin: it asks before it loads, and nothing of it has run. \
                 /plugins trust {} in a session trusts it.",
                self.name, self.name
            ));
        }
        lines
    }
}

fn parts_line(what: &str, parts: &[String]) -> String {
    if parts.is_empty() {
        format!("  {what}: none")
    } else {
        format!("  {what}: {}", parts.join("; "))
    }
}

/// A folder `add` makes inside the plugin root and removes when it is dropped.
struct Staging {
    dir: PathBuf,
}

impl Staging {
    fn new(root: &Path) -> Result<Self, String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.subsec_nanos());
        let dir = root.join(format!(".install-{}-{nanos}", std::process::id()));
        std::fs::create_dir(&dir).map_err(|error| {
            format!(
                "cannot make a staging folder in {}: {error}",
                root.display()
            )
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
fn spec_of(roots: &Roots, scope: Scope) -> Result<&RootSpec, String> {
    roots
        .roots
        .iter()
        .find(|root| root.scope == scope)
        .ok_or_else(|| match scope {
            Scope::Project => "there is no project folder to put a project plugin in".to_owned(),
            Scope::Global => "there is no global plugin folder".to_owned(),
        })
}

/// The folder plugins of `scope` live in, made when it is missing. Each
/// folder from the root's base down is a real folder or is made as one: a
/// link on the way (a repository's own `.lulu` pointing at the home's, say)
/// refuses, so a project plugin can never land where the global ones live,
/// and nothing lands where discovery would not read it.
fn make_root(roots: &Roots, scope: Scope) -> Result<PathBuf, String> {
    let spec = spec_of(roots, scope)?;
    std::fs::create_dir_all(&spec.base)
        .map_err(|error| format!("cannot make {}: {error}", spec.base.display()))?;
    let real_folder = |dir: &Path| -> Result<bool, String> {
        match std::fs::symlink_metadata(dir) {
            Ok(meta) if meta.file_type().is_dir() && !meta.file_type().is_symlink() => Ok(true),
            Ok(_) => Err(format!(
                "{} is a link or a file: lulu puts no plugin through it",
                dir.display()
            )),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(format!("cannot look at {}: {error}", dir.display())),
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
            Err(error) => return Err(format!("cannot make {}: {error}", dir.display())),
        }
    }
    Ok(dir)
}

/// Install the plugin `source` names into the plugin root of `scope`, check it
/// and report. A global plugin is probed (its hooks run); a project plugin
/// only has its schema half checked, because nothing of an untrusted plugin
/// runs.
///
/// An installed plugin of the same name is replaced only by a greater `SemVer`
/// `version` (in place, `PLUGIN_DATA` kept) or with `force`.
///
/// # Errors
///
/// Nothing was installed: the source cannot be fetched, holds no valid plugin,
/// or would overwrite one without the right to; in words to show. A plugin
/// that installed and fails its check is an [`AddReport`] that
/// [`failed`](AddReport::failed), not an error.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
pub async fn add(
    source: &Source,
    registry: &str,
    roots: &Roots,
    scope: Scope,
    force: bool,
    secret_env: &[String],
    sandbox: Option<&capabilities_core::sandbox::Settings>,
) -> Result<AddReport, String> {
    let root = make_root(roots, scope)?;
    let staging = Staging::new(&root)?;
    // Git blocks while it fetches: it runs off the async thread.
    let (folder, from) = {
        let (source, registry, dir) = (source.clone(), registry.to_owned(), staging.dir.clone());
        tokio::task::spawn_blocking(move || fetch(&source, &registry, &dir))
            .await
            .map_err(|error| format!("the fetch stopped: {error}"))??
    };
    if !valid_name(&folder) || (scope == Scope::Global && folder == DATA_FOLDER) {
        return Err(format!(
            "`{folder}` is not a plugin name (1 to 64 of a-z, 0-9, `-` and `.`, and not `data`): \
             the plugin's folder, or for a repository its name, must be its name; \
             name the folder with `#<plugin>`"
        ));
    }
    let stage_base = staging.dir.join("stage");
    let staged = stage_base.join("plugins").join(&folder);
    std::fs::create_dir_all(stage_base.join("plugins"))
        .map_err(|error| format!("cannot make a staging folder: {error}"))?;
    source::copy_tree(&from, &staged).map_err(|error| error.to_string())?;
    let stage_roots = Roots {
        roots: vec![RootSpec {
            base: stage_base,
            relative: "plugins",
            scope,
        }],
        data_root: roots.data_root.clone(),
        checks_root: roots.checks_root.clone(),
    };
    let Some(candidate) = discover(&stage_roots).into_iter().next() else {
        return Err(format!("{folder} holds no plugin"));
    };
    let incoming_version = match &candidate.discovered {
        Discovered::Loaded(plugin) => plugin.manifest.version.clone(),
        Discovered::Rejected(rejection) => {
            return Err(format!(
                "{folder} is not a plugin lulu can install: {}",
                rejection.reason
            ));
        }
        Discovered::Shadowed => return Err(format!("{folder} holds no plugin")),
    };
    let name = candidate.name.clone();
    if scope == Scope::Project {
        if let Ok(global) = spec_of(roots, Scope::Global) {
            let taken = global.base.join(global.relative).join(&name);
            // Anything of the name, a link included, is the global plugin's.
            if std::fs::symlink_metadata(taken).is_ok() {
                return Err(format!(
                    "a global plugin named {name} exists, and it wins over a project plugin of the same name: \
                     the project one would do nothing"
                ));
            }
        }
    }

    let target = root.join(&name);
    let installed = match std::fs::symlink_metadata(&target) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::rename(&staged, &target)
                .map_err(|error| format!("cannot move the plugin into place: {error}"))?;
            Installed::New
        }
        Err(error) => return Err(format!("cannot look at {}: {error}", target.display())),
        Ok(metadata) => {
            if !metadata.file_type().is_dir() || metadata.file_type().is_symlink() {
                return Err(format!(
                    "{} is not a plugin folder (it is a link or a file); remove it by hand",
                    target.display()
                ));
            }
            let installed_version = discover(roots)
                .into_iter()
                .find(|entry| entry.dir == target)
                .and_then(|entry| {
                    entry
                        .plugin()
                        .and_then(|plugin| plugin.manifest.version.clone())
                });
            let decision = decide(
                &name,
                installed_version.as_deref(),
                incoming_version.as_deref(),
                force,
            )?;
            swap(&root, &name, &staged, &target)?;
            decision
        }
    };

    let Some(found) = discover(roots)
        .into_iter()
        .find(|entry| entry.dir == target)
    else {
        return Err(format!("{name} was installed but cannot be found again"));
    };
    let run_hooks = scope == Scope::Global;
    let check = probe::check(&found, roots, run_hooks, secret_env, sandbox).await;
    let Discovered::Loaded(plugin) = &found.discovered else {
        return Err(format!("{name} was installed but cannot be loaded"));
    };
    Ok(AddReport {
        name,
        scope,
        dir: target,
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
    })
}

/// The folder plugins of `scope` live in, made when it is missing: what a
/// client shows when asked to open the plugins folder.
///
/// # Errors
///
/// There is no such folder, or it cannot be made; in words to show.
pub fn plugins_folder(roots: &Roots, scope: Scope) -> Result<PathBuf, String> {
    make_root(roots, scope)
}

/// Fetch the registry at `registry` and read its index. Blocks while git
/// runs: a client calls [`fetch_registry`] from async code.
///
/// # Errors
///
/// The registry cannot be fetched or read; in words to show.
pub fn fetch_index(registry: &str, roots: &Roots) -> Result<crate::registry::Index, String> {
    let root = make_root(roots, Scope::Global)?;
    let staging = Staging::new(&root)?;
    crate::registry::fetch(registry, &staging.dir.join("registry"))
        .map_err(|error| error.to_string())
}

/// [`fetch_index`] off the async thread: what a window awaits so it never
/// blocks on a clone.
///
/// # Errors
///
/// The registry cannot be fetched or read; in words to show.
pub async fn fetch_registry(
    registry: String,
    roots: Roots,
) -> Result<crate::registry::Index, String> {
    tokio::task::spawn_blocking(move || fetch_index(&registry, &roots))
        .await
        .map_err(|error| format!("the fetch stopped: {error}"))?
}

/// `lulu plugin search`: fetch the registry at `registry` and return one line
/// for each plugin whose name, description, hooks or language holds every one
/// of `words`. Nothing is installed.
///
/// # Errors
///
/// The registry cannot be fetched or read; in words to show.
pub fn search(registry: &str, words: &[String], roots: &Roots) -> Result<Vec<String>, String> {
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
) -> Result<Installed, String> {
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
    fn known(version: Option<&str>) -> &str {
        version.unwrap_or("no version")
    }
    Err(format!(
        "plugin {name} is already installed (version: {}) and the new one (version: {}) is not a greater \
         SemVer: pass --force to replace it",
        known(installed),
        known(incoming)
    ))
}

/// Put `staged` where `target` is, keeping the old folder until the new one is
/// in place so a failure leaves the old plugin as it was.
fn swap(root: &Path, name: &str, staged: &Path, target: &Path) -> Result<(), String> {
    let old = root.join(format!(".old-{name}-{}", std::process::id()));
    std::fs::rename(target, &old)
        .map_err(|error| format!("cannot move the installed {name} aside: {error}"))?;
    if let Err(error) = std::fs::rename(staged, target) {
        let _ = std::fs::rename(&old, target);
        return Err(format!("cannot move the plugin into place: {error}"));
    }
    let _ = std::fs::remove_dir_all(&old);
    Ok(())
}

/// Bring the folder `source` names into `staging` and say what the plugin is
/// called there: its folder's name. Returns that name and the folder to copy.
fn fetch(source: &Source, registry: &str, staging: &Path) -> Result<(String, PathBuf), String> {
    match source {
        Source::Path(path) => {
            let metadata = std::fs::symlink_metadata(path)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            if metadata.file_type().is_symlink() {
                return Err(format!(
                    "{} is a link: lulu does not follow links, so name the folder itself",
                    path.display()
                ));
            }
            if !metadata.is_dir() {
                return Err(format!("{} is not a folder", path.display()));
            }
            let folder = std::fs::canonicalize(path)
                .ok()
                .and_then(|real| {
                    real.file_name()
                        .map(|last| last.to_string_lossy().into_owned())
                })
                .ok_or_else(|| format!("{} has no folder name", path.display()))?;
            Ok((folder, path.clone()))
        }
        Source::Git {
            url,
            subdir,
            git_ref,
        } => {
            let clone = staging.join("clone");
            source::clone_shallow(url, git_ref.as_deref(), &clone)
                .map_err(|error| error.to_string())?;
            let (folder, dir) = inside_clone(&clone, subdir.as_deref(), url)?;
            Ok((folder, dir))
        }
        Source::Name { name, tag } => {
            let index = crate::registry::fetch(registry, &staging.join("registry"))
                .map_err(|error| error.to_string())?;
            let Source::Git {
                url,
                subdir,
                git_ref,
            } = index
                .source_of(name, tag.as_deref(), registry)
                .map_err(|error| error.to_string())?
            else {
                return Err("the registry's index gave no repository".to_owned());
            };
            let clone = staging.join("clone");
            source::clone_shallow(&url, git_ref.as_deref(), &clone)
                .map_err(|error| error.to_string())?;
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
) -> Result<(String, PathBuf), String> {
    let Some(subdir) = subdir else {
        let folder = source::repository_name(url).ok_or_else(|| {
            format!("cannot name a plugin after {url}; name its folder with #<plugin>")
        })?;
        return Ok((folder, clone.to_path_buf()));
    };
    if !plain_subdir(subdir) {
        return Err(format!(
            "`{subdir}` must be a folder inside the repository, written without `..` or a leading `/`"
        ));
    }
    let mut dir = clone.to_path_buf();
    for part in Path::new(subdir).components() {
        dir.push(part);
        let metadata = std::fs::symlink_metadata(&dir)
            .map_err(|_| format!("the repository has no folder `{subdir}`"))?;
        if metadata.file_type().is_symlink() {
            return Err(format!(
                "`{subdir}` goes through a link: lulu does not follow links"
            ));
        }
        if !metadata.is_dir() {
            return Err(format!("`{subdir}` is not a folder in the repository"));
        }
    }
    let folder = Path::new(subdir)
        .file_name()
        .map(|last| last.to_string_lossy().into_owned())
        .ok_or_else(|| format!("`{subdir}` names no folder"))?;
    Ok((folder, dir))
}

/// The example `before_tool` entry `lulu plugin new` prints beside the empty
/// `dev.lulu/hooks.json`, in the three ways to write a hook's command. JSON has
/// no comments, so this is where an author sees that a hook is not Rust-only.
#[must_use]
pub fn hook_example() -> String {
    let mut text = String::from(
        "dev.lulu/hooks.json declares no hooks yet. To add a gate, put an entry under \"hooks\":\n\n  \"before_tool\": { \"command\": [\"./dev.lulu/gate\"], \"matcher\": \"bash\" }\n\nThe command is any program that reads one JSON-RPC line and writes one. Three ways to write it:\n",
    );
    for (what, command) in HOOK_COMMANDS {
        let _ = writeln!(text, "  {command}    {what}");
    }
    text
}

/// The command forms `lulu plugin new` shows, with what each runs.
pub const HOOK_COMMANDS: [(&str, &str); 3] = [
    ("a built binary", r#"["./dev.lulu/gate"]"#),
    ("a Python script", r#"["python3", "./dev.lulu/gate.py"]"#),
    ("a Node script", r#"["node", "./dev.lulu/gate.js"]"#),
];

/// Scaffold a conforming plugin called `name` in the plugin root of `scope`:
/// `plugin.json`, an empty `skills/`, an `mcp.json` with no servers and a
/// `dev.lulu/hooks.json` with no hooks. Returns its folder.
///
/// # Errors
///
/// `name` is not a plugin name, the folder exists, or it cannot be written.
pub fn new_plugin(name: &str, roots: &Roots, scope: Scope) -> Result<PathBuf, String> {
    if !valid_name(name) || (scope == Scope::Global && name == DATA_FOLDER) {
        return Err(format!(
            "`{name}` is not a plugin name: 1 to 64 of a-z, 0-9, `-` and `.`, starting and ending with a letter or digit (and not `data`)"
        ));
    }
    let root = make_root(roots, scope)?;
    let dir = root.join(name);
    if std::fs::symlink_metadata(&dir).is_ok() {
        return Err(format!("{} already exists", dir.display()));
    }
    let manifest = serde_json::json!({
        "$schema": SCHEMA_ID,
        "name": name,
        "version": "0.1.0",
        "description": format!("The {name} plugin."),
    });
    let mcp = serde_json::json!({ "$schema": MCP_SCHEMA_ID, "mcpServers": {} });
    let hooks = serde_json::json!({ "protocol": 1, "hooks": {} });
    let write = |relative: &str, value: &serde_json::Value| -> Result<(), String> {
        let text = serde_json::to_string_pretty(value).map_err(|error| error.to_string())?;
        std::fs::write(dir.join(relative), format!("{text}\n"))
            .map_err(|error| format!("cannot write {relative}: {error}"))
    };
    // Made here first, so a failure below removes only what this made.
    std::fs::create_dir(&dir).map_err(|error| format!("cannot make {}: {error}", dir.display()))?;
    let made = (|| {
        std::fs::create_dir(dir.join("skills")).map_err(|error| error.to_string())?;
        std::fs::create_dir(dir.join("dev.lulu")).map_err(|error| error.to_string())?;
        write("plugin.json", &manifest)?;
        write("mcp.json", &mcp)?;
        write("dev.lulu/hooks.json", &hooks)
    })();
    if let Err(why) = made {
        let _ = std::fs::remove_dir_all(&dir);
        return Err(why);
    }
    Ok(dir)
}

/// What `lulu plugin remove` found to do.
#[derive(Debug)]
pub struct Pending {
    removal: Removal,
}

impl Pending {
    /// Look `name` up and see whether lulu may remove it. Returns the question
    /// to ask.
    ///
    /// # Errors
    ///
    /// No such plugin, or its folder is not a plugin folder of a plugin root;
    /// in words to show.
    pub fn of(name: &str, place: &Place<'_>) -> Result<Self, String> {
        match ops::run(ops::Command::Remove(name.to_owned()), place) {
            PluginFormNext::Ask(removal) => Ok(Self { removal }),
            PluginFormNext::Refuse(words) => Err(words),
            PluginFormNext::Open(_) | PluginFormNext::Save(_) => Err(ops::unknown(name)),
        }
    }

    /// What to ask, and where the plugin is.
    #[must_use]
    pub fn question(&self, data: bool) -> String {
        let removal = &self.removal;
        if data {
            format!(
                "Remove plugin {}? Its folder ({}) and its data folder are deleted.",
                removal.name, removal.detail
            )
        } else {
            format!("{} ({})", removal.question, removal.detail)
        }
    }

    /// The question was answered yes: remove the folder (and with `data`, the
    /// plugin's data), forget its check record, and say what happened. The
    /// config changes (the plugin's switch and pin) come back for the caller
    /// to write, also when the data could not go.
    ///
    /// # Errors
    ///
    /// The plugin changed since it was asked about, or could not be removed;
    /// nothing was removed then.
    pub fn confirm(&self, place: &Place<'_>, roots: &Roots, data: bool) -> Result<Removed, String> {
        let saved = match self.removal.confirm(place) {
            PluginFormNext::Save(saved) => saved,
            PluginFormNext::Refuse(words) => return Err(words),
            PluginFormNext::Ask(_) | PluginFormNext::Open(_) => {
                return Err(
                    "nothing was removed: the plugin changed since it was asked about".to_owned(),
                );
            }
        };
        let mut removed = Removed {
            words: saved.words,
            changes: saved.changes,
            data_error: None,
        };
        if data {
            match remove_data(&roots.data_root, &self.removal.name) {
                Ok(true) => {
                    removed.words = format!("Removed plugin {} and its data.", self.removal.name);
                }
                Ok(false) => {}
                Err(error) => removed.data_error = Some(error),
            }
        }
        Ok(removed)
    }
}

/// What a confirmed removal did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Removed {
    /// What to say.
    pub words: String,
    /// The config changes to write: the plugin's switch and pin go.
    pub changes: Vec<Change>,
    /// The folder went but `--data` could not take the data; why.
    pub data_error: Option<String>,
}

/// Delete the data folder of the plugin `name`, `data_root/<name>`, and
/// nothing else: a `data_root` that is a link is not gone through, and a
/// link in the plugin's place is removed itself, never followed. `true` when
/// there was something to delete.
fn remove_data(data_root: &Path, name: &str) -> Result<bool, String> {
    if !valid_name(name) {
        return Err(format!("{name} is not a plugin name: its data was left"));
    }
    match std::fs::symlink_metadata(data_root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(format!("cannot look at {}: {error}", data_root.display())),
        Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
            return Err(format!(
                "{} is a link or a file, so lulu deletes nothing through it",
                data_root.display()
            ));
        }
        Ok(_) => {}
    }
    let folder = data_root.join(name);
    let removed = match std::fs::symlink_metadata(&folder) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => Err(error),
        Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&folder),
        Ok(_) => std::fs::remove_file(&folder),
    };
    removed.map(|()| true).map_err(|error| {
        format!(
            "its data folder {} could not be removed: {error}",
            folder.display()
        )
    })
}

/// Write `changes` into the user-global config `global_cfg` (and `save` it) when they would change
/// it (a plugin that was never switched off or pinned leaves the file alone).
///
/// # Errors
///
/// The config cannot be saved.
pub fn apply_removal_changes(
    changes: &[Change],
    global_cfg: &mut Config,
    save: impl FnOnce(&Config) -> Result<(), String>,
) -> Result<(), String> {
    let off: HashSet<String> = global_cfg.plugins_off();
    let pins = global_cfg.plugins_trusted_pins();
    let needed = changes.iter().any(|change| match change {
        Change::On { key } => off.contains(key),
        Change::Unpin { key } => pins.contains_key(key),
        Change::Pin { .. } | Change::Off { .. } => true,
    });
    if !needed {
        return Ok(());
    }
    for change in changes {
        change.apply(global_cfg);
    }
    save(global_cfg)
}

/// The plugins found, one block each: what `/status` says of the plugin,
/// each hook with its last check, and each secret its `secrets` stanza
/// declares, as `store` keeps it (`key set`, `key missing`, `no key
/// (optional)`) with the account `lulu keys set` takes, or, where the keyring is
/// off by choice, the variable of lulu's environment it is read from. Never a
/// value. With no store every secret is missing. Reading the store may block (a
/// keyring).
#[must_use]
pub fn list_lines(
    cfg: &Config,
    workspace_dirs: &[PathBuf],
    store: Option<&dyn config::credentials::CredentialStore>,
) -> Vec<String> {
    let mut found = discover(&Roots::lulu(workspace_dirs));
    hash_pinned(&mut found, &cfg.plugins_trusted_pins());
    if found.is_empty() {
        return vec!["No plugins found.".to_owned()];
    }
    let rows = crate::status::status_rows(
        &found,
        &cfg.plugins_off(),
        &cfg.plugins_trusted_pins(),
        &capabilities_core::CanonicalTool::switched_off_in(cfg),
    );
    let entries = sheet::entries(cfg, workspace_dirs);
    let mut lines = Vec::new();
    for (entry, row) in found.iter().zip(rows) {
        lines.push(format!("{}: {}", row.field, row.value));
        if let Some(listed) = sheet::find(&entries, &entry.name) {
            for line in listed.hook_lines() {
                lines.push(format!("  {line}"));
            }
        }
        if let Some(plugin) = entry.plugin() {
            lines.extend(key_lines(cfg, plugin, store));
        }
    }
    lines
}

/// One line per secret `plugin` declares: its state in `store` and its
/// account. Where the store is the OS keyring left off by the person's choice
/// (`key_store: env`) the secret is read from lulu's environment: the line says
/// from which variable (the one of its own name, or the user's `secret_env`
/// mapping in `cfg`) and whether it is set there.
fn key_lines(
    cfg: &Config,
    plugin: &crate::plugin::Plugin,
    store: Option<&dyn config::credentials::CredentialStore>,
) -> Vec<String> {
    let from_environment = store.is_some_and(|store| store.off_because().is_some());
    let env = capabilities_core::SecretEnv::of_config(cfg);
    plugin
        .hooks
        .secrets
        .iter()
        .map(|declared| {
            let server = format!("{}/{}", plugin.name, declared.server);
            let secret = declared.secret();
            if from_environment {
                let source = env.source_of(&server, &secret);
                let set = source.variable().is_some_and(|variable| {
                    std::env::var_os(variable).is_some_and(|value| !value.is_empty())
                });
                return format!("  {}", secret.env_note(&source, set));
            }
            let account = secret.account(&server);
            let kept = store.is_some_and(|store| {
                store.get(&account).ok().flatten().is_some_and(|value| {
                    !config::credentials::ExposeSecret::expose_secret(&value).is_empty()
                })
            });
            format!("  {} ({account})", secret.note(kept))
        })
        .collect()
}

/// The plugin named `name` among `found`, hashed for its pin, for a command
/// that acts on one plugin.
#[must_use]
pub fn find_plugin(cfg: &Config, roots: &Roots, name: &str) -> Option<Found> {
    let mut found = discover(roots);
    hash_pinned(&mut found, &cfg.plugins_trusted_pins());
    ops::find(&found, name).cloned()
}
