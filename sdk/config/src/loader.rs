use crate::schema::Config;
use model::ProviderName;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub(crate) mod key_route;
mod merge;
mod project_file;
mod project_overrides;
mod project_providers;
mod project_telemetry;
mod saved_key_store;
mod writer;

pub(crate) use key_route::address_spelling;
use merge::{merge, merge_global};
pub use project_file::{Ignored, ProjectFile};
pub use project_overrides::{
    is_global_only, project_forbids, project_may_set, project_settings, IgnoredProjectSettings,
    ProjectForbids, GLOBAL_ENABLED, GLOBAL_ONLY, NARROW_ONLY, PROJECT_MAY_SET, SWITCHABLE_TOOLS,
};
pub use project_telemetry::{project_telemetry, IgnoredProjectTelemetry};
pub use saved_key_store::{
    saved_global_key_store, saved_key_store, SavedKeyStore, SavedKeyStoreProblem,
};
pub(crate) use writer::Merged;
pub use writer::{
    lock_path, save_config_to_path, save_config_to_path_removing, save_config_to_path_settling,
    Removal,
};

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("{}: {source}", path.display())]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{}: {source}", path.display())]
    Yaml {
        path: PathBuf,
        #[source]
        source: serde_yaml::Error,
    },
    #[error(
        "{}: provider \"{name}\" has no `protocol`; set `protocol: openai-compatible` \
         or `anthropic-compatible`",
        path.display()
    )]
    UnresolvedProtocol { path: PathBuf, name: String },
    #[error(
        "{}: refusing a config write that would remove every configured provider \
         (it would drop their endpoints and settings); edit the file directly if this \
         is intentional",
        path.display()
    )]
    ProviderWipe { path: PathBuf },
    #[error(
        "{}: refusing a config write that would clear the configured model \
         (the next start would have no selection to recover); edit the file \
         directly if this is intentional",
        path.display()
    )]
    ModelWipe { path: PathBuf },
}

impl ConfigError {
    fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_path_buf(),
            source,
        }
    }

    fn yaml(path: &Path, source: serde_yaml::Error) -> Self {
        Self::Yaml {
            path: path.to_path_buf(),
            source,
        }
    }
}

/// A provider with an entry whose protocol cannot be resolved is a load error:
/// the enum key that used to guarantee a protocol is now a free-form name.
/// Checked on the MERGED view (a project file may restate a global provider
/// without repeating its `protocol`) and before a save.
fn check_protocols(path: &Path, cfg: &Config) -> Result<(), ConfigError> {
    match cfg.unresolved_protocol() {
        Some(name) => Err(ConfigError::UnresolvedProtocol {
            path: path.to_path_buf(),
            name: name.to_string(),
        }),
        None => Ok(()),
    }
}

/// A config file with an `api_key:` under a provider, and the providers that
/// hold one. A key is never read from a file (it lives in the OS keyring), so
/// the line does nothing; the client says so once at start. lulu neither reads,
/// moves nor copies the key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoredApiKeys {
    /// The file that holds the line.
    pub path: PathBuf,
    /// The providers whose section holds an `api_key`, in file order. A name
    /// that is not a valid provider name (it would be echoed into a terminal)
    /// is left out.
    pub providers: Vec<ProviderName>,
    /// Whether this is the user-global file (lulu saves it, and the line goes
    /// with the next save) rather than a project's (lulu never writes it).
    pub global: bool,
}

/// The config files in force (the user-global one, then the nearest project's)
/// that still hold an `api_key:` under a provider, each with the providers it
/// names. Reads the files as text only: a file that does not parse is the
/// loader's error to report, not this scan's.
#[must_use]
pub fn ignored_api_keys() -> Vec<IgnoredApiKeys> {
    let cwd = std::env::current_dir().unwrap_or_default();
    let global = crate::StorageDirs::lulu_home().config_file();
    let project = find_project_config(&cwd);
    ignored_api_keys_in(&global, project.as_deref())
}

