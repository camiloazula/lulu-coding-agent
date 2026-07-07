use crate::schema::Config;
use std::path::{Path, PathBuf};
use thiserror::Error;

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
        "{}: refusing a config write that would remove every configured provider \
         (it would drop the stored API keys); edit the file directly if this is intentional",
        path.display()
    )]
    ProviderWipe { path: PathBuf },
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

/// Find nearest .lulu/config.yaml by walking up from `start`.
pub(crate) fn find_project_config(start: &Path) -> Option<PathBuf> {
    let mut dir = start.to_path_buf();
    loop {
        let candidate = dir.join(".lulu").join("config.yaml");
        if candidate.exists() {
            return Some(candidate);
        }
        if !dir.pop() {
            break;
        }
    }
    None
}

fn parse_file(path: &Path) -> Result<Config, ConfigError> {
    let text = std::fs::read_to_string(path).map_err(|e| ConfigError::io(path, e))?;
    let cfg: Config = serde_yaml::from_str(&text).map_err(|e| ConfigError::yaml(path, e))?;
    Ok(cfg)
}

/// Append `text` as a new block to an optional instructions buffer,
/// seeding it when empty and inserting a blank-line separator when it
/// already holds content. No-op for empty `text` so missing files don't
/// leave stray separators.
fn append_instructions(dst: &mut Option<String>, text: &str) {
    if text.is_empty() {
        return;
    }
    match dst {
        Some(existing) => {
            existing.push_str("\n\n");
            existing.push_str(text);
        }
        None => *dst = Some(text.to_string()),
    }
}

fn merge(mut base: Config, overlay: Config) -> Config {
    // Scalars: overlay wins if set
    if overlay.model.is_some() {
        base.model = overlay.model;
    }
    if overlay.system_prompt.is_some() {
        base.system_prompt = overlay.system_prompt;
    }

    // Providers: deep-merge. Overlay scalars (api_key/base_url/constrain_tools)
    // win when set; per-model settings are merged per model name, so an overlay
    // that mentions one model doesn't drop the base's other models.
    for (name, ov) in overlay.providers {
        let entry = base.providers.entry(name).or_default();
        if ov.api_key.is_some() {
            entry.api_key = ov.api_key;
        }
        if ov.base_url.is_some() {
            entry.base_url = ov.base_url;
        }
        if ov.constrain_tools.is_some() {
            entry.constrain_tools = ov.constrain_tools;
        }
        if ov.extra_body.is_some() {
            entry.extra_body = ov.extra_body;
        }
        // Field-merge each model's settings so an overlay tweaking one knob
        // doesn't drop the base model's other knobs.
        for (model, settings) in ov.models {
            entry.models.entry(model).or_default().merge_from(settings);
        }
    }

    // Capabilities: deep-merge per entry. A shallow `insert` replaced the
    // whole `CapabilityEntry`, so an overlay that only restated `enabled`
    // (or one config key) wiped the base entry's other `configurations` —
    // e.g. losing the persisted permission `mode`. Take the overlay's
    // `enabled` and override individual config keys, but keep base keys the
    // overlay didn't mention (M13).
    for (name, entry) in overlay.capabilities {
        if let Some(existing) = base.capabilities.get_mut(&name) {
            existing.enabled = entry.enabled;
            existing.configurations.extend(entry.configurations);
        } else {
            base.capabilities.insert(name, entry);
        }
    }

    // Instructions: concatenate
    if let Some(extra) = overlay.instructions {
        append_instructions(&mut base.instructions, &extra);
    }

    // `logger`/`telemetry`/`capabilities_active` sub-fields are `Option`, so
    // merge them by the same presence rule as every other field above:
    // `is_some()` on the overlay wins, `None` leaves the base untouched. This
    // means a project overlay that re-asserts a value *equal to a default* (e.g.
    // `telemetry.enabled: true` to override a global `false`, or
    // `logger.level: "info"` over a global `"debug"`) now overrides correctly —
    // the old "value == default ⇒ treat as unset" sentinel silently dropped
    // those. Per-sub-field so an overlay tweaking one knob doesn't wipe the
    // base's other knobs, and `save_user_config` never persists clobbered state.
    if overlay.logger.enabled.is_some() {
        base.logger.enabled = overlay.logger.enabled;
    }
    if overlay.logger.level.is_some() {
        base.logger.level = overlay.logger.level;
    }
    if overlay.telemetry.enabled.is_some() {
        base.telemetry.enabled = overlay.telemetry.enabled;
    }
    if overlay.telemetry.endpoint.is_some() {
        base.telemetry.endpoint = overlay.telemetry.endpoint;
    }
    if overlay.telemetry.experiment_id.is_some() {
        base.telemetry.experiment_id = overlay.telemetry.experiment_id;
    }
    if overlay.telemetry.capture_payloads.is_some() {
        base.telemetry.capture_payloads = overlay.telemetry.capture_payloads;
    }
    if overlay.capabilities_active.is_some() {
        base.capabilities_active = overlay.capabilities_active;
    }
    // Slot picks: overlay keys win, base keys preserved for absent slots.
    for (slot, name) in overlay.capability_slots {
        base.capability_slots.insert(slot, name);
    }
    base
}

