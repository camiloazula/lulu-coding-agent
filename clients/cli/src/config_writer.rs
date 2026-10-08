//! Serialized writer for the user-global config file.
//!
//! The TUI can emit several settings changes in a burst. This worker is the
//! single disk path for runtime saves: it preserves order, coalesces bursts to
//! the latest cumulative global document, and flushes on shutdown/drop.

use std::{
    path::{Path, PathBuf},
    sync::{mpsc, Arc, Mutex},
    thread,
    time::{Duration, SystemTime},
};

use agent::config::schema::{SessionChanges, Settlement};
use agent::config::Removal;
use agent::credentials::{CredentialStore, MemoryStore};
use agent::Config;

const WRITER_RESPONSE_TIMEOUT: Duration = Duration::from_secs(2);

/// Why a flush did not succeed.
#[derive(Debug)]
pub(crate) enum FlushError {
    /// The write failed (or the worker is gone): nothing was saved.
    Failed(String),
    /// The worker did not answer in time: the write may still land.
    TimedOut(String),
}

impl std::fmt::Display for FlushError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Failed(why) | Self::TimedOut(why)) = self;
        f.write_str(why)
    }
}

/// What the worker leaves for the client after a write.
#[derive(Default)]
struct Settled {
    /// The marks the last write put on disk (taken once, by the live documents).
    marks: Mutex<Option<Settlement>>,
    /// What the writes since the client last looked did to the file's
    /// modification time (taken once, by the watcher's baseline).
    writes: Mutex<Option<Writes>>,
}

/// The saves of this writer since the client last took stock, against the
/// file's modification time: the external-edit watcher's baseline moves to
/// what they left only when nothing else wrote in between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Writes {
    /// The file's time when the first of them read it (`None`: no file).
    first_read: Option<SystemTime>,
    /// The file's time after the last of them.
    last_written: Option<SystemTime>,
    /// Another process wrote between two of them.
    interleaved: bool,
}

impl Writes {
    fn first(settlement: &Settlement) -> Self {
        Self {
            first_read: settlement.merged_over(),
            last_written: settlement.written(),
            interleaved: false,
        }
    }

    fn then(self, settlement: &Settlement) -> Self {
        Self {
            last_written: settlement.written(),
            interleaved: self.interleaved || settlement.merged_over() != self.last_written,
            ..self
        }
    }

    /// Whether these saves found the file as the client last saw it (`seen`),
    /// so that the file's time is theirs and no edit from outside went by. A
    /// client that has not seen the file yet has nothing to protect.
    pub(crate) fn follow(&self, seen: Option<SystemTime>) -> bool {
        !self.interleaved && (seen.is_none() || seen == self.first_read)
    }