/// [`ignored_api_keys`] for the given `global` file and the `project` file, if
/// any.
fn ignored_api_keys_in(global: &Path, project: Option<&Path>) -> Vec<IgnoredApiKeys> {
    api_keys_in_file(global, true)
        .into_iter()
        .chain(project.and_then(|path| api_keys_in_file(path, false)))
        .collect()
}

/// The providers of the config file at `path` that hold an `api_key:`, or
/// `None` when it has none or cannot be read.
fn api_keys_in_file(path: &Path, global: bool) -> Option<IgnoredApiKeys> {
    let text = std::fs::read_to_string(path).ok()?;
    let doc: serde_yaml::Value = serde_yaml::from_str(&text).ok()?;
    let providers: Vec<ProviderName> = doc
        .get("providers")?
        .as_mapping()?
        .iter()
        .filter(|(_, section)| {
            section.get("api_key").is_some_and(|key| match key {
                serde_yaml::Value::Null => false,
                serde_yaml::Value::String(text) => !text.is_empty(),
                _ => true,
            })
        })
        .filter_map(|(name, _)| ProviderName::new(name.as_str()?).ok())
        .collect();
    (!providers.is_empty()).then(|| IgnoredApiKeys {
        path: path.to_path_buf(),
        providers,
        global,
    })
}

/// Find nearest .lulu/config.yaml by walking up from `start`. A user-global
/// file is never a project's: neither the active Lulu home's (lulu run under
/// `~` would overlay its own global config on itself) nor `~/.lulu`'s when
/// another home is in force (a sandbox must not read the real one as a
/// project, the way a run from `~/code/...` would reach it).
pub(crate) fn find_project_config(start: &Path) -> Option<PathBuf> {
    let global = [
        crate::StorageDirs::lulu_home().config_file(),
        crate::StorageDirs::default_lulu_home().config_file(),
    ];
    find_project_config_excluding(start, &global)
}

/// The project config file of the working directory, the one the loader merges
/// (`None`: there is none, or the only one found is the user-global file).
pub(crate) fn project_config_path() -> Option<PathBuf> {
    find_project_config(&std::env::current_dir().unwrap_or_default())
}

/// [`find_project_config`] skipping the files in `global`, however they are
/// spelled (`/var/...` and `/private/var/...` on macOS resolve alike).
fn find_project_config_excluding(start: &Path, global: &[PathBuf]) -> Option<PathBuf> {
    let resolved = |path: &Path| std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let excluded: Vec<PathBuf> = global.iter().map(|path| resolved(path)).collect();
    let mut dir = start.to_path_buf();
    loop {
        let candidate = dir.join(".lulu").join("config.yaml");
        if candidate.exists() && !excluded.contains(&resolved(&candidate)) {
            return Some(candidate);
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn parse_file(path: &Path) -> Result<Config, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|e| ConfigError::io(path, e))?;
    parse_text(path, &text)
}

/// The config in `text`, read from the file at `path` (named in an error). The
/// document remembers which providers the file had
/// ([`Config::providers_in_file`]).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn parse_text(path: &Path, text: &str) -> Result<Config, ConfigError> {
    let mut cfg: Config = serde_yaml::from_str(text).map_err(|e| ConfigError::yaml(path, e))?;
    migrate_capability_keys(&mut cfg);
    cfg.providers_in_file = Some(cfg.providers.keys().cloned().collect());
    Ok(cfg)
}

/// Capability names a file may still use, and what each is called now.
const RENAMED_CAPABILITIES: &[(&str, &str)] = &[("session-context", "workspace-context")];

/// Move settings written under a renamed capability to its current name. An
/// entry already under the current name wins; the old one is dropped.
fn migrate_capability_keys(cfg: &mut Config) {
    for (old, new) in RENAMED_CAPABILITIES {
        if let Some(entry) = cfg.capabilities.remove(*old) {
            cfg.capabilities.entry((*new).to_string()).or_insert(entry);
        }
    }
}

/// Return the path of the user-global config file (~/.lulu/config.yaml),
/// creating the directory owner-only (`0700`) if it doesn't exist and
/// tightening it if an older build left it world-readable: it holds the
/// config, session transcripts and logs.
pub fn user_config_path() -> PathBuf {
    let path = crate::StorageDirs::lulu_home().config_file();
    if let Some(parent) = path.parent() {
        let _ = secure_storage::ensure_private_dir(parent);
    }
    path
}

