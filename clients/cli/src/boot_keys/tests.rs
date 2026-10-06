use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use agent::credentials::{
    CredentialError, CredentialStore, ExposeSecret, MemoryStore, SecretString,
};

use super::*;

fn secret(value: &str) -> SecretString {
    SecretString::from(value.to_string())
}

/// A store that counts every call, and can answer `set` with a read-back that
/// disagrees or fail as unavailable.
struct Probe {
    inner: MemoryStore,
    calls: AtomicUsize,
    mode: Mutex<Mode>,
}

#[derive(Clone, Copy)]
enum Mode {
    Works,
    Unavailable,
    ReadsBackDifferently,
}

impl Probe {
    fn new(mode: Mode) -> Self {
        Self {
            inner: MemoryStore::new(),
            calls: AtomicUsize::new(0),
            mode: Mutex::new(mode),
        }
    }
}

impl CredentialStore for Probe {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match *self.mode.lock().unwrap() {
            Mode::Works => self.inner.get(account),
            Mode::Unavailable => Err(CredentialError::Unavailable("no service".into())),
            Mode::ReadsBackDifferently => Ok(Some(secret("different"))),
        }
    }

    fn set(&self, account: &str, value: &SecretString) -> Result<(), CredentialError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        match *self.mode.lock().unwrap() {
            Mode::Unavailable => Err(CredentialError::Unavailable("no service".into())),
            _ => self.inner.set(account, value),
        }
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.inner.delete(account)
    }

    fn is_available(&self) -> bool {
        true
    }
}

fn source(store: Arc<dyn CredentialStore>, migrate: bool) -> KeySource {
    KeySource {
        store,
        migrate,
        writable: true,
        warning: None,
        selected: None,
    }
}

fn name(value: &str) -> ProviderName {
    ProviderName::new(value).unwrap()
}

/// The configs an older install boots with: the merged runtime config and the
/// global one, both holding the plaintext keys.
fn legacy_pair(keys: &[(&str, &str)]) -> (Config, Config) {
    let mut global = Config::default();
    for (provider, value) in keys {
        global.providers.insert(
            name(provider),
            agent::config::schema::ProviderConfig {
                protocol: Some(agent::BackendProtocol::OpenAi),
                legacy_api_key: Some(secret(value)),
                ..Default::default()
            },
        );
        global.set_resolved_key(&name(provider), Some(secret(value)));
    }
    (global.clone(), global)
}

/// A global file saved the way the boot saves it, to a temp path.
fn temp_path() -> PathBuf {
    std::env::temp_dir().join(format!(
        "lulu-boot-keys-{}-{}.yaml",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ))
}

fn save_to(path: PathBuf) -> impl FnOnce(&Config) -> Result<(), String> {
    move |cfg| agent::config::save_config_to_path(&path, cfg).map_err(|e| e.to_string())
}

#[test]
fn two_legacy_keys_move_the_file_is_clean_and_the_notice_is_shown_once() {
    let path = temp_path();
    std::fs::write(
        &path,
        "providers:\n  Groq:\n    protocol: openai-compatible\n    api_key: sk-groq\n  \
         Work OpenAI:\n    protocol: openai-compatible\n    api_key: sk-work\n",
    )
    .unwrap();
    let mut global = agent::config::read_config_file(&path).unwrap();
    let mut cfg = global.clone();
    let store = Arc::new(Probe::new(Mode::Works));

    let boot = prepare(
        &mut cfg,
        &mut global,
        &source(store.clone(), true),
        save_to(path.clone()),
        None,
    );
    assert_eq!(
        boot.notices,
        ["Moved 2 API keys from config.yaml to the OS keyring (Groq, Work OpenAI)."]
    );
    // The store holds both, the file holds none, the marks are set.
    for (provider, value) in [("Groq", "sk-groq"), ("Work OpenAI", "sk-work")] {
        assert_eq!(
            store
                .inner
                .get(&format!("provider:{provider}"))
                .unwrap()
                .unwrap()
                .expose_secret(),
            value
        );
    }
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(!text.contains("sk-"), "{text}");
    assert_eq!(
        text.matches("has_keyring_secret: true").count(),
        2,
        "{text}"
    );
    // The running session still has the keys (the model list fetch works).
    assert_eq!(
        cfg.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-groq"
    );
    assert_eq!(
        global
            .api_key(&name("Work OpenAI"))
            .unwrap()
            .expose_secret(),
        "sk-work"
    );
    assert!(cfg.providers[&name("Groq")].has_keyring_secret);

    // The second boot: no store writes, no file write, no notice.
    let before = std::fs::metadata(&path).unwrap().modified().unwrap();
    let writes = store.calls.load(Ordering::SeqCst);
    let mut reloaded = agent::config::read_config_file(&path).unwrap();
    let mut merged = reloaded.clone();
    let saved = AtomicUsize::new(0);
    let second = prepare(
        &mut merged,
        &mut reloaded,
        &source(store.clone(), true),
        |_| {
            saved.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
        None,
    );
    assert!(second.notices.is_empty());
    assert_eq!(saved.load(Ordering::SeqCst), 0, "no file write");
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        before
    );
    // Only the two reads that fetch the marked keys: no set.
    assert_eq!(store.calls.load(Ordering::SeqCst), writes + 2);
    assert_eq!(
        merged.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-groq",
        "hydrated from the keyring"
    );
    std::fs::remove_file(&path).ok();
}