    /// The file's time after the last of them.
    pub(crate) fn left(&self) -> Option<SystemTime> {
        self.last_written
    }
}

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
    /// What the last write put on disk (the keyring marks), for the live
    /// documents that were saved to take after a flush ([`Self::settle`]).
    /// `None` before the first write and after a write that failed.
    settled: Arc<Settled>,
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
        let nanos = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        Self::new(std::env::temp_dir().join(format!("lulu-test-sink-{pid}-{nanos}-{n}.yaml")))
    }

    pub(crate) fn new(path: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        let settled = Arc::new(Settled::default());
        let handle = thread::spawn({
            let settled = Arc::clone(&settled);
            move || worker_loop(path, rx, &settled)
        });
        Self {
            tx,
            handle: Some(handle),
            credentials: Self::placeholder_credentials(),
            settled,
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

    /// Bring the live documents that were just saved (and flushed without
    /// error) in line with what the write put on disk: the keyring marks as
    /// written, and the claims the write acted on ended ([`Config::settle`]).
    /// Without it a mark the writer dropped stays in the document and the next
    /// save would put it back.
    ///
    /// Single use: what a write settled is taken, so a later flush that wrote
    /// nothing (a panel key, a reload in between) settles nothing, and never
    /// puts an old write's marks over a document read from disk since.
    pub(crate) fn settle_documents(&self, global: &mut Arc<Config>, runtime: &mut Arc<Config>) {
        if let Some(settled) = self.take_settlement() {
            Arc::make_mut(global).settle(&settled);
            Arc::make_mut(runtime).settle(&settled);
        }
    }

    /// A flush that failed, or did not answer in time (its write may still
    /// land): the documents were swapped in before the write was known, and the
    /// claims they hold would license a mark the file may not confirm. They
    /// end here: the next save then writes the file's marks, where the address
    /// is the file's, and no other (a dropped mark is the fail-safe).
    pub(crate) fn abandon_claims(&self, global: &mut Arc<Config>, runtime: &mut Arc<Config>) {
        let _ = self.take_settlement();
        for document in [global, runtime] {
            if document.changed_this_session != SessionChanges::default() {
                Arc::make_mut(document).changed_this_session = SessionChanges::default();
            }
        }
    }

    /// Forget what the last write settled: the documents were replaced by ones
    /// read from disk (a reload), which already say what the file says, and
    /// the baseline is the file's time the reload read.
    pub(crate) fn discard_settlement(&self) {
        let _ = self.take_settlement();
        let _ = self.take_writes();
    }

    fn take_settlement(&self) -> Option<Settlement> {
        self.settled
            .marks
            .lock()
            .ok()
            .and_then(|mut settled| settled.take())
    }

    /// What the saves since the last call did to the file's time (single use:
    /// the watcher's baseline takes it), `None` when none was written.
    pub(crate) fn take_writes(&self) -> Option<Writes> {
        self.settled
            .writes
            .lock()
            .ok()
            .and_then(|mut writes| writes.take())
    }

    pub(crate) fn flush(&self) -> Result<(), String> {
        self.flush_checked().map_err(|error| error.to_string())
    }

    /// [`Self::flush`] telling a flush that FAILED from one that did not
    /// finish in time: the write of the latter may still land.
    pub(crate) fn flush_checked(&self) -> Result<(), FlushError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::Flush(tx))
            .map_err(|_| FlushError::Failed("config writer stopped".to_string()))?;
        match rx.recv_timeout(WRITER_RESPONSE_TIMEOUT) {
            Ok(result) => result.map_err(FlushError::Failed),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(FlushError::TimedOut(format!(
                "config writer flush timed out after {}s",
                WRITER_RESPONSE_TIMEOUT.as_secs()
            ))),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(FlushError::Failed(
                "config writer stopped before flushing".to_string(),
            )),
        }
    }

    /// A writer whose worker takes every command and answers none, so a flush
    /// times out (for the tests of what a caller does then).
    #[cfg(test)]
    pub(crate) fn stalled() -> Self {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let handle = thread::spawn(move || {
            let mut held = Vec::new();
            while let Ok(cmd) = rx.recv() {
                held.push(cmd);
            }
        });
        Self {
            tx,
            handle: Some(handle),
            credentials: Self::placeholder_credentials(),
            settled: Arc::new(Settled::default()),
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

fn worker_loop(path: PathBuf, rx: mpsc::Receiver<Cmd>, settled: &Settled) {
    serve_saves(&path, &rx, settled);
    // A test writer leaves nothing in the temp directory: production keeps its
    // lock file in the home (unlinking one races another process's lock).
    #[cfg(test)]
    let _ = std::fs::remove_file(agent::config::lock_path(&path));
}

fn serve_saves(path: &Path, rx: &mpsc::Receiver<Cmd>, settled: &Settled) {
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
                        let _ = write_config(path, &cfg, removal, settled);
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
                    last_result = write_config(path, &cfg, removal, settled);
                }
                let _ = reply.send(last_result.clone());
            }
            Some(Cmd::Shutdown(reply)) => {
                if let Some((cfg, removal)) = pending.take() {
                    last_result = write_config(path, &cfg, removal, settled);
                }
                let _ = reply.send(last_result);
                break;
            }
            None => {
                if let Some((cfg, removal)) = pending.take() {
                    last_result = write_config(path, &cfg, removal, settled);
                }
            }
        }
    }
}

