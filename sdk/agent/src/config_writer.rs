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

use crate::server_keys::KeyBook;
use config::credentials::{CredentialStore, MemoryStore};
use config::schema::{SessionChanges, Settlement};
use config::{Config, FileStamp, Removal};

const WRITER_RESPONSE_TIMEOUT: Duration = Duration::from_secs(2);

/// Why a flush did not succeed.
#[derive(Debug)]
pub enum FlushError {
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

/// What the client keeps between a flush and the calls that take the outcome of
/// the writes it flushed: [`ConfigWriter::settle_documents`] and
/// [`ConfigWriter::take_writes`]. Filled only from a flush's own answer (see
/// [`Answer`]), on the client's thread: a write that lands after its flush gave
/// up has no answer to arrive in, so it can fill nothing.
#[derive(Default)]
struct Settled {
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
struct Answer {
    result: Result<(), String>,
    left: Unreported,
}

enum Cmd {
    Save(Box<Config>, Removal),
    Flush(mpsc::Sender<Answer>),
    Shutdown(mpsc::Sender<Result<(), String>>),
}

pub struct ConfigWriter {
    tx: mpsc::Sender<Cmd>,
    handle: Option<thread::JoinHandle<()>>,
    /// Where provider keys are kept: a key is config the YAML cannot hold, so
    /// the handle that persists config also reaches the keyring.
    credentials: Arc<dyn CredentialStore>,
    /// What that store keeps for the keys MCP servers are owed, and the one
    /// place they are written (`crate::server_keys`): over the same store, so
    /// a frontend that holds the writer reaches it.
    server_keys: KeyBook,
    /// What the flushes reported of the writes: the keyring marks of the last
    /// one (`None` before the first write and after a write that failed), for
    /// the live documents that were saved to take ([`Self::settle_documents`]),
    /// and the record of the writes against the file's stamp, for the
    /// watcher's baseline ([`Self::take_writes`]). Only an answer a flush
    /// received fills it.
    settled: Settled,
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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn test_sink() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static CTR: AtomicU64 = AtomicU64::new(0);
        let n = CTR.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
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
            settled: Settled::default(),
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
    pub fn settle_documents(&self, global: &mut Arc<Config>, runtime: &mut Arc<Config>) {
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
    pub fn abandon_claims(&self, global: &mut Arc<Config>, runtime: &mut Arc<Config>) {
        let _ = self.take_settlement();
        for document in [global, runtime] {
            if document.changed_this_session != SessionChanges::default() {
                Arc::make_mut(document).changed_this_session = SessionChanges::default();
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

    pub fn flush(&self) -> Result<(), String> {
        self.flush_checked().map_err(|error| error.to_string())
    }

    /// [`Self::flush`] telling a flush that FAILED from one that did not
    /// finish in time: the write of the latter may still land, and then
    /// reports nothing (its answer has nobody to go to), so the documents and
    /// the baseline never take what a flush that gave up would have left.
    pub fn flush_checked(&self) -> Result<(), FlushError> {
        self.flush_within(self.response_timeout)
    }

    fn flush_within(&self, wait: Duration) -> Result<(), FlushError> {
        let (tx, rx) = mpsc::channel();
        self.tx
            .send(Cmd::Flush(tx))
            .map_err(|_| FlushError::Failed("config writer stopped".to_string()))?;
        match rx.recv_timeout(wait) {
            Ok(answer) => self.receive(answer).map_err(FlushError::Failed),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(FlushError::TimedOut(format!(
                "config writer flush timed out after {}s",
                wait.as_secs()
            ))),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(FlushError::Failed(
                "config writer stopped before flushing".to_string(),
            )),
        }
    }

    /// Keep what a flush's answer says the writes left, for the calls that take
    /// it, and give back how they went.
    fn receive(&self, answer: Answer) -> Result<(), String> {
        let Answer { result, left } = answer;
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
            while let Ok(cmd) = rx.recv() {
                held.push(cmd);
            }
        });
        let placeholder = Self::placeholder_credentials();
        Self {
            tx,
            handle: Some(handle),
            credentials: placeholder.clone(),
            server_keys: Self::book_for(&placeholder),
            settled: Settled::default(),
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
    let mut last_result: Result<(), String> = Ok(());
    // What the writes left, until a flush's answer takes it.
    let mut unreported = Unreported::default();

    loop {
        let cmd = if pending.is_some() {
            match rx.recv_timeout(Duration::from_millis(10)) {
                Ok(cmd) => Some(cmd),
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
                    last_result = write_config(path, &cfg, removal, &mut unreported);
                }
                // Taken whether or not anybody still waits: a flush that gave up
                // leaves the outcome it would have reported to nobody.
                let _ = reply.send(Answer {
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

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn write_config(
    path: &Path,
    cfg: &Config,
    removal: Removal,
    unreported: &mut Unreported,
) -> Result<(), String> {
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
    result.map(|_| ()).map_err(|e| e.to_string())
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
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

    /// A save that chooses `env` tells the servers' key book, so no server key
    /// is written to the keyring this run still has; a save that chooses the
    /// keyring again lifts it.
    #[test]
    fn saving_key_store_env_stops_server_keys_being_written() {
        use capabilities_core::{SecretFromStore, ServerSecrets};

        let path = unique_tmp_path();
        let writer = ConfigWriter::new(path.clone());
        let servers = [ServerSecrets::of_plugin(
            "p",
            "p",
            [SecretFromStore {
                env: "P_KEY".to_string(),
                label: "P key".to_string(),
                url: None,
                optional: false,
            }],
        )
        .expect("a usable declaration")];
        let row = crate::server_keys::key_rows(
            &servers,
            writer.server_keys(),
            &capabilities_core::SecretEnv::default(),
        )
        .remove(0);
        let edit = |typed: &str| {
            let book = writer.server_keys().clone();
            let row = row.clone();
            let typed = typed.to_string();
            tokio::runtime::Builder::new_current_thread()
                .build()
                .expect("a runtime")
                .block_on(async move { book.edit(&row, &typed).await })
        };

        let mut cfg = Config::default();
        cfg.set_key_store(config::KeyStore::Env);
        writer.save(cfg.clone());
        let said = edit("sk-typed");
        assert!(
            said.failed && said.text.contains("key_store: env is chosen"),
            "{said:?}"
        );

        cfg.set_key_store(config::KeyStore::Keyring);
        writer.save(cfg);
        assert!(!edit("sk-typed").failed);

        writer.flush().expect("flush config writer");
        std::fs::remove_file(path).ok();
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
            crate::ProviderName::new("Groq").unwrap(),
            config::schema::ProviderConfig {
                protocol: Some(crate::BackendProtocol::OpenAi),
                ..Default::default()
            },
        );
        let writer = ConfigWriter::new(path.clone());
        writer.save(with_provider.clone());
        writer.flush().expect("the first write lands");

        let mut gone = with_provider;
        gone.remove_provider(&crate::ProviderName::new("Groq").unwrap());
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
            crate::ProviderName::new("Groq").unwrap(),
            config::schema::ProviderConfig {
                protocol: Some(crate::BackendProtocol::OpenAi),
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
        let mut cfg = config::read_config_file(&path).unwrap();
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
        let groq = crate::ProviderName::new("Groq").unwrap();
        let section = || config::schema::ProviderConfig {
            protocol: Some(crate::BackendProtocol::OpenAi),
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

        let mut a = config::read_config_file(&path).unwrap();
        let mut b = config::read_config_file(&path).unwrap();
        a.providers
            .insert(crate::ProviderName::new("Fast").unwrap(), section());
        a.apply_key_change(&groq, Some(crate::credentials::SecretString::from("k")));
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
        let y = crate::ProviderName::new("Y").unwrap();
        let mut doc = Config::default();
        doc.providers.insert(
            y.clone(),
            config::schema::ProviderConfig {
                protocol: Some(crate::BackendProtocol::OpenAi),
                has_keyring_secret: true,
                ..Default::default()
            },
        );
        doc.claim_key_mark(&y);
        let writer = ConfigWriter::new(path.clone());
        // The file has Y unmarked: the write drops the mark the document holds.
        let mut seed = doc.clone();
        seed.providers.get_mut(&y).unwrap().has_keyring_secret = false;
        config::save_config_to_path(&path, &seed).unwrap();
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

    /// Sets the modification time of `path` to `secs` after the epoch, and
    /// gives the stamp the file has then.
    fn stamp(path: &Path, secs: u64) -> FileStamp {
        let time = std::time::UNIX_EPOCH + Duration::from_secs(secs);
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
        stamp_of(path).unwrap()
    }

    fn stamp_of(path: &Path) -> Option<FileStamp> {
        FileStamp::of_path(path)
    }

    /// The saves since the baseline was taken follow it only while the file was
    /// theirs: two saves in a row do, and another process's write between two
    /// of them (or before the first) does not, so the watcher still reloads.
    #[test]
    fn writes_follow_the_baseline_only_while_the_file_was_ours() {
        let path = unique_tmp_path();
        let writer = ConfigWriter::new(path.clone());
        let mut cfg = Config::default();
        cfg.set_permission_mode("manual");
        writer.save(cfg.clone());
        writer.flush().unwrap();
        let seen = stamp(&path, 500);
        let _ = writer.take_writes();

        // Two saves of ours, nothing between them.
        cfg.set_permission_mode("bypass");
        writer.save(cfg.clone());
        writer.flush().unwrap();
        cfg.set_permission_mode("manual");
        writer.save(cfg.clone());
        writer.flush().unwrap();
        let ours = writer.take_writes().expect("two writes");
        assert!(ours.follow(Some(seen)));
        assert_eq!(ours.last_written, stamp_of(&path));
        assert!(writer.take_writes().is_none(), "taken once");

        // Another process writes between two of ours.
        stamp(&path, 500);
        cfg.set_permission_mode("bypass");
        writer.save(cfg.clone());
        writer.flush().unwrap();
        stamp(&path, 900);
        cfg.set_permission_mode("manual");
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
        let y = crate::ProviderName::new("Y").unwrap();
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

    /// A stamp with a fixed time (`secs` after the epoch) and inode.
    fn at(secs: u64, inode: u64) -> FileStamp {
        FileStamp::new(
            Some(std::time::UNIX_EPOCH + Duration::from_secs(secs)),
            Some(inode),
        )
    }

    fn writes(first_read: FileStamp, last_written: FileStamp) -> Writes {
        Writes {
            first_read: Some(first_read),
            last_written: Some(last_written),
            interleaved: false,
        }
    }

    /// A write by another process in the clock tick of ours has our time and
    /// another inode: the stamps tell it from ours where the times alone could
    /// not, between two of our saves and between the baseline and the first.
    #[test]
    fn a_write_in_the_same_tick_by_another_file_is_not_ours() {
        let first = writes(at(500, 1), at(600, 2));
        // The next save found the file we left (time and inode): ours.
        assert!(!writes(at(600, 2), at(700, 3)).after(first).interleaved);
        // It found the time we left, on another file: another writer's.
        assert!(writes(at(600, 9), at(700, 3)).after(first).interleaved);
        assert!(first.follow(Some(at(500, 1))));
        assert!(
            !first.follow(Some(at(500, 9))),
            "the baseline saw another file of that time"
        );
    }

    /// A save whose stamp could not be read leaves the baseline as it was: it
    /// never becomes `None`, which the watcher seeds from the file as it is.
    #[test]
    fn a_save_whose_stamp_cannot_be_read_keeps_the_baseline() {
        let seen = at(500, 1);
        let unreadable = Writes {
            last_written: None,
            ..writes(seen, seen)
        };
        assert_eq!(unreadable.baseline_after(Some(seen)), Some(seen));
        // One that was read moves it; one that found another file does not.
        assert_eq!(
            writes(seen, at(600, 2)).baseline_after(Some(seen)),
            Some(at(600, 2))
        );
        assert_eq!(
            writes(at(500, 9), at(600, 2)).baseline_after(Some(seen)),
            Some(seen)
        );
        // No baseline yet: nothing to guard, the save's stamp is the first.
        assert_eq!(
            writes(seen, at(600, 2)).baseline_after(None),
            Some(at(600, 2))
        );
        assert_eq!(unreadable.baseline_after(None), None);
    }

    /// A flush that gave up (its write held up by another process's save) does
    /// not leave its write's outcome for a later flush to report: the write
    /// lands after the documents were told to forget its claims, and what it
    /// settled must not go over a document read from the file since.
    #[test]
    fn a_write_that_lands_after_its_flush_gave_up_settles_nothing() {
        let path = unique_tmp_path();
        let y = crate::ProviderName::new("Y").unwrap();
        let mut seed = Config::default();
        seed.providers.insert(
            y.clone(),
            config::schema::ProviderConfig {
                protocol: Some(crate::BackendProtocol::OpenAi),
                ..Default::default()
            },
        );
        config::save_config_to_path(&path, &seed).unwrap();
        // The document believes in a mark the file does not confirm: its write
        // drops it, and settles that.
        let mut doc = seed.clone();
        doc.providers.get_mut(&y).unwrap().has_keyring_secret = true;
        doc.claim_key_mark(&y);

        let writer =
            ConfigWriter::new(path.clone()).with_response_timeout(Duration::from_millis(50));
        // Another process is saving: the write waits for its lock.
        let lock = std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(config::lock_path(&path))
            .unwrap();
        lock.lock().unwrap();
        writer.save(doc.clone());
        assert!(matches!(
            writer.flush_checked(),
            Err(FlushError::TimedOut(_))
        ));
        let (mut stale_global, mut stale_runtime) = (Arc::new(doc.clone()), Arc::new(doc.clone()));
        writer.abandon_claims(&mut stale_global, &mut stale_runtime);

        // The write lands now; a flush after it is answered once it has.
        drop(lock);
        writer.flush_within(Duration::from_secs(30)).unwrap();
        assert!(
            !read_config(&path).providers[&y].has_keyring_secret,
            "the late write landed"
        );

        // A document read from the file since is not settled by it, and the
        // baseline is not told of it either.
        let (mut global, mut runtime) = (Arc::new(doc.clone()), Arc::new(doc));
        writer.settle_documents(&mut global, &mut runtime);
        for document in [&global, &runtime] {
            assert!(document.providers[&y].has_keyring_secret);
        }
        assert!(writer.take_writes().is_none());
        drop(writer);
        std::fs::remove_file(path).ok();
    }

    /// The control: a flush that is answered reports its write.
    #[test]
    fn a_flush_that_is_answered_reports_its_write() {
        let path = unique_tmp_path();
        let writer = ConfigWriter::new(path.clone());
        let mut cfg = Config::default();
        cfg.set_permission_mode("bypass");
        writer.save(cfg);
        writer.flush().unwrap();
        assert!(writer.take_writes().is_some());
        assert_eq!(writer.saves(), 1);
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
