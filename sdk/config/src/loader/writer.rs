use crate::schema::Config;
use std::path::Path;

use super::{check_protocols, parse_file, ConfigError};

/// Path-explicit core used by [`crate::save_user_config`], split out so the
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
    // so a providers-empty document here means the caller lost state - the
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

    // Same fail-safe for the model selection, and for the same reason: nothing
    // in the runtime legitimately clears it. A save that would take the file
    // from "has a model" to "none" means the caller is holding a config that
    // failed to load, and the loss is IRREVERSIBLE — the next boot has no
    // selection to recover. Removing it deliberately still works by editing the
    // file. (`model` is `skip_serializing_if`, so an unset one is omitted rather
    // than written as `model: null`.)
    if disk.model.is_some() && cfg.model.is_none() {
        tracing::error!(
            path = %path.display(),
            "refusing config write that would clear the configured model"
        );
        return Err(ConfigError::ModelWipe {
            path: path.to_path_buf(),
        });
    }

    // Keep the global file's own prompt text; never persist prompt overrides
    // that arrived through a merged runtime view.
    let mut out = cfg.clone();
    out.instructions.clone_from(&disk.instructions);
    out.system_prompt.clone_from(&disk.system_prompt);

    // A file that would not load back is never written.
    check_protocols(path, &out)?;

    // A config cannot hold a key, so serializing `out` writes none. But a
    // plaintext key the file ALREADY holds and that has not been moved into the
    // keyring (the migration failed or has not run) must not vanish with an
    // unrelated save: it is carried forward, exactly as it was, until the
    // migration verifies it in the keyring and drops it. This is the one place
    // a key is written, and only one the file already had.
    let mut doc = serde_yaml::to_value(&out).map_err(|e| ConfigError::yaml(path, e))?;
    carry_forward_legacy_keys(&mut doc, &disk, &out);
    let yaml = serde_yaml::to_string(&doc).map_err(|e| ConfigError::yaml(path, e))?;
    secure_storage::write_private_atomic(path, yaml.as_bytes())
        .map_err(|error| ConfigError::io(path, error))
}

/// Put back, under `providers.<name>.api_key`, the plaintext key `disk` holds
/// for each provider still in `out` that has not been migrated to the keyring.
fn carry_forward_legacy_keys(doc: &mut serde_yaml::Value, disk: &Config, out: &Config) {
    use secrecy::ExposeSecret;
    let Some(providers) = doc
        .get_mut("providers")
        .and_then(serde_yaml::Value::as_mapping_mut)
    else {
        return;
    };
    for (name, section) in &disk.providers {
        let Some(key) = section.legacy_key() else {
            continue;
        };
        // Migrated means the keyring holds it AND the section no longer carries
        // the old field: a section with both (a hand-rotated key beside a stale
        // mark) has not been verified, so its key stays.
        let migrated = out
            .providers
            .get(name)
            .is_some_and(|section| section.has_keyring_secret && !section.has_legacy_api_key());
        if migrated {
            continue;
        }
        // A provider the save removed takes its key with it.
        let Some(entry) = providers
            .get_mut(name.as_str())
            .and_then(serde_yaml::Value::as_mapping_mut)
        else {
            continue;
        };
        entry.insert(
            serde_yaml::Value::String("api_key".to_string()),
            serde_yaml::Value::String(key.expose_secret().to_string()),
        );
    }
}
