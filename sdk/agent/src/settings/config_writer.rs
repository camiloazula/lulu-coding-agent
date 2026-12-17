//! Serialized writer for the user-global config file.
//!
//! A frontend can emit several settings changes in a burst. This worker is the
//! single disk path for runtime saves: it preserves order, coalesces bursts to
//! the latest cumulative global document, and flushes on shutdown/drop.

use std::{
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Duration,
};

use crate::bundle::server_keys::KeyBook;
use config::credentials::{CredentialStore, MemoryStore};
use config::schema::{SessionChanges, Settlement};
use config::{Config, ConfigError, FileStamp, Removal};

const WRITER_RESPONSE_TIMEOUT: Duration = Duration::from_secs(2);

/// Why a flush did not succeed. Every variant but [`Self::TimedOut`] says
/// nothing was saved.
#[derive(Debug, thiserror::Error)]
pub enum FlushError {
    /// The worker is gone: the flush never reached it.
    #[error("config writer stopped")]
    Stopped,
    /// The worker stopped before it answered the flush.
    #[error("config writer stopped before flushing")]
    StoppedBeforeFlushing,
    /// The write failed, in the config's words (shared: the worker answers
    /// every flush until the next write with the same failure).
    #[error(transparent)]
    Write(Arc<ConfigError>),
    /// The worker did not answer in time: the write may still land.
    #[error("config writer flush timed out after {seconds}s")]
    TimedOut { seconds: u64 },
}

/// What the client keeps between a flush and the calls that take the outcome of
/// the writes it flushed: [`ConfigWriter::settle_documents`] and
/// [`ConfigWriter::take_writes`]. Filled only from a flush's own answer (see
/// [`FlushAnswer`]), on the client's thread: a write that lands after its flush gave
/// up has no answer to arrive in, so it can fill nothing.
#[derive(Default)]
struct FlushSettled {
    /// The marks the last write put on disk (taken once, by the live documents).
    marks: Mutex<Option<Settlement>>,
    /// What the writes since the client last looked did to the file's stamp
    /// (taken once, by the watcher's baseline).
    writes: Mutex<Option<Writes>>,
}

/// The saves of this writer since the client last took stock, against the
/// file's stamp (modification time and inode): the external-edit watcher's
/// baseline moves to what they left only when nothing else wrote in between.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Writes {
    /// The file's stamp when the first of them read it (`None`: no file).
    first_read: Option<FileStamp>,
    /// The file's stamp after the last of them.
    last_written: Option<FileStamp>,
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
        Self::first(settlement).after(self)
    }

    /// `self` followed by `later`, which started where `earlier` left the file.
    fn after(self, earlier: Self) -> Self {
        Self {
            first_read: earlier.first_read,
            last_written: self.last_written,
            interleaved: earlier.interleaved
                || self.interleaved
                || self.first_read != earlier.last_written,
        }
    }

    /// Whether these saves found the file as the client last saw it (`seen`),
    /// so that the file's stamp is theirs and no edit from outside went by. A
    /// client that has not seen the file yet has nothing to protect.
    fn follow(&self, seen: Option<FileStamp>) -> bool {
        !self.interleaved && (seen.is_none() || seen == self.first_read)
    }

    /// The watcher's baseline once these saves are done, given the `seen` one:
    /// the stamp they left the file with while they found it as `seen`; `seen`
    /// itself otherwise. Also `seen` when their stamp could not be read: a
    /// baseline of `None` is "not sampled yet", which the watcher seeds from
    /// the file as it is, an edit by another process included, where `seen`
    /// makes it look again (at worst once, for our own write).
    pub fn baseline_after(&self, seen: Option<FileStamp>) -> Option<FileStamp> {
        match self.last_written {
            Some(left) if self.follow(seen) => Some(left),
            _ => seen,
        }
    }
}

/// What the worker has written and not yet reported: the answer to the next
/// flush carries it, and with that flush's reply it is gone.
#[derive(Default)]
struct Unreported {
    /// The marks of the last write (`None` after a failed one).
    marks: Option<Settlement>,
    writes: Option<Writes>,
}

/// A flush's answer: how the writes went, and what they left (the outcome of
/// those very writes, delivered with the reply the client waits for).
struct FlushAnswer {
    result: Result<(), Arc<ConfigError>>,
    left: Unreported,
}

enum Cmd {
    Save(Box<Config>, Removal),
    Flush(mpsc::Sender<FlushAnswer>),
    Shutdown(mpsc::Sender<Result<(), Arc<ConfigError>>>),
}