#[test]
fn a_read_back_that_differs_leaves_the_file_untouched() {
    let (mut cfg, mut global) = legacy_pair(&[("Groq", "sk-groq")]);
    let store = Arc::new(Probe::new(Mode::ReadsBackDifferently));
    let saved = AtomicUsize::new(0);
    let boot = prepare(
        &mut cfg,
        &mut global,
        &source(store, true),
        |_| {
            saved.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
        None,
    );
    assert_eq!(saved.load(Ordering::SeqCst), 0, "the file is not rewritten");
    assert!(global.providers[&name("Groq")].has_legacy_api_key());
    assert!(!global.providers[&name("Groq")].has_keyring_secret);
    assert_eq!(boot.notices.len(), 1, "{:?}", boot.notices);
    assert!(boot.notices[0].contains("still in config.yaml"));
    assert_eq!(
        cfg.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-groq"
    );
}

#[test]
fn an_unavailable_keyring_keeps_the_file_and_the_run_goes_on_with_the_legacy_key() {
    let (mut cfg, mut global) = legacy_pair(&[("Groq", "sk-groq")]);
    let store = Arc::new(Probe::new(Mode::Unavailable));
    let saved = AtomicUsize::new(0);
    let boot = prepare(
        &mut cfg,
        &mut global,
        &source(store, true),
        |_| {
            saved.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
        None,
    );
    assert_eq!(saved.load(Ordering::SeqCst), 0);
    // The store answered "available"; the failed write is what showed it was not.
    assert!(cfg.keyring_unavailable() && global.keyring_unavailable());
    assert_eq!(
        boot.notices,
        ["Could not reach the OS keyring; your API key for Groq is still in config.yaml."]
    );
    assert_eq!(
        cfg.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-groq"
    );
}

/// When the keys moved but the file cannot be rewritten, the notice says they
/// are still in the file (the next start finishes the job).
#[test]
fn a_failed_rewrite_is_reported_honestly() {
    let (mut cfg, mut global) = legacy_pair(&[("Groq", "sk-groq")]);
    let store = Arc::new(Probe::new(Mode::Works));
    let boot = prepare(
        &mut cfg,
        &mut global,
        &source(store, true),
        |_| Err("disk full".to_string()),
        None,
    );
    assert_eq!(boot.notices.len(), 1);
    assert!(
        boot.notices[0].contains("could not be rewritten"),
        "{:?}",
        boot.notices
    );
    assert!(boot.notices[0].contains("for Groq was copied"));
    assert!(boot.notices[0].contains("the file still holds it"));
}

/// A project file's plaintext key is warned about, naming the file, and never
/// migrated: no store access, no write.
#[test]
fn a_project_config_key_is_warned_about_and_never_migrated() {
    let (mut cfg, mut global) = (Config::default(), Config::default());
    let store = Arc::new(Probe::new(Mode::Works));
    let saved = AtomicUsize::new(0);
    let boot = prepare(
        &mut cfg,
        &mut global,
        &source(store.clone(), true),
        |_| {
            saved.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
        Some((
            PathBuf::from("/work/repo/.lulu/config.yaml"),
            vec![name("openai")],
        )),
    );
    assert_eq!(boot.notices.len(), 1);
    assert!(boot.notices[0].contains("/work/repo/.lulu/config.yaml"));
    assert!(boot.notices[0].contains("openai"));
    assert_eq!(store.calls.load(Ordering::SeqCst), 0);
    assert_eq!(saved.load(Ordering::SeqCst), 0);
}

/// `LULU_KEYRING=memory` keeps the keys in memory and moves nothing: a key in
/// the file stays in the file.
#[test]
fn the_memory_mode_moves_nothing() {
    let (mut cfg, mut global) = legacy_pair(&[("Groq", "sk-groq")]);
    let store = Arc::new(Probe::new(Mode::Works));
    let saved = AtomicUsize::new(0);
    let boot = prepare(
        &mut cfg,
        &mut global,
        &source(store.clone(), false),
        |_| {
            saved.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
        None,
    );
    assert!(boot.notices.is_empty());
    assert_eq!(store.calls.load(Ordering::SeqCst), 0);
    assert_eq!(saved.load(Ordering::SeqCst), 0);
    assert!(global.providers[&name("Groq")].has_legacy_api_key());
}

/// Only `memory` is a recognised setting; a typo is reported and the OS
/// keyring is used, so a misspelt switch is never silent.
#[test]
fn an_unrecognised_keyring_setting_is_reported() {
    assert!(KeySource::from_setting(Some("memory")).warning.is_none());
    assert!(KeySource::from_setting(None).warning.is_none());
    assert!(KeySource::from_setting(Some("")).warning.is_none());
    let mut typo = KeySource::from_setting(Some("Memory"));
    assert!(typo.migrate, "an unknown value falls back to the keyring");
    // Never let this test reach the developer's real keyring.
    typo.store = Arc::new(MemoryStore::new());
    let (mut cfg, mut global) = (Config::default(), Config::default());
    let boot = prepare(&mut cfg, &mut global, &typo, |_| Ok(()), None);
    assert_eq!(boot.notices.len(), 1);
    assert!(boot.notices[0].contains("LULU_KEYRING=Memory"), "{boot:?}");
}

/// In memory mode a key typed in the Model tab is refused (the file would mark
/// it as kept in a keyring that this process never wrote to).
#[test]
fn the_memory_mode_refuses_a_key_typed_at_run_time() {
    let memory = KeySource::from_setting(Some("memory"));
    assert!(!memory.migrate);
    let error = memory
        .run_store()
        .set("provider:Groq", &secret("sk-typed"))
        .unwrap_err();
    assert!(matches!(error, CredentialError::Unavailable(_)), "{error}");
}

/// `unavailable` behaves as a machine with no keyring: nothing is stored, the
/// old keys stay where they are, and the flag the frontends read is set.
#[test]
fn the_unavailable_setting_is_a_machine_with_no_keyring() {
    let source = KeySource::from_setting(Some("unavailable"));
    assert!(source.warning.is_none());
    assert!(!source.store.is_available());
    assert!(
        source.migrate,
        "the real flow runs: it keeps the keys in the file"
    );
    assert!(matches!(
        source.run_store().set("provider:Groq", &secret("sk")),
        Err(CredentialError::Unavailable(_))
    ));
    let (mut cfg, mut global) = legacy_pair(&[("Groq", "sk-groq")]);
    let boot = prepare(&mut cfg, &mut global, &source, |_| Ok(()), None);
    assert!(cfg.keyring_unavailable() && global.keyring_unavailable());
    assert!(global.providers[&name("Groq")].has_legacy_api_key());
    assert_eq!(
        boot.notices,
        ["Could not reach the OS keyring; your API key for Groq is still in config.yaml."]
    );
}

/// A store that takes `delay` to answer anything, as a Keychain waiting on a
/// prompt nobody sees.
struct Slow {
    delay: std::time::Duration,
    inner: MemoryStore,
    /// How many reads were answered (the migration's read-back is the last
    /// thing the boot thread does before it would rewrite the file).
    reads: AtomicUsize,
}

impl Slow {
    fn new(delay: std::time::Duration) -> Self {
        Self {
            delay,
            inner: MemoryStore::new(),
            reads: AtomicUsize::new(0),
        }
    }
}

impl CredentialStore for Slow {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        std::thread::sleep(self.delay);
        let answer = self.inner.get(account);
        self.reads.fetch_add(1, Ordering::SeqCst);
        answer
    }

    fn set(&self, account: &str, secret: &SecretString) -> Result<(), CredentialError> {
        std::thread::sleep(self.delay);
        self.inner.set(account, secret)
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.inner.delete(account)
    }

    fn is_available(&self) -> bool {
        std::thread::sleep(self.delay);
        true
    }

    fn keyring_service(&self) -> Option<&str> {
        Some("slow-service")
    }
}

fn source_with(store: Arc<dyn CredentialStore>) -> KeySource {
    source(store, true)
}

/// A headless run stops waiting for a keyring that does not answer: it goes on
/// with the configs as loaded, says so, and the late thread never rewrites the
/// file.
#[tokio::test]
async fn a_headless_boot_stops_waiting_for_a_keyring_that_never_answers() {
    let (cfg, global) = legacy_pair(&[("Groq", "sk-groq")]);
    let saved = Arc::new(AtomicUsize::new(0));
    let counted = Arc::clone(&saved);
    let started = std::time::Instant::now();
    let slow = Arc::new(Slow::new(std::time::Duration::from_millis(250)));
    let (cfg, global, notices) = prepare_off_thread(
        cfg,
        global,
        source_with(slow.clone()),
        None,
        move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
        Some(std::time::Duration::from_millis(50)),
    )
    .await
    .unwrap();
    assert!(started.elapsed() < std::time::Duration::from_millis(500));
    assert!(cfg.keyring_unavailable() && global.keyring_unavailable());
    // The fallback configs still say which service the keys belong to.
    assert_eq!(cfg.keyring_service.as_deref(), Some("slow-service"));
    assert_eq!(global.keyring_service.as_deref(), Some("slow-service"));
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("did not answer"), "{notices:?}");
    // The keys still serve the run, from the file.
    assert_eq!(
        cfg.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-groq"
    );
    // Let the late thread get to the point where it would rewrite the file (its
    // read-back answered): it must not have.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while slow.reads.load(Ordering::SeqCst) == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "the late thread never ran"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert_eq!(saved.load(Ordering::SeqCst), 0);
}

/// Without a limit (the TUI) the boot waits and returns the real result.
#[tokio::test]
async fn an_interactive_boot_waits_for_the_keyring() {
    let (cfg, global) = legacy_pair(&[("Groq", "sk-groq")]);
    let (cfg, global, notices) = prepare_off_thread(
        cfg,
        global,
        source_with(Arc::new(Slow::new(std::time::Duration::from_millis(100)))),
        None,
        |_| Ok(()),
        None,
    )
    .await
    .unwrap();
    assert!(!cfg.keyring_unavailable() && !global.keyring_unavailable());
    assert!(global.providers[&name("Groq")].has_keyring_secret);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].starts_with("Moved 1 API key"), "{notices:?}");
}