fn write_config(
    path: &Path,
    cfg: &Config,
    removal: Removal,
    settled: &Settled,
) -> Result<(), String> {
    let result = agent::config::save_config_to_path_settling(path, cfg, removal);
    if let Ok(mut slot) = settled.marks.lock() {
        *slot = result.as_ref().ok().cloned();
    }
    // A failed save left the file alone: it adds nothing to what the watcher's
    // baseline is told.
    if let (Ok(settlement), Ok(mut writes)) = (&result, settled.writes.lock()) {
        *writes = Some(writes.map_or_else(
            || Writes::first(settlement),
            |earlier| earlier.then(settlement),
        ));
    }
    result.map(|_| ()).map_err(|e| e.to_string())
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
        let nanos = SystemTime::now()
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
        writer.save(with_provider.clone());
        writer.flush().expect("the first write lands");

        let mut gone = with_provider;
        gone.remove_provider(&agent::ProviderName::new("Groq").unwrap());
        gone.model = None;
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

    /// Two processes, each with its own writer on the one file: the second
    /// saves an unrelated setting from a document loaded before the first
    /// saved a key, and the key's mark (and the provider the first added)
    /// survives it.
    #[test]
    fn a_stale_process_does_not_drop_the_mark_or_provider_another_saved() {
        let path = unique_tmp_path();
        let groq = agent::ProviderName::new("Groq").unwrap();
        let section = || agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            ..Default::default()
        };
        let mut seed = Config {
            model: Some("Groq:m".parse().unwrap()),
            ..Config::default()
        };
        seed.providers.insert(groq.clone(), section());
        let first = ConfigWriter::new(path.clone());
        first.save(seed);
        first.flush().unwrap();

        let mut a = agent::config::read_config_file(&path).unwrap();
        let mut b = agent::config::read_config_file(&path).unwrap();
        a.providers
            .insert(agent::ProviderName::new("Fast").unwrap(), section());
        a.apply_key_change(&groq, Some(agent::credentials::SecretString::from("k")));
        first.save(a);
        first.flush().unwrap();

        let second = ConfigWriter::new(path.clone());
        b.set_permission_mode("bypass");
        second.save(b);
        second.flush().unwrap();

        let saved = read_config(&path);
        assert!(saved.providers[&groq].has_keyring_secret, "the mark");
        assert!(saved.providers.len() == 2, "the provider the other added");
        assert_eq!(saved.permission_mode().as_deref(), Some("bypass"));
        std::fs::remove_file(path).ok();
    }

    /// What a write settled is used once: the documents take it, a later flush
    /// that wrote nothing settles nothing, and a discarded settlement (a reload
    /// replaced the documents) is never applied.
    #[test]
    fn a_settlement_is_single_use_and_can_be_discarded() {
        let path = unique_tmp_path();
        let y = agent::ProviderName::new("Y").unwrap();
        let mut doc = Config::default();
        doc.providers.insert(
            y.clone(),
            agent::config::schema::ProviderConfig {
                protocol: Some(agent::BackendProtocol::OpenAi),
                has_keyring_secret: true,
                ..Default::default()
            },
        );
        doc.claim_key_mark(&y);
        let writer = ConfigWriter::new(path.clone());
        // The file has Y unmarked: the write drops the mark the document holds.
        let mut seed = doc.clone();
        seed.providers.get_mut(&y).unwrap().has_keyring_secret = false;
        agent::config::save_config_to_path(&path, &seed).unwrap();
        writer.save(doc.clone());
        writer.flush().unwrap();

        let (mut global, mut runtime) = (Arc::new(doc.clone()), Arc::new(doc.clone()));
        writer.settle_documents(&mut global, &mut runtime);
        for document in [&global, &runtime] {
            assert!(!document.providers[&y].has_keyring_secret, "as written");
            assert_eq!(document.changed_this_session, SessionChanges::default());
        }
        // Used: a second settle (a flush that wrote nothing) leaves a document
        // read from the file since alone.
        let mut reloaded = Arc::new(doc.clone());
        let mut runtime = Arc::clone(&reloaded);
        writer.settle_documents(&mut reloaded, &mut runtime);
        assert!(reloaded.providers[&y].has_keyring_secret);

        // Discarded: a write's settlement the documents must not take.
        writer.save(doc.clone());
        writer.flush().unwrap();
        writer.discard_settlement();
        let mut again = Arc::new(doc.clone());
        let mut runtime = Arc::clone(&again);
        writer.settle_documents(&mut again, &mut runtime);
        assert!(again.providers[&y].has_keyring_secret);
        drop(writer);
        std::fs::remove_file(path).ok();
    }

    /// Sets the modification time of `path` to `secs` after the epoch.
    fn stamp(path: &Path, secs: u64) -> SystemTime {
        let time = std::time::UNIX_EPOCH + Duration::from_secs(secs);
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
        time
    }

    fn modified(path: &Path) -> Option<SystemTime> {
        std::fs::metadata(path).ok()?.modified().ok()
    }

    /// The saves since the baseline was taken follow it only while the file was
    /// theirs: two saves in a row do, and another process's write between two
    /// of them (or before the first) does not, so the watcher still reloads.
    #[test]
    fn writes_follow_the_baseline_only_while_the_file_was_ours() {
        let path = unique_tmp_path();
        let writer = ConfigWriter::new(path.clone());
        let mut cfg = Config::default();
        cfg.set_permission_mode("default");
        writer.save(cfg.clone());
        writer.flush().unwrap();
        let seen = stamp(&path, 500);
        let _ = writer.take_writes();

        // Two saves of ours, nothing between them.
        cfg.set_permission_mode("bypass");
        writer.save(cfg.clone());
        writer.flush().unwrap();
        cfg.set_permission_mode("default");
        writer.save(cfg.clone());
        writer.flush().unwrap();
        let ours = writer.take_writes().expect("two writes");
        assert!(ours.follow(Some(seen)));
        assert_eq!(ours.left(), modified(&path));
        assert!(writer.take_writes().is_none(), "taken once");

        // Another process writes between two of ours.
        stamp(&path, 500);
        cfg.set_permission_mode("bypass");
        writer.save(cfg.clone());
        writer.flush().unwrap();
        stamp(&path, 900);
        cfg.set_permission_mode("default");
        writer.save(cfg.clone());
        writer.flush().unwrap();
        let between = writer.take_writes().expect("two writes");
        assert!(!between.follow(Some(seen)), "an edit went by between them");

        // Or before the first: the file is not as the baseline saw it.
        stamp(&path, 700);
        writer.save(cfg);
        writer.flush().unwrap();
        let before = writer.take_writes().expect("one write");
        assert!(!before.follow(Some(seen)));
        assert!(
            before.follow(None),
            "a baseline not taken has nothing to guard"
        );

        // A reload discards what it covers.
        writer.save(Config::default());
        writer.flush().ok();
        writer.discard_settlement();
        assert!(writer.take_writes().is_none());
        drop(writer);
        std::fs::remove_file(path).ok();
    }

    /// A flush that failed ends the claims of the documents swapped in before
    /// it, and what the last write said.
    #[test]
    fn abandoning_claims_ends_them_in_both_documents() {
        let path = unique_tmp_path();
        let y = agent::ProviderName::new("Y").unwrap();
        let mut doc = Config::default();
        doc.claim_key_mark(&y);
        let writer = ConfigWriter::new(path.clone());
        let (mut global, mut runtime) = (Arc::new(doc.clone()), Arc::new(doc));
        writer.abandon_claims(&mut global, &mut runtime);
        for document in [&global, &runtime] {
            assert_eq!(document.changed_this_session, SessionChanges::default());
        }
        drop(writer);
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