pub struct ConfigWriter {
    tx: mpsc::Sender<Cmd>,
    handle: Option<thread::JoinHandle<()>>,
    /// Where provider keys are kept: a key is config the YAML cannot hold, so
    /// the handle that persists config also reaches the keyring.
    credentials: Arc<dyn CredentialStore>,
    /// What that store keeps for the keys MCP servers are owed, and the one
    /// place they are written (`crate::bundle::server_keys`): over the same store, so
    /// a frontend that holds the writer reaches it.
    server_keys: KeyBook,
    /// What the flushes reported of the writes: the keyring marks of the last
    /// one (`None` before the first write and after a write that failed), for
    /// the live documents that were saved to take ([`Self::settle_documents`]),
    /// and the record of the writes against the file's stamp, for the
    /// watcher's baseline ([`Self::take_writes`]). Only an answer a flush
    /// received fills it.
    settled: FlushSettled,
    /// How long a flush waits for its answer.
    response_timeout: Duration,
    /// How many saves were handed to this writer: a client that sees the count
    /// move knows its documents were saved since it last looked.
    saves: AtomicU64,
    /// The file it writes.
    path: PathBuf,
}

impl ConfigWriter {
    /// A writer aimed at a unique throwaway path, for the tests of a client
    /// (the `test-support` feature) so that none can ever address the real
    /// `~/.lulu/config.yaml`: a test `App`'s drop-flush once wrote its fixture
    /// model + empty providers over a live user config, which the running
    /// instance then hot-reloaded (2026-07-03 incident). The SDK picks no
    /// location, so there is no constructor for the user's file here either:
    /// a client passes it to [`Self::new`]. Tests that assert on written
    /// output replace this one via `ConfigWriter::new(path)`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn test_sink() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static CTR: AtomicU64 = AtomicU64::new(0);
        let n = CTR.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        Self::new(std::env::temp_dir().join(format!("lulu-test-sink-{pid}-{nanos}-{n}.yaml")))
    }

    pub fn new(path: PathBuf) -> Self {
        let (tx, rx) = mpsc::channel();
        let file = path.clone();
        let handle = thread::spawn(move || worker_loop(path, rx));
        let placeholder = Self::placeholder_credentials();
        Self {
            tx,
            handle: Some(handle),
            credentials: placeholder.clone(),
            server_keys: Self::book_for(&placeholder),
            settled: FlushSettled::default(),
            response_timeout: WRITER_RESPONSE_TIMEOUT,
            saves: AtomicU64::new(0),
            path: file,
        }
    }

    /// The file this writer writes.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The store a writer has until the client hands it the real one
    /// (`set_credentials`). A test (of this crate, or of a client with the
    /// `test-support` feature) keeps its keys in memory, so it never reaches
    /// the OS keyring; the production default is an UNAVAILABLE store, so a
    /// writer that was never given the keyring fails loudly ("no OS keyring is
    /// available") instead of quietly keeping a typed key in memory while the
    /// file records that it is in the keyring.
    fn placeholder_credentials() -> Arc<dyn CredentialStore> {
        #[cfg(any(test, feature = "test-support"))]
        {
            Arc::new(MemoryStore::new())
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            Arc::new(MemoryStore::unavailable())
        }
    }

    /// The keys servers are owed, over [`Self::credentials`].
    fn book_for(store: &Arc<dyn CredentialStore>) -> KeyBook {
        #[cfg(any(test, feature = "test-support"))]
        {
            KeyBook::inline(Arc::clone(store))
        }
        #[cfg(not(any(test, feature = "test-support")))]
        {
            KeyBook::new(Arc::clone(store))
        }
    }

    /// The keys MCP servers are owed from the credential store.
    pub fn server_keys(&self) -> &KeyBook {
        &self.server_keys
    }

    /// Where provider keys are kept.
    pub fn credentials(&self) -> &Arc<dyn CredentialStore> {
        &self.credentials
    }

    /// Keep provider keys in `store`.
    pub fn set_credentials(&mut self, store: Arc<dyn CredentialStore>) {
        self.server_keys = Self::book_for(&store);
        self.credentials = store;
    }

    pub fn save(&self, cfg: Config) {
        self.saves.fetch_add(1, Ordering::Relaxed);
        self.note_key_store(&cfg);
        let _ = self.tx.send(Cmd::Save(Box::new(cfg), Removal::NONE));
    }

    /// Tell the servers' key book where `cfg` says keys are kept: once the
    /// person chose `env`, no server key is written to the keyring this run
    /// still has ([`KeyBook::keyring_chosen_off`]).
    fn note_key_store(&self, cfg: &Config) {
        self.server_keys
            .keyring_chosen_off(cfg.key_store() == config::KeyStore::Env);
    }

    /// How many saves were handed to this writer so far.
    pub fn saves(&self) -> u64 {
        self.saves.load(Ordering::Relaxed)
    }

    /// [`Self::save`] for a document the user asked to leave without its last
    /// provider or its model (deleting a provider): the write's fail-safes
    /// allow what `removal` says, and nothing else.
    pub fn save_removing(&self, cfg: Config, removal: Removal) {
        self.saves.fetch_add(1, Ordering::Relaxed);
        self.note_key_store(&cfg);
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
    pub fn settle_documents(&self, global_cfg: &mut Arc<Config>, runtime_cfg: &mut Arc<Config>) {
        if let Some(settled) = self.take_settlement() {
            Arc::make_mut(global_cfg).settle(&settled);
            Arc::make_mut(runtime_cfg).settle(&settled);
        }
    }

    /// A flush that failed, or did not answer in time (its write may still
    /// land): the documents were swapped in before the write was known, and the
    /// claims they hold would license a mark the file may not confirm. They
    /// end here: the next save then writes the file's marks, where the address
    /// is the file's, and no other (a dropped mark is the fail-safe).
    pub fn abandon_claims(&self, global_cfg: &mut Arc<Config>, runtime_cfg: &mut Arc<Config>) {
        let _ = self.take_settlement();
        for document in [global_cfg, runtime_cfg] {
            if document.save_base.changed_this_session != SessionChanges::default() {
                Arc::make_mut(document).save_base.changed_this_session = SessionChanges::default();
            }
        }
    }

    /// Forget what the last write settled: the documents were replaced by ones
    /// read from disk (a reload), which already say what the file says, and
    /// the baseline is the file's stamp the reload read.
    pub fn discard_settlement(&self) {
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

    /// What the saves since the last call did to the file's stamp (single use:
    /// the watcher's baseline takes it), `None` when none was written.
    pub fn take_writes(&self) -> Option<Writes> {
        self.settled
            .writes
            .lock()
            .ok()
            .and_then(|mut writes| writes.take())
    }

    /// Wait for what was handed to the writer to reach the file. A flush that
    /// FAILED is told from one that did not finish in time
    /// ([`FlushError::TimedOut`]): the write of the latter may still land, and
    /// then reports nothing (its answer has nobody to go to), so the documents
    /// and the baseline never take what a flush that gave up would have left.
    pub fn flush(&self) -> Result<(), FlushError> {
        self.flush_within(self.response_timeout)
    }

    fn flush_within(&self, wait: Duration) -> Result<(), FlushError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::Flush(tx))
            .map_err(|_| FlushError::Stopped)?;
        match rx.recv_timeout(wait) {
            Ok(answer) => self.receive(answer).map_err(FlushError::Write),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(FlushError::TimedOut {
                seconds: wait.as_secs(),
            }),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(FlushError::StoppedBeforeFlushing),
        }
    }

    /// Keep what a flush's answer says the writes left, for the calls that take
    /// it, and give back how they went.
    fn receive(&self, answer: FlushAnswer) -> Result<(), Arc<ConfigError>> {
        let FlushAnswer { result, left } = answer;
        if let Ok(mut marks) = self.settled.marks.lock() {
            match (&result, left.marks) {
                // A failed write has no marks to settle.
                (Err(_), _) => *marks = None,
                (Ok(()), Some(settled)) => *marks = Some(settled),
                // Nothing was written since the last answer: what an earlier one
                // left and nobody has taken yet stands.
                (Ok(()), None) => {}
            }
        }
        if let (Some(later), Ok(mut writes)) = (left.writes, self.settled.writes.lock()) {
            *writes = Some(writes.map_or(later, |earlier| later.after(earlier)));
        }
        result
    }

    /// A writer whose worker takes every command and answers none, so a flush
    /// times out (for the tests of what a caller does then).
    #[cfg(any(test, feature = "test-support"))]
    pub fn stalled() -> Self {
        let (tx, rx) = mpsc::channel::<Cmd>();
        let handle = thread::spawn(move || {
            let mut held = Vec::new();
            while let Ok(command) = rx.recv() {
                held.push(command);
            }
        });
        let placeholder = Self::placeholder_credentials();
        Self {
            tx,
            handle: Some(handle),
            credentials: placeholder.clone(),
            server_keys: Self::book_for(&placeholder),
            settled: FlushSettled::default(),
            response_timeout: WRITER_RESPONSE_TIMEOUT,
            saves: AtomicU64::new(0),
            path: PathBuf::new(),
        }
    }

    /// This writer with a flush that gives up after `wait` (for a test of a
    /// write that outlasts it).
    #[cfg(any(test, feature = "test-support"))]
    pub fn with_response_timeout(mut self, wait: Duration) -> Self {
        self.response_timeout = wait;
        self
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
    serve_saves(&path, &rx);
    // A test writer leaves nothing in the temp directory: production keeps its
    // lock file in the home (unlinking one races another process's lock). Only
    // a lock under the temp directory goes, so a binary built for tests that
    // is pointed at a real home still leaves that home's lock alone.
    #[cfg(any(test, feature = "test-support"))]
    if path.starts_with(std::env::temp_dir()) {
        let _ = std::fs::remove_file(config::lock_path(&path));
    }
}