/// Persist `cfg` to the user-global config file. Existing fields not
/// represented in `Config` will be lost — this is fine for our schema.
///
/// `cfg` is the *merged runtime* config — global ⊕ project. Writing it
/// verbatim could bake project-owned fields into the global file. So we
/// persist only the *global doc*: the on-disk global file is re-read and its own
/// `instructions`/`system_prompt` are kept, while the runtime settings the
/// user actually changed (model, providers, capabilities, …) overlay it.
/// `parse_file` parses just the YAML — it does NOT append the `.md` files —
/// so the disk values are exactly the global file's own fields.
///
/// Refuses to overwrite a config file that currently exists but fails to
/// parse: [`load_config`] falls back to defaults on a parse error, so a
/// blind save here would silently clobber the user's real config (providers,
/// model, settings) with defaults. If the existing file is broken,
/// surface that rather than destroying it. Also refuses a write that would
/// remove every configured provider ([`ConfigError::ProviderWipe`]) or clear the
/// model selection ([`ConfigError::ModelWipe`]) — either from a runtime writer
/// means lost state, never user intent.
pub fn save_user_config(cfg: &Config) -> Result<(), ConfigError> {
    save_config_to_path(&user_config_path(), cfg)
}

/// Load ONLY the user-global config file (`~/.lulu/config.yaml`) merged onto
/// defaults — no project overlay, no `.md` files. This is what boot-time
/// materialization edits and writes back, so project-local provider keys /
/// capability picks never leak into the global file (the merged runtime view
/// from [`load_config`] must NOT be persisted to the global doc).
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn load_global_config() -> Config {
    match try_load_global_config() {
        Ok(cfg) => cfg,
        Err(e) => {
            tracing::error!(
                error = %e,
                "failed to parse global config; ignoring it for this run"
            );
            Config::default()
        }
    }
}

/// Load ONLY the user-global config file, returning an error instead of
/// falling back to defaults when the file exists but cannot be parsed.
///
/// The permissive [`load_global_config`] behavior is useful at startup, where
/// lulu should still open with defaults. Live reloads use this stricter path so
/// an unreadable or invalid config file cannot replace a working runtime
/// config with an empty-key default.
///
/// Strictness here means *syntactic* strictness only: every `Config` field is
/// optional, so an empty (or torn-write-truncated) file still parses to a
/// providers-empty default. Callers that hot-swap a running config must apply
/// a semantic guard on top — the reload path refuses a snapshot that would
/// drop every configured provider, and `save_config_to_path` refuses to
/// persist one.
pub fn try_load_global_config() -> Result<Config, ConfigError> {
    read_global(&crate::StorageDirs::lulu_home().config_file())
}

/// The global doc at `path` merged onto defaults, refused when a provider in it
/// has no resolvable protocol. A missing file is the defaults.
fn read_global(path: &Path) -> Result<Config, ConfigError> {
    let mut cfg = Config::default();
    if path.exists() {
        let global = parse_file(path)?;
        cfg = merge_global(cfg, global);
        check_protocols(path, &cfg)?;
    }
    Ok(cfg)
}

/// `cfg` with the project file at `path` merged over it, refused when the
/// merged view has a provider with no resolvable protocol.
fn overlay_project(cfg: &Config, path: &Path) -> Result<Config, ConfigError> {
    ProjectFile::read(path)?.over(cfg)
}

/// Load and merge config files. Resolution order:
/// 1. ~/.lulu/config.yaml (global)
/// 2. Nearest .lulu/config.yaml walking up from cwd (project)
/// 3. The selected profile's project-instruction files are handled by
///    `capability-workspace-context`; no project-level `SYSTEM_*` files are loaded.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn load_config() -> Config {
    match read_layered_config(true) {
        Ok(loaded) => loaded.merged,
        Err(e) => {
            tracing::error!(
                error = %e,
                "failed to parse config; ignoring invalid file(s) for this run"
            );
            load_config_lossy()
        }
    }
}