/// Return the path of the user-global config file (~/.lulu/config.yaml),
/// creating the directory if it doesn't exist.
pub fn user_config_path() -> PathBuf {
    let path = std::env::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".lulu")
        .join("config.yaml");
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    path
}

/// Persist `cfg` to the user-global config file. Existing fields not
/// represented in `Config` will be lost — this is fine for our schema.
///
/// `cfg` is the *merged runtime* config — global ⊕ project ⊕ the `.md`
/// instruction/system-prompt files. Writing it verbatim would bake that
/// derived state into the global file: `instructions` (which [`load_config`]
/// appends `SYSTEM_INSTRUCTIONS.md` onto) would re-accrete on
/// every load — growing without bound — and a `SYSTEM_PROMPT.md` edit would
/// be permanently shadowed by the baked-in copy (CR4). So we persist only
/// the *global doc*: the on-disk global file is re-read and its own
/// `instructions`/`system_prompt` are kept, while the runtime settings the
/// user actually changed (model, providers, capabilities, …) overlay it.
/// `parse_file` parses just the YAML — it does NOT append the `.md` files —
/// so the disk values are exactly the global file's own fields.
///
/// Refuses to overwrite a config file that currently exists but fails to
/// parse: [`load_config`] falls back to defaults on a parse error, so a
/// blind save here would silently clobber the user's real config (API
/// keys, providers, model) with defaults. If the existing file is broken,
/// surface that rather than destroying it. Also refuses a write that would
/// remove every configured provider ([`ConfigError::ProviderWipe`]) — a
/// providers-empty document from a runtime writer means lost state, never
/// user intent.
pub fn save_user_config(cfg: &Config) -> Result<(), ConfigError> {
    save_config_to_path(&user_config_path(), cfg)
}

/// Path-explicit core of [`save_user_config`], split out so the
/// "persist only the global doc" behavior is testable without touching
/// the real `~/.lulu/config.yaml`.
pub fn save_config_to_path(path: &Path, cfg: &Config) -> Result<(), ConfigError> {
    let disk = if path.exists() {
        match parse_file(path) {
            Ok(disk) => disk,
            Err(e) => {
                tracing::error!(
                    path = %path.display(),
                    error = %e,
                    "refusing to overwrite unparseable config; fix or remove it first"
                );
                return Err(e);
            }
        }
    } else {
        Config::default()
    };

    // Fail-safe: no runtime save may take the file from "has providers" to
    // "no providers". Every legitimate writer starts from a config loaded off
    // this same file (boot materialization, `persist_config`'s global clone),
    // so a providers-empty document here means the caller lost state — the
    // 2026-07-03 incident was a stray writer flushing a default-constructed
    // config over the user's keys. Deliberately removing the last provider is
    // still possible by editing the file directly.
    if !disk.providers.is_empty() && cfg.providers.is_empty() {
        tracing::error!(
            path = %path.display(),
            "refusing config write that would remove every configured provider"
        );
        return Err(ConfigError::ProviderWipe {
            path: path.to_path_buf(),
        });
    }

    // Keep the global file's own derived text; never persist the merged /
    // `.md`-sourced values that `cfg` carries at runtime.
    let mut out = cfg.clone();
    out.instructions = disk.instructions;
    out.system_prompt = disk.system_prompt;

    let yaml = serde_yaml::to_string(&out).map_err(|e| ConfigError::yaml(path, e))?;
    let tmp = unique_save_tmp_path(path);
    // The config can hold provider API keys, so create the temp file owner-only
    // (0600) at creation rather than at the umask default and chmod-ing after:
    // there is never a window where it is world-readable, and no silently
    // dropped chmod error can leave the published file exposed.
    write_private(&tmp, yaml.as_bytes()).map_err(|e| ConfigError::io(path, e))?;
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(ConfigError::io(path, e));
    }
    Ok(())
}