fn serve_saves(path: &Path, rx: &mpsc::Receiver<Cmd>) {
    // The latest document, and what the saves coalesced into it may remove.
    let mut pending: Option<(Config, Removal)> = None;
    let mut last_result: Result<(), Arc<ConfigError>> = Ok(());
    // What the writes left, until a flush's answer takes it.
    let mut unreported = Unreported::default();

    loop {
        let command = if pending.is_some() {
            match rx.recv_timeout(Duration::from_millis(10)) {
                Ok(command) => Some(command),
                Err(mpsc::RecvTimeoutError::Timeout) => None,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    if let Some((cfg, removal)) = pending.take() {
                        let _ = write_config(path, &cfg, removal, &mut unreported);
                    }
                    break;
                }
            }
        } else {
            match rx.recv() {
                Ok(command) => Some(command),
                Err(_) => break,
            }
        };

        match command {
            Some(Cmd::Save(cfg, removal)) => {
                // A later plain save must not lose an earlier removal's leave.
                let removal = pending
                    .as_ref()
                    .map_or(removal, |(_, kept)| kept.or(removal));
                pending = Some((*cfg, removal));
            }
            Some(Cmd::Flush(reply)) => {
                if let Some((cfg, removal)) = pending.take() {
                    last_result = write_config(path, &cfg, removal, &mut unreported);
                }
                // Taken whether or not anybody still waits: a flush that gave up
                // leaves the outcome it would have reported to nobody.
                let _ = reply.send(FlushAnswer {
                    result: last_result.clone(),
                    left: std::mem::take(&mut unreported),
                });
            }
            Some(Cmd::Shutdown(reply)) => {
                if let Some((cfg, removal)) = pending.take() {
                    last_result = write_config(path, &cfg, removal, &mut unreported);
                }
                let _ = reply.send(last_result);
                break;
            }
            None => {
                if let Some((cfg, removal)) = pending.take() {
                    last_result = write_config(path, &cfg, removal, &mut unreported);
                }
            }
        }
    }
}