/// `lulu engine check` is bounded too: a keyring that never answers costs the
/// wait, not the command.
#[tokio::test]
async fn engine_check_stops_waiting_for_a_keyring_that_never_answers() {
    let mut cfg = Config::default();
    cfg.providers.insert(
        name("Groq"),
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            has_keyring_secret: true,
            ..Default::default()
        },
    );
    let started = std::time::Instant::now();
    let cfg = hydrate_off_thread(
        cfg,
        source_with(Arc::new(Slow::new(std::time::Duration::from_millis(400)))),
        std::time::Duration::from_millis(50),
    )
    .await
    .unwrap();
    assert!(started.elapsed() < std::time::Duration::from_millis(350));
    assert!(cfg.keyring_unavailable());
}

// --- One keyring service per home ---------------------------------------------

/// The default home keeps lulu's own service (also when `LULU_HOME` names that
/// same folder, however spelled); any other home has a service of its own,
/// named after its canonical path.
#[test]
fn each_home_has_its_own_keyring_service() {
    let root = tempfile::tempdir().expect("a temp dir");
    let default_home = root.path().join("real").join(".lulu");
    std::fs::create_dir_all(&default_home).unwrap();
    assert_eq!(
        keyring_service_for(&default_home, &default_home),
        agent::credentials::DEFAULT_SERVICE
    );

    let sandbox = root.path().join("sandbox-a");
    std::fs::create_dir_all(&sandbox).unwrap();
    let canonical = std::fs::canonicalize(&sandbox).unwrap();
    assert_eq!(
        keyring_service_for(&sandbox, &default_home),
        format!("lulu-coding-agent:{}", canonical.display())
    );

    // A symlink to the default home, and `..` spellings of it, are the default.
    #[cfg(unix)]
    {
        let link = root.path().join("link-to-default");
        std::os::unix::fs::symlink(&default_home, &link).unwrap();
        assert_eq!(
            keyring_service_for(&link, &default_home),
            agent::credentials::DEFAULT_SERVICE
        );
    }
    let roundabout = default_home.join("..").join(".lulu");
    assert_eq!(
        keyring_service_for(&roundabout, &default_home),
        agent::credentials::DEFAULT_SERVICE
    );

    // A symlink to a sandbox is that sandbox's service.
    #[cfg(unix)]
    {
        let link = root.path().join("link-to-sandbox");
        std::os::unix::fs::symlink(&sandbox, &link).unwrap();
        assert_eq!(
            keyring_service_for(&link, &default_home),
            keyring_service_for(&sandbox, &default_home)
        );
    }
}