/// Write `bytes` to a fresh file at `path`, created owner-only (`0600`) on Unix
/// so a config carrying provider API keys is never — even briefly — readable by
/// other users. `create_new` guarantees a brand-new file (the temp path is
/// unique per write), so the mode is applied atomically at creation instead of
/// via a follow-up chmod that could fail and be missed. On non-Unix platforms
/// the permission model differs, so this is a plain create-and-write.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?
    };
    #[cfg(not(unix))]
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)
}

/// A per-write-unique temp sibling of `path`, in the same directory so the
/// publish `rename` stays atomic. The pid+nanos+seq suffix keeps concurrent
/// saves from sharing one staging file.
fn unique_save_tmp_path(path: &Path) -> PathBuf {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    path.with_extension(format!("yaml.{pid}-{nanos}-{seq}.tmp"))
}

/// Load ONLY the user-global config file (`~/.lulu/config.yaml`) merged onto
/// defaults — no project overlay, no `.md` files. This is what boot-time
/// materialization edits and writes back, so project-local provider keys /
/// capability picks never leak into the global file (the merged runtime view
/// from [`load_config`] must NOT be persisted to the global doc).
#[must_use]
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
    let mut cfg = Config::default();
    let home_cfg = std::env::home_dir().map(|h| h.join(".lulu").join("config.yaml"));
    if let Some(path) = home_cfg.filter(|p| p.exists()) {
        let global = parse_file(&path)?;
        cfg = merge(cfg, global);
    }
    Ok(cfg)
}

