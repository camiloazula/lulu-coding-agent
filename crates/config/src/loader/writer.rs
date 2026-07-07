use crate::schema::Config;
use std::path::{Path, PathBuf};

use super::{parse_file, ConfigError};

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
/// so a config carrying provider API keys is never - even briefly - readable by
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
