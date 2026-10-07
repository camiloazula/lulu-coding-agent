//! Serialized writer for the user-global config file.
//!
//! The TUI can emit several settings changes in a burst. This worker is the
//! single disk path for runtime saves: it preserves order, coalesces bursts to
//! the latest cumulative global document, and flushes on shutdown/drop.

use std::{
    path::{Path, PathBuf},
    sync::{mpsc, Arc},
    thread,
    time::Duration,
};

use agent::config::Removal;
use agent::credentials::{CredentialStore, MemoryStore};
use agent::Config;

const WRITER_RESPONSE_TIMEOUT: Duration = Duration::from_secs(2);

enum Cmd {
    Save(Box<Config>, Removal),
    Flush(mpsc::Sender<Result<(), String>>),
    Shutdown(mpsc::Sender<Result<(), String>>),
}

pub(crate) struct ConfigWriter {
    tx: mpsc::Sender<Cmd>,
    handle: Option<thread::JoinHandle<()>>,
    /// Where provider keys are kept: a key is config the YAML cannot hold, so
    /// the handle that persists config also reaches the keyring.
    credentials: Arc<dyn CredentialStore>,
}

impl ConfigWriter {
    /// The production writer for `~/.lulu/config.yaml`. Compiled out of test
    /// builds entirely so no unit test can even *name* a writer aimed at the
    /// real user config (see `test_sink` for why).
    #[cfg(not(test))]
    pub(crate) fn user() -> Self {
        Self::new(agent::config::user_config_path())
    }

    /// A writer aimed at a unique throwaway path. `App::new` installs this
    /// under `#[cfg(test)]` so no unit test can ever address the real
    /// `~/.lulu/config.yaml`: a test `App`'s drop-flush once wrote its
    /// fixture model + empty providers over a live user config, which the
    /// running instance then hot-reloaded (2026-07-03 incident). Tests that
    /// assert on written output replace it via `ConfigWriter::new(path)`.
    #[cfg(test)]
    pub(crate) fn test_sink() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static CTR: AtomicU64 = AtomicU64::new(0);
        let n = CTR.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        Self::new(std::env::temp_dir().join(format!("lulu-test-sink-{pid}-{nanos}-{n}.yaml")))
    }

    pub(crate) fn new(path: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        let handle = thread::spawn(move || worker_loop(path, rx));
        Self {
            tx,
            handle: Some(handle),
            credentials: Self::placeholder_credentials(),
        }
    }

    /// The store a writer has until the process hands it the real one
    /// (`set_credentials`, from `runtime::run`). A test keeps its keys in
    /// memory, so it never reaches the OS keyring; the production default is
    /// an UNAVAILABLE store, so a writer that was never given the keyring
    /// fails loudly ("no OS keyring is available") instead of quietly keeping a
    /// typed key in memory while the file records that it is in the keyring.
    fn placeholder_credentials() -> Arc<dyn CredentialStore> {
        #[cfg(test)]
        {
            Arc::new(MemoryStore::new())
        }
        #[cfg(not(test))]
        {
            Arc::new(MemoryStore::unavailable())
        }
    }

    /// Where provider keys are kept.
    pub(crate) fn credentials(&self) -> &Arc<dyn CredentialStore> {
        &self.credentials
    }

    /// Keep provider keys in `store`.
    pub(crate) fn set_credentials(&mut self, store: Arc<dyn CredentialStore>) {
        self.credentials = store;
    }

    pub(crate) fn save(&self, cfg: Config) {
        let _ = self.tx.send(Cmd::Save(Box::new(cfg), Removal::NONE));
    }

    /// [`Self::save`] for a document the user asked to leave without its last
    /// provider or its model (deleting a provider): the write's fail-safes
    /// allow what `removal` says, and nothing else.
    pub(crate) fn save_removing(&self, cfg: Config, removal: Removal) {
        let _ = self.tx.send(Cmd::Save(Box::new(cfg), removal));
    }

    pub(crate) fn flush(&self) -> Result<(), String> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::Flush(tx))
            .map_err(|_| "config writer stopped".to_string())?;
        match rx.recv_timeout(WRITER_RESPONSE_TIMEOUT) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(format!(
                "config writer flush timed out after {}s",
                WRITER_RESPONSE_TIMEOUT.as_secs()
            )),
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                Err("config writer stopped before flushing".to_string())
            }
        }
    }
}

impl Drop for ConfigWriter {
    fn drop(&mut self) {
        let (tx, rx) = mpsc::channel();
        let _ = self.tx.send(Cmd::Shutdown(tx));
        match rx.recv_timeout(WRITER_RESPONSE_TIMEOUT) {
            Ok(_) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                if let Some(handle) = self.handle.take() {
                    let _ = handle.join();
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // Dropping a JoinHandle detaches the writer. A stuck
                // filesystem must not keep the terminal in raw mode or defeat
                // process-signal escalation indefinitely.
                tracing::warn!(
                    timeout_seconds = WRITER_RESPONSE_TIMEOUT.as_secs(),
                    "config writer did not stop before its deadline; detaching thread"
                );
                let _ = self.handle.take();
            }
        }
    }
}