/// Two homes, two stores keyed by their services: a key set under home A is
/// invisible to home B, and the default home's key is invisible to both.
#[test]
fn a_key_set_under_one_home_is_invisible_to_another() {
    use std::collections::HashMap;

    let root = tempfile::tempdir().expect("a temp dir");
    let default_home = root.path().join("real").join(".lulu");
    let [a, b] = ["a", "b"].map(|name| {
        let path = root.path().join(name);
        std::fs::create_dir_all(&path).unwrap();
        path
    });
    // The keyring, by service: what `KeyringStore::new(service)` keeps apart.
    let mut keyring: HashMap<String, Arc<MemoryStore>> = HashMap::new();
    let mut store_for = |home: &std::path::Path| -> Arc<MemoryStore> {
        Arc::clone(
            keyring
                .entry(keyring_service_for(home, &default_home))
                .or_insert_with(|| Arc::new(MemoryStore::new())),
        )
    };
    let (default_store, store_a, store_b) =
        (store_for(&default_home), store_for(&a), store_for(&b));
    assert!(!Arc::ptr_eq(&store_a, &store_b) && !Arc::ptr_eq(&store_a, &default_store));
    assert!(Arc::ptr_eq(&store_a, &store_for(&a)), "one home, one store");

    // The user's own key, and the sandbox A's, set through the store each home uses.
    default_store
        .set("provider:Groq", &secret("sk-real"))
        .unwrap();
    store_a.set("provider:Groq", &secret("sk-a")).unwrap();

    // Home B's config names Groq with a key in the keyring: B has none.
    let mut config = Config::default();
    config.providers.insert(
        name("Groq"),
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            has_keyring_secret: true,
            ..Default::default()
        },
    );
    let mut for_b = config.clone();
    let outcome = agent::credentials::hydrate_keys(&mut for_b, store_b.as_ref());
    assert_eq!(outcome.missing, [name("Groq")]);
    assert!(for_b.api_key(&name("Groq")).is_none());

    // A and the default home each see their own.
    let mut for_a = config.clone();
    agent::credentials::hydrate_keys(&mut for_a, store_a.as_ref());
    assert_eq!(
        for_a.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-a"
    );
    let mut for_default = config;
    agent::credentials::hydrate_keys(&mut for_default, default_store.as_ref());
    assert_eq!(
        for_default.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-real"
    );

    // A key saved in B reaches neither.
    store_b.set("provider:Groq", &secret("sk-b")).unwrap();
    assert_eq!(
        store_a
            .get("provider:Groq")
            .unwrap()
            .unwrap()
            .expose_secret(),
        "sk-a"
    );
    assert_eq!(
        default_store
            .get("provider:Groq")
            .unwrap()
            .unwrap()
            .expose_secret(),
        "sk-real"
    );
}

/// The production wiring: the service chosen for the home reaches the store a
/// run reads and writes keys through; the two test switches keep none.
#[test]
fn the_service_of_the_home_reaches_the_store_a_run_uses() {
    let service = "lulu-coding-agent:/x";
    let source = KeySource::from_setting_in(None, service.to_string());
    assert_eq!(source.store.keyring_service(), Some(service));
    assert_eq!(source.run_store().keyring_service(), Some(service));

    for switch in ["memory", "unavailable"] {
        let source = KeySource::from_setting_in(Some(switch), service.to_string());
        assert_eq!(source.store.keyring_service(), None, "{switch}");
        assert_eq!(source.run_store().keyring_service(), None, "{switch}");
    }
}