fn write_config(
    path: &Path,
    cfg: &Config,
    removal: Removal,
    unreported: &mut Unreported,
) -> Result<(), Arc<ConfigError>> {
    let result = config::save_config_to_path_settling(path, cfg, removal);
    unreported.marks = result.as_ref().ok().cloned();
    // A failed save left the file alone: it adds nothing to what the watcher's
    // baseline is told.
    if let Ok(settlement) = &result {
        unreported.writes = Some(unreported.writes.map_or_else(
            || Writes::first(settlement),
            |earlier| earlier.then(settlement),
        ));
    }
    result.map(|_| ()).map_err(Arc::new)
}

/// Clone the active runtime/global configs, apply `mutate`, enqueue the global
/// doc for persistence, and swap both Arcs. The single path a frontend takes
/// to change persisted config, so the clone → save → swap contract lives here.
pub fn apply_config_change(
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
    mutate: impl Fn(&mut Config),
) {
    apply_config_change_with(cfg, global_cfg, writer, mutate, |_| {});
}

/// Like [`apply_config_change`], but runs `after_save` on the new config
/// after it is persisted and before the `Arc` swap — for live-apply side
/// effects (e.g. re-initialising telemetry) that must read the saved values.
pub fn apply_config_change_with(
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
    mutate: impl Fn(&mut Config),
    after_save: impl FnOnce(&Config),
) {
    let mut new_cfg = (**cfg).clone();
    mutate(&mut new_cfg);
    let mut new_global = (**global_cfg).clone();
    mutate(&mut new_global);
    // A provider only the project file declares gets a global section from an
    // edit: it takes its protocol along, or the global doc would stop loading.
    new_global.inherit_protocols(&new_cfg);
    // What the next start would compute for each provider's key: the route test
    // between the user's file as it now is and the merged view. An edit that
    // gives a project-defined provider the address in the user's own file (the
    // advice of the withheld-key notice) frees its key in this session too, and
    // one that leaves it unfixed keeps it withheld, instead of a stale mark that
    // lasts until the next start.
    let providers: Vec<_> = new_cfg.providers.keys().cloned().collect();
    for provider in &providers {
        new_cfg.withhold_by_route(&new_global, provider);
    }
    writer.save(new_global.clone());
    after_save(&new_cfg);
    *global_cfg = Arc::new(new_global);
    *cfg = Arc::new(new_cfg);
}

#[cfg(test)]
mod tests;