fn worker_loop(path: PathBuf, rx: mpsc::Receiver<Cmd>) {
    // The latest document, and what the saves coalesced into it may remove.
    let mut pending: Option<(Config, Removal)> = None;
    let mut last_result: Result<(), String> = Ok(());

    loop {
        let cmd = if pending.is_some() {
            match rx.recv_timeout(Duration::from_millis(10)) {
                Ok(cmd) => Some(cmd),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if let Some((cfg, removal)) = pending.take() {
                        let _ = write_config(&path, &cfg, removal);
                    }
                    break;
                }
            }
        } else {
            match rx.recv() {
                Ok(cmd) => Some(cmd),
                Err(_) => break,
            }
        };

        match cmd {
            Some(Cmd::Save(cfg, removal)) => {
                // A later plain save must not lose an earlier removal's leave.
                let removal = pending
                    .as_ref()
                    .map_or(removal, |(_, kept)| kept.or(removal));
                pending = Some((*cfg, removal));
            }
            Some(Cmd::Flush(reply)) => {
                if let Some((cfg, removal)) = pending.take() {
                    last_result = write_config(&path, &cfg, removal);
                }
                let _ = reply.send(last_result.clone());
            }
            Some(Cmd::Shutdown(reply)) => {
                if let Some((cfg, removal)) = pending.take() {
                    last_result = write_config(&path, &cfg, removal);
                }
                let _ = reply.send(last_result);
                break;
            }
            None => {
                if let Some((cfg, removal)) = pending.take() {
                    last_result = write_config(&path, &cfg, removal);
                }
            }
        }
    }
}

fn write_config(path: &Path, cfg: &Config, removal: Removal) -> Result<(), String> {
    agent::config::save_config_to_path_removing(path, cfg, removal).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use capability_permission::PermissionConfigExt;

    fn unique_tmp_path() -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static CTR: AtomicU64 = AtomicU64::new(0);
        let n = CTR.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        std::env::temp_dir().join(format!("lulu-writer-{pid}-{nanos}-{n}.yaml"))
    }

    fn read_config(path: &Path) -> Config {
        serde_yaml::from_str(&std::fs::read_to_string(path).expect("read config"))
            .expect("parse config")
    }

    #[test]
    fn rapid_sequential_changes_land_as_latest_cumulative_doc() {
        let path = unique_tmp_path();
        let writer = ConfigWriter::new(path.clone());

        let first = Config {
            model: Some("anthropic:first".parse().unwrap()),
            ..Config::default()
        };
        writer.save(first.clone());

        let mut second = first;
        second.set_permission_mode("bypass");
        writer.save(second);
        writer.flush().expect("flush config writer");

        let saved = read_config(&path);
        assert_eq!(saved.model, Some("anthropic:first".parse().unwrap()));
        assert_eq!(saved.permission_mode().as_deref(), Some("bypass"));

        std::fs::remove_file(path).ok();
    }

    /// A removal's leave survives a plain save coalesced behind it: the user
    /// deleted the last provider, and the next change must not lose that.
    #[test]
    fn a_removals_leave_survives_the_saves_coalesced_behind_it() {
        let path = unique_tmp_path();
        let mut with_provider = Config {
            model: Some("Groq:m".parse().unwrap()),
            ..Config::default()
        };
        with_provider.providers.insert(
            agent::ProviderName::new("Groq").unwrap(),
            agent::config::schema::ProviderConfig {
                protocol: Some(agent::BackendProtocol::OpenAi),
                ..Default::default()
            },
        );
        let writer = ConfigWriter::new(path.clone());
        writer.save(with_provider);
        writer.flush().expect("the first write lands");

        let gone = Config::default();
        writer.save_removing(
            gone.clone(),
            Removal {
                every_provider: true,
                model: true,
            },
        );
        let mut later = gone;
        later.set_permission_mode("bypass");
        writer.save(later);
        writer
            .flush()
            .expect("an empty document passes after a removal");
        let saved = read_config(&path);
        assert!(saved.providers.is_empty() && saved.model.is_none());
        assert_eq!(saved.permission_mode().as_deref(), Some("bypass"));

        // A plain save on its own is still refused.
        let mut again = Config::default();
        again.providers.insert(
            agent::ProviderName::new("Groq").unwrap(),
            agent::config::schema::ProviderConfig {
                protocol: Some(agent::BackendProtocol::OpenAi),
                ..Default::default()
            },
        );
        writer.save(again);
        writer.flush().unwrap();
        writer.save(Config::default());
        assert!(
            writer.flush().is_err(),
            "a lost-state write is still refused"
        );
        std::fs::remove_file(path).ok();
    }

    /// The documented fate of an ignored `api_key:` line in the global file: the
    /// next save the user asks for (a model pick through the writer) writes the
    /// file from lulu's settings, and the line is gone.
    #[test]
    fn a_save_through_the_writer_drops_an_api_key_line_from_the_file() {
        let path = unique_tmp_path();
        let text = "providers:\n  Groq:\n    protocol: openai-compatible\n    api_key: sk-line\n\
                    model:\n  provider: Groq\n  id: first\n";
        std::fs::write(&path, text).unwrap();
        let writer = ConfigWriter::new(path.clone());
        let mut cfg = agent::config::read_config_file(&path).unwrap();
        cfg.model = Some("Groq:second".parse().unwrap());
        writer.save(cfg);
        writer.flush().expect("the save lands");

        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(
            !saved.contains("sk-line") && !saved.contains("api_key"),
            "{saved}"
        );
        assert!(
            saved.contains("second") && saved.contains("Groq"),
            "{saved}"
        );
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn pending_write_flushes_on_drop() {
        let path = unique_tmp_path();
        {
            let writer = ConfigWriter::new(path.clone());
            let cfg = Config {
                model: Some("openai:pending".parse().unwrap()),
                ..Config::default()
            };
            writer.save(cfg);
        }

        let saved = read_config(&path);
        assert_eq!(saved.model, Some("openai:pending".parse().unwrap()));

        std::fs::remove_file(path).ok();
    }
}