/// Load and merge config files, returning an error instead of ignoring an
/// invalid global or project YAML document. Use this for live reloads, where
/// retaining the current in-memory config is safer than replacing it with a
/// default config after a transient parse failure. See
/// [`try_load_global_config`] for what strictness does — and does not — cover.
pub fn try_load_config() -> Result<Config, ConfigError> {
    read_layered_config(true).map(|loaded| loaded.merged)
}

/// Both views a live reload needs — the merged runtime config and the
/// global-only doc — from ONE strict pass over the config files.
#[derive(Debug)]
pub struct LoadedConfig {
    /// Global ⊕ project config: what the agent runs on.
    pub merged: Config,
    /// The user-global doc alone: the only thing runtime saves may persist.
    pub global: Config,
}

/// Strict variant of [`load_config`] that also returns the global-only doc.
/// Live reload needs both views; deriving them from one pass keeps them
/// consistent (two separate loads could straddle a concurrent file write and
/// disagree about which snapshot they saw).
pub fn try_load_config_pair() -> Result<LoadedConfig, ConfigError> {
    read_layered_config(true)
}

fn load_config_lossy() -> Config {
    // In non-strict mode the global read is lossy and the project-parse error
    // arm logs-and-continues, so `read_layered_config(false)` has no remaining
    // `Err` path; the fallback is defensive only.
    read_layered_config(false).map_or_else(|_| Config::default(), |loaded| loaded.merged)
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn read_layered_config(strict: bool) -> Result<LoadedConfig, ConfigError> {
    // Start from the global doc (a typo there is logged, not silently dropped —
    // see `load_global_config`), then overlay the project config.
    let global = if strict {
        try_load_global_config()?
    } else {
        load_global_config()
    };
    let mut cfg = global.clone();

    let cwd = std::env::current_dir().unwrap_or_default();
    if let Some(path) = find_project_config(&cwd) {
        match overlay_project(&cfg, &path) {
            Ok(merged) => cfg = merged,
            Err(e) if strict => return Err(e),
            Err(e) => {
                tracing::error!(
                    path = %path.display(),
                    error = %e,
                    "failed to parse project config; ignoring it for this run"
                );
            }
        }
    }

    Ok(LoadedConfig {
        merged: cfg,
        global,
    })
}

/// Read the config file at `path` as the loader does (its own fields only: no
/// project overlay, no keyring), for tools and tests that work on a file of
/// their own.
pub fn read_config_file(path: &Path) -> Result<Config, ConfigError> {
    parse_file(path)
}

/// The config the loader builds from the user-global file `global` (a missing
/// one is the defaults) and, when given, a project's file: what
/// [`load_config`] does with the files it finds, for a host or a test with files of
/// its own. Neither the environment nor the working directory is read.
pub fn load_config_files(global: &Path, project: Option<&Path>) -> Result<Config, ConfigError> {
    let base = read_global(global)?;
    match project {
        Some(path) => overlay_project(&base, path),
        None => Ok(base),
    }
}

/// `merge` for a project overlay, for tests in other modules.
#[cfg(test)]
pub(crate) fn merge_for_tests(base_cfg: Config, overlay_cfg: Config) -> Config {
    merge(base_cfg, overlay_cfg)
}

/// `parse_file` for tests in other modules.
#[cfg(test)]
pub(crate) fn parse_file_for_tests(path: &Path) -> Config {
    parse_file(path).expect("a parseable config")
}

/// Remove a config file a test saved, and the lock file its saves left beside it.
#[cfg(test)]
pub(crate) fn remove_config_for_tests(path: impl AsRef<Path>) {
    std::fs::remove_file(lock_path(path.as_ref())).ok();
    std::fs::remove_file(path).ok();
}

/// A unique temp path, for tests in other modules.
#[cfg(test)]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn unique_path_for_tests() -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    std::env::temp_dir().join(format!("lulu-keys-{}-{nanos}-{n}.yaml", std::process::id()))
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod writer_tests;
