//! The global file saved by two processes: what a stale writer keeps of the
//! other's changes (see `save_config_to_path`, "Another process's writes").
//! Each "process" is a document loaded from the same file at its own time.

use super::writer::{lock_path, save_reading, save_waiting_for_the_lock};
use super::*;
use crate::schema::{ProviderConfig, SessionChanges};
use model::ProviderName;
use secrecy::SecretString;
use std::path::{Path, PathBuf};
use std::time::Duration;

mod binding;
mod marks;
mod stale_writers;
mod two_processes;

/// A directory of its own (the lock file lands beside the config file).
struct Home(PathBuf);

impl Home {
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static CTR: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "lulu-writer-{}-{nanos}-{}",
            std::process::id(),
            CTR.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self) -> PathBuf {
        self.0.join("config.yaml")
    }

    /// A process starting now: the file as it is.
    fn load(&self) -> Config {
        parse_file(&self.file()).unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// A save by a live process: the document takes what the writer wrote, as the
/// clients do after each save, which ends the claims the save acted on.
fn persist(home: &Home, doc: &mut Config) {
    let settled = save_config_to_path_settling(&home.file(), doc, Removal::NONE).unwrap();
    doc.settle(&settled);
}

fn named(name: &str) -> ProviderName {
    ProviderName::new(name).unwrap()
}

fn key() -> SecretString {
    SecretString::from("sk-test".to_string())
}

fn section_at(port: u16) -> ProviderConfig {
    ProviderConfig {
        protocol: Some(model::BackendProtocol::OpenAi),
        base_url: Some(format!("http://localhost:{port}/v1")),
        ..ProviderConfig::default()
    }
}

fn section() -> ProviderConfig {
    section_at(1)
}

/// A file with `Groq` (no key yet) and a model.
fn seeded() -> Home {
    let home = Home::new();
    let mut cfg = Config {
        model: Some("Groq:m".parse().unwrap()),
        ..Config::default()
    };
    cfg.providers.insert(named("Groq"), section());
    persist(&home, &mut cfg);
    home
}

/// A file with `Y` at `:2`, no key.
fn seeded_with_y() -> Home {
    let home = seeded();
    let mut cfg = home.load();
    cfg.add_provider(named("Y"), section_at(2));
    persist(&home, &mut cfg);
    home
}

/// Another process points `Y` somewhere else and enters a key for that address.
fn move_y_with_a_key(home: &Home, port: u16) {
    let mut other = home.load();
    other.claim_key_mark(&named("Y"));
    other.provider_mut(&named("Y")).base_url = Some(format!("http://localhost:{port}/v1"));
    other.apply_key_change(&named("Y"), Some(key()));
    persist(home, &mut other);
}

/// Sets the modification time of `path` to `secs` after the epoch.
fn stamp(path: &PathBuf, secs: u64) -> std::time::SystemTime {
    let time = std::time::UNIX_EPOCH + Duration::from_secs(secs);
    std::fs::File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(time)
        .unwrap();
    time
}

fn stamp_of(path: &Path) -> Option<crate::FileStamp> {
    crate::FileStamp::of_path(path)
}