/// Load and merge config files. Resolution order:
/// 1. ~/.lulu/config.yaml (global)
/// 2. Nearest .lulu/config.yaml walking up from cwd (project)
/// 3. `./SYSTEM_INSTRUCTIONS.md` then `~/.lulu/SYSTEM_INSTRUCTIONS.md` appended to instructions
/// 4. `./SYSTEM_PROMPT.md` then `~/.lulu/SYSTEM_PROMPT.md` -> `system_prompt` override
pub fn load_config() -> Config {
    match load_config_inner(true) {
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
    load_config_inner(true).map(|loaded| loaded.merged)
}

/// Both views a live reload needs — the merged runtime config and the
/// global-only doc — from ONE strict pass over the config files.
pub struct LoadedConfig {
    /// Global ⊕ project ⊕ `.md` instruction/prompt files: what the engine runs on.
    pub merged: Config,
    /// The user-global doc alone: the only thing runtime saves may persist.
    pub global: Config,
}

/// Strict variant of [`load_config`] that also returns the global-only doc.
/// Live reload needs both views; deriving them from one pass keeps them
/// consistent (two separate loads could straddle a concurrent file write and
/// disagree about which snapshot they saw).
pub fn try_load_config_pair() -> Result<LoadedConfig, ConfigError> {
    load_config_inner(true)
}

fn load_config_lossy() -> Config {
    // In non-strict mode the global read is lossy and the project-parse error
    // arm logs-and-continues, so `load_config_inner(false)` has no remaining
    // `Err` path; the fallback is defensive only.
    load_config_inner(false).map_or_else(|_| Config::default(), |loaded| loaded.merged)
}

fn load_config_inner(strict: bool) -> Result<LoadedConfig, ConfigError> {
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
        match parse_file(&path) {
            Ok(project) => cfg = merge(cfg, project),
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

    // Instruction override files — project (cwd) then global (~/.lulu),
    // both appended. Named to match the embedded `SYSTEM_INSTRUCTIONS.md`
    // default so dropping one in replaces that default via
    // `effective_system_prompt`'s `unwrap_or`.
    let mut instruction_files = vec![cwd.join("SYSTEM_INSTRUCTIONS.md")];
    if let Some(p) = std::env::home_dir().map(|h| h.join(".lulu").join("SYSTEM_INSTRUCTIONS.md")) {
        instruction_files.push(p);
    }
    for p in instruction_files {
        if p.exists() {
            if let Ok(text) = std::fs::read_to_string(&p) {
                append_instructions(&mut cfg.instructions, &text);
            }
        }
    }

    // System-prompt override files — project (cwd) wins over global
    // (~/.lulu); both lose to an explicit `system_prompt:` in a config.yaml.
    if cfg.system_prompt.is_none() {
        let project = cwd.join("SYSTEM_PROMPT.md");
        if project.exists() {
            cfg.system_prompt = std::fs::read_to_string(&project).ok();
        }
    }
    if cfg.system_prompt.is_none() {
        if let Some(p) = std::env::home_dir().map(|h| h.join(".lulu").join("SYSTEM_PROMPT.md")) {
            if p.exists() {
                cfg.system_prompt = std::fs::read_to_string(p).ok();
            }
        }
    }

    Ok(LoadedConfig {
        merged: cfg,
        global,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use secrecy::ExposeSecret;

    #[test]
    fn unset_thinking_resolves_to_default() {
        // No thinking capability config → the default per-provider effort.
        assert_eq!(Config::default().thinking_effort("anthropic"), "low");
        assert_eq!(Config::default().thinking_effort("openai"), "low");
    }

    #[test]
    fn overlay_merges_per_model_settings_under_provider() {
        // Base configures one model; overlay adds another model + a credential.
        // Both models must survive and the overlay's scalar wins.
        let mut base = Config::default();
        base.set_model_settings(
            "openai:a",
            model::ModelSettings {
                max_tokens: Some(100),
                ..Default::default()
            },
        );
        let mut overlay = Config::default();
        overlay
            .providers
            .entry("openai".into())
            .or_default()
            .api_key = Some("k".into());
        overlay.set_model_settings(
            "openai:b",
            model::ModelSettings {
                temperature: Some(0.5),
                ..Default::default()
            },
        );
        let merged = merge(base, overlay);
        assert_eq!(
            merged.model_settings("openai:a").max_tokens,
            Some(100),
            "base model kept"
        );
        assert_eq!(
            merged.model_settings("openai:b").temperature,
            Some(0.5),
            "overlay model added"
        );
        let key = merged.api_key("openai").expect("overlay credential wins");
        assert_eq!(key.expose_secret(), "k");
    }

    #[test]
    fn overlay_field_merges_same_model_settings() {
        // Both configs touch the SAME provider:model with different field
        // subsets — the overlay's set field wins, the base's other fields stay.
        let mut base = Config::default();
        base.set_model_settings(
            "openai:a",
            model::ModelSettings {
                temperature: Some(0.5),
                max_tokens: Some(100),
                ..Default::default()
            },
        );
        let mut overlay = Config::default();
        overlay.set_model_settings(
            "openai:a",
            model::ModelSettings {
                top_p: Some(0.9),
                ..Default::default()
            },
        );
        let merged = merge(base, overlay);
        let s = merged.model_settings("openai:a");
        assert_eq!(s.top_p, Some(0.9), "overlay field applied");
        assert_eq!(s.temperature, Some(0.5), "base temperature preserved");
        assert_eq!(s.max_tokens, Some(100), "base max_tokens preserved");
    }

    #[test]
    fn overlay_thinking_capability_config_merges() {
        // Per-provider effort lives in the capability slot; an overlay setting
        // one provider must not wipe the base's other provider (deep merge).
        let mut base = Config::default();
        base.set_thinking_effort("anthropic", "high");
        let mut overlay = Config::default();
        overlay.set_thinking_effort("openai", "xhigh");
        let merged = merge(base, overlay);
        assert_eq!(
            merged.thinking_effort("anthropic"),
            "high",
            "base anthropic effort preserved"
        );
        assert_eq!(
            merged.thinking_effort("openai"),
            "xhigh",
            "overlay openai effort applied"
        );
    }

    #[test]
    fn partial_telemetry_overlay_preserves_other_global_fields() {
        // Regression: a project overlay that sets ONE telemetry sub-field must
        // not wipe the global values for the others. Before the per-sub-field
        // merge, `base.telemetry = overlay.telemetry` clobbered all of them.
        let base = Config {
            telemetry: crate::schema::TelemetrySettings {
                enabled: Some(true),
                endpoint: Some("https://otlp.example".into()),
                experiment_id: Some("exp-42".into()),
                capture_payloads: Some(false),
            },
            logger: crate::schema::LoggerSettings {
                enabled: Some(true),
                level: Some("debug".into()),
            },
            ..Default::default()
        };
        // Overlay only flips capture_payloads; everything else is left unset.
        let overlay = Config {
            telemetry: crate::schema::TelemetrySettings {
                capture_payloads: Some(true),
                ..Default::default()
            },
            ..Default::default()
        };
        let merged = merge(base, overlay);
        // The one explicitly-set field is taken from the overlay...
        assert!(merged.telemetry.capture_payloads());
        // ...and the rest of the global config survives.
        assert_eq!(merged.telemetry.endpoint(), "https://otlp.example");
        assert_eq!(merged.telemetry.experiment_id(), "exp-42");
        assert_eq!(merged.logger.level(), "debug");
    }

    #[test]
    fn reasserted_default_value_overrides_other_layer() {
        // config-2 headline: a project overlay that re-asserts a value EQUAL to
        // the field default but DIFFERENT from the other layer must override.
        // The old "value == default ⇒ unset" sentinel silently dropped these.

        // telemetry.enabled defaults to true; global says false, project
        // re-asserts the default `true` to turn it back on.
        let base = Config {
            telemetry: crate::schema::TelemetrySettings {
                enabled: Some(false),
                ..Default::default()
            },
            ..Default::default()
        };
        let overlay = Config {
            telemetry: crate::schema::TelemetrySettings {
                enabled: Some(true), // == the default, but an explicit override
                ..Default::default()
            },
            ..Default::default()
        };
        let merged = merge(base, overlay);
        assert!(
            merged.telemetry.enabled(),
            "project re-asserting the default `true` must override the global `false`"
        );

        // logger.level defaults to "info"; global says "debug", project
        // re-asserts the default "info".
        let base = Config {
            logger: crate::schema::LoggerSettings {
                level: Some("debug".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let overlay = Config {
            logger: crate::schema::LoggerSettings {
                level: Some("info".into()), // == the default, still an override
                ..Default::default()
            },
            ..Default::default()
        };
        let merged = merge(base, overlay);
        assert_eq!(
            merged.logger.level(),
            "info",
            "project re-asserting the default level must override the global"
        );
    }

    #[test]
    fn capabilities_active_false_survives_overlay_that_omits_it() {
        // Regression: a global `capabilities_active: false` must not be reset
        // by a project config that simply omits the field (overlay `None`).
        let base = Config {
            capabilities_active: Some(false),
            ..Default::default()
        };
        // Default overlay == field omitted == `None`.
        let merged = merge(base, Config::default());
        assert!(
            !merged.capabilities_active(),
            "omitted overlay must not re-enable a disabled global"
        );

        // But an overlay that explicitly sets `false` still turns it off.
        let merged = merge(Config::default(), {
            Config {
                capabilities_active: Some(false),
                ..Default::default()
            }
        });
        assert!(!merged.capabilities_active());
    }

    #[test]
    fn overlay_capability_preserves_base_configurations() {
        let mut base = Config::default();
        base.set_permission_mode("plan");
        // Overlay restates the same capability but only flips `enabled`,
        // omitting `configurations` entirely.
        let mut overlay = Config::default();
        overlay.capabilities.insert(
            "permission".into(),
            crate::schema::CapabilityEntry {
                enabled: false,
                configurations: std::collections::HashMap::new(),
            },
        );
        let merged = merge(base, overlay);
        let entry = merged.capabilities.get("permission").expect("entry kept");
        // Overlay's `enabled` wins...
        assert!(!entry.enabled);
        // ...but the base's persisted `mode` survives the deep-merge.
        assert_eq!(merged.permission_mode().as_deref(), Some("plan"));
    }

    /// A unique temp path per call so parallel tests don't collide. The
    /// config crate has no `tempfile` dep, so this hand-rolls one.
    fn unique_tmp_path() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static CTR: AtomicU64 = AtomicU64::new(0);
        let n = CTR.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        std::env::temp_dir().join(format!("lulu-cfg-{pid}-{nanos}-{n}.yaml"))
    }

    /// CR4: `.md`-derived text carried by the merged runtime config must NOT
    /// be baked into the persisted global file — only the global doc's own
    /// fields survive, while runtime settings (model) still persist.
    #[test]
    fn save_does_not_bake_derived_text_into_global() {
        let path = unique_tmp_path();
        std::fs::write(&path, "model: anthropic:m\ninstructions: GLOBAL_OWN\n").unwrap();

        // Merged runtime view: the global doc + appended SYSTEM_INSTRUCTIONS.md
        // text + a SYSTEM_PROMPT.md prompt + a freshly picked model.
        let mut merged: Config =
            serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        append_instructions(&mut merged.instructions, "LULU_MD_APPENDED");
        merged.system_prompt = Some("FROM_SYSTEM_PROMPT_MD".into());
        merged.model = Some("anthropic:newmodel".into());

        save_config_to_path(&path, &merged).unwrap();

        let reloaded: Config =
            serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(reloaded.model.as_deref(), Some("anthropic:newmodel"));
        assert_eq!(reloaded.instructions.as_deref(), Some("GLOBAL_OWN"));
        assert!(reloaded.system_prompt.is_none());

        let raw = std::fs::read_to_string(&path).unwrap();
        assert!(
            !raw.contains("LULU_MD_APPENDED"),
            "appended .md instructions leaked"
        );
        assert!(
            !raw.contains("FROM_SYSTEM_PROMPT_MD"),
            "SYSTEM_PROMPT.md leaked"
        );

        std::fs::remove_file(&path).ok();
    }

    /// A saved config can carry provider API keys, so the on-disk file must be
    /// owner-only (`0600`) — never world- or group-readable at the umask
    /// default. The temp file is created with the mode, so this holds even
    /// though no explicit chmod runs after the write.
    #[cfg(unix)]
    #[test]
    fn saved_config_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;

        let path = unique_tmp_path();
        let cfg = Config {
            model: Some("anthropic:m".into()),
            ..Config::default()
        };

        save_config_to_path(&path, &cfg).unwrap();

        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(
            mode & 0o777,
            0o600,
            "config file must be owner-only, got {:o}",
            mode & 0o777
        );

        std::fs::remove_file(&path).ok();
    }

    /// CR4 headline: `instructions` must stay bounded across repeated
    /// save→reload cycles. Pre-fix, each cycle re-appended the `.md` block
    /// and wrote the sum back, so the file grew every launch.
    #[test]
    fn repeated_saves_do_not_grow_instructions() {
        let path = unique_tmp_path();
        std::fs::write(&path, "model: anthropic:m\n").unwrap();
        let appended = "LULU_MD_BLOCK_THAT_WOULD_ACCRETE";

        let mut prev_len = None;
        for _ in 0..3 {
            let mut merged: Config =
                serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            append_instructions(&mut merged.instructions, appended);
            save_config_to_path(&path, &merged).unwrap();

            let raw = std::fs::read_to_string(&path).unwrap();
            assert_eq!(
                raw.matches(appended).count(),
                0,
                "derived text written to global"
            );
            let len = raw.len();
            if let Some(p) = prev_len {
                assert_eq!(p, len, "global config grew across saves");
            }
            prev_len = Some(len);
        }
        std::fs::remove_file(&path).ok();
    }

    /// Strictness boundary of the live-reload loaders: unreadable and invalid
    /// files error (with the offending path in the message so the user can
    /// tell global from project config) — but an EMPTY file parses fine,
    /// because every `Config` field is optional. The semantic provider guards
    /// (below and in the reload path) exist precisely because parse-strictness
    /// alone cannot catch a valid-but-gutted snapshot.
    #[test]
    fn parse_file_strictness_boundary() {
        // Missing file → Io error naming the path.
        let missing = unique_tmp_path();
        let err = parse_file(&missing).expect_err("missing file must error");
        assert!(matches!(err, ConfigError::Io { .. }));
        assert!(
            err.to_string().contains(&missing.display().to_string()),
            "error must name the offending file: {err}"
        );

        // Invalid YAML → Yaml error naming the path.
        let invalid = unique_tmp_path();
        std::fs::write(&invalid, "providers: [not-a-map\n").unwrap();
        let err = parse_file(&invalid).expect_err("invalid yaml must error");
        assert!(matches!(err, ConfigError::Yaml { .. }));
        assert!(err.to_string().contains(&invalid.display().to_string()));
        std::fs::remove_file(&invalid).ok();

        // Empty file → parses to the all-defaults config (providers empty).
        let empty = unique_tmp_path();
        std::fs::write(&empty, "").unwrap();
        let cfg = parse_file(&empty).expect("empty file parses");
        assert!(cfg.providers.is_empty());
        assert!(cfg.model.is_none());
        std::fs::remove_file(&empty).ok();
    }

    /// The writer backstop for the 2026-07-03 incident: a save that would
    /// take the on-disk file from "has providers" to "no providers" is
    /// refused, because every legitimate writer starts from a config loaded
    /// off this same file.
    #[test]
    fn save_refuses_to_wipe_configured_providers() {
        let path = unique_tmp_path();
        std::fs::write(
            &path,
            "model: openai:gpt\nproviders:\n  openai:\n    api_key: fixture-provider-key\n",
        )
        .unwrap();

        // A default-constructed config (the incident shape) must be refused...
        let gutted = Config {
            model: Some("openai:new".into()),
            ..Config::default()
        };
        let err = save_config_to_path(&path, &gutted).expect_err("wipe must be refused");
        assert!(matches!(err, ConfigError::ProviderWipe { .. }));

        // ...and the on-disk keys must be untouched.
        let survived = std::fs::read_to_string(&path).unwrap();
        assert!(
            survived.contains("fixture-provider-key"),
            "keys must survive"
        );

        // A save that keeps providers still goes through.
        let mut keeps: Config = serde_yaml::from_str(&survived).unwrap();
        keeps.model = Some("openai:other".into());
        save_config_to_path(&path, &keeps).expect("provider-keeping save is fine");

        std::fs::remove_file(&path).ok();
    }

    /// Providers-empty saves stay allowed while the file is also
    /// providers-empty (first boot, fresh installs) — the guard only trips on
    /// the has-providers → none transition.
    #[test]
    fn save_with_no_providers_is_fine_when_disk_has_none() {
        let path = unique_tmp_path();
        let cfg = Config {
            model: Some("openai:gpt".into()),
            ..Config::default()
        };
        // File absent…
        save_config_to_path(&path, &cfg).expect("fresh save");
        // …and present-but-providerless.
        save_config_to_path(&path, &cfg).expect("re-save over providerless file");
        std::fs::remove_file(&path).ok();
    }

    /// The user's OWN global `instructions:` / `system_prompt:` must survive
    /// a save — we keep the on-disk doc's values rather than dropping them.
    #[test]
    fn save_preserves_global_own_instructions_and_prompt() {
        let path = unique_tmp_path();
        std::fs::write(
            &path,
            "model: anthropic:m\ninstructions: KEEP_ME\nsystem_prompt: KEEP_PROMPT\n",
        )
        .unwrap();

        let mut merged: Config =
            serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        append_instructions(&mut merged.instructions, "APPENDED");
        merged.system_prompt = Some("KEEP_PROMPT\n\nAPPENDED_PROMPT".into());
        merged.model = Some("anthropic:x".into());
        save_config_to_path(&path, &merged).unwrap();

        let reloaded: Config =
            serde_yaml::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(reloaded.instructions.as_deref(), Some("KEEP_ME"));
        assert_eq!(reloaded.system_prompt.as_deref(), Some("KEEP_PROMPT"));
        assert_eq!(reloaded.model.as_deref(), Some("anthropic:x"));
        std::fs::remove_file(&path).ok();
    }
}
