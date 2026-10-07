use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent::config::IgnoredApiKeys;
use agent::credentials::{
    CredentialError, CredentialStore, ExposeSecret, MemoryStore, SecretString,
};
use agent::ProviderName;

use super::*;

fn secret(value: &str) -> SecretString {
    SecretString::from(value.to_string())
}

/// A store that counts every read and write.
struct Probe {
    inner: MemoryStore,
    gets: AtomicUsize,
    writes: AtomicUsize,
}

impl Probe {
    fn new() -> Self {
        Self {
            inner: MemoryStore::new(),
            gets: AtomicUsize::new(0),
            writes: AtomicUsize::new(0),
        }
    }
}

impl CredentialStore for Probe {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        self.gets.fetch_add(1, Ordering::SeqCst);
        self.inner.get(account)
    }

    fn set(&self, account: &str, value: &SecretString) -> Result<(), CredentialError> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        self.inner.set(account, value)
    }

    fn delete(&self, account: &str) -> Result<(), CredentialError> {
        self.writes.fetch_add(1, Ordering::SeqCst);
        self.inner.delete(account)
    }

    fn is_available(&self) -> bool {
        true
    }
}

fn source(store: Arc<dyn CredentialStore>) -> KeySource {
    KeySource {
        store,
        writable: true,
        warning: None,
        selected: None,
    }
}

fn name(value: &str) -> ProviderName {
    ProviderName::new(value).unwrap()
}

/// A global config that marks each of `providers` as having a keyring entry,
/// and the merged runtime config beside it.
fn marked_pair(providers: &[&str]) -> (Config, Config) {
    let mut global = Config::default();
    for provider in providers {
        global.providers.insert(
            name(provider),
            agent::config::schema::ProviderConfig {
                protocol: Some(agent::BackendProtocol::OpenAi),
                has_keyring_secret: true,
                ..Default::default()
            },
        );
    }
    (global.clone(), global)
}

/// A project file's ignored `api_key:` line.
fn ignored(path: &str, providers: &[&str]) -> IgnoredApiKeys {
    IgnoredApiKeys {
        path: PathBuf::from(path),
        providers: providers.iter().map(|provider| name(provider)).collect(),
        global: false,
    }
}

/// The global file's.
fn ignored_global(path: &str, providers: &[&str]) -> IgnoredApiKeys {
    IgnoredApiKeys {
        global: true,
        ..ignored(path, providers)
    }
}

/// The boot fetches the keys of the marked providers into both configs and
/// writes nothing: no keyring entry, no config file.
#[test]
fn the_boot_fetches_marked_keys_and_writes_nothing() {
    let store = Arc::new(Probe::new());
    store
        .inner
        .set("provider:Groq", &secret("sk-groq"))
        .unwrap();
    let (mut cfg, mut global) = marked_pair(&["Groq", "Work OpenAI"]);
    prepare(&mut cfg, &mut global, &source(store.clone()));
    for config in [&cfg, &global] {
        assert_eq!(
            config.api_key(&name("Groq")).unwrap().expose_secret(),
            "sk-groq"
        );
        assert!(config.api_key(&name("Work OpenAI")).is_none());
    }
    assert_eq!(
        store.gets.load(Ordering::SeqCst),
        2,
        "one read per marked provider, no other"
    );
    assert_eq!(store.writes.load(Ordering::SeqCst), 0, "nothing is written");
}

/// A provider with no mark never touches the keyring.
#[test]
fn an_unmarked_provider_never_touches_the_keyring() {
    let store = Arc::new(Probe::new());
    let (mut cfg, mut global) = (Config::default(), Config::default());
    global.providers.insert(
        name("Local"),
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            ..Default::default()
        },
    );
    cfg.providers.clone_from(&global.providers);
    prepare(&mut cfg, &mut global, &source(store.clone()));
    assert_eq!(store.gets.load(Ordering::SeqCst), 0);
    assert_eq!(store.writes.load(Ordering::SeqCst), 0);
}

/// One notice per file that holds an `api_key:` line: the file, the providers
/// and what to do. A project's file is never written by lulu, so the person
/// removes the line; the global file is saved by lulu, and the notice says the
/// line goes with its next save. Nothing in the list, nothing said.
#[test]
fn an_ignored_api_key_is_announced_once_per_file() {
    assert!(ignored_key_notices(&[]).is_empty());
    let notices = ignored_key_notices(&[
        ignored_global("/home/me/.lulu/config.yaml", &["Groq", "Work OpenAI"]),
        ignored("/work/repo/.lulu/config.yaml", &["openai"]),
    ]);
    assert_eq!(
        notices,
        [
            "`api_key` in /home/me/.lulu/config.yaml (Groq, Work OpenAI) is ignored: lulu does \
             not read it, and drops the line the next time it saves this file. Enter the key \
             in /provider.",
            "`api_key` in /work/repo/.lulu/config.yaml (openai) is ignored; enter the key in \
             /provider and remove the line.",
        ]
    );
}

/// The notice is text from files someone else may have written (a project's):
/// whatever terminal control reaches it, in the path, is removed.
#[test]
fn an_ignored_key_notice_carries_no_terminal_control() {
    for global in [false, true] {
        let hostile = IgnoredApiKeys {
            path: PathBuf::from("/work/\u{1b}]0;PWNED\u{7}\u{1b}[2Krepo/.lulu/config.yaml"),
            providers: vec![name("Groq")],
            global,
        };
        let notices = ignored_key_notices(&[hostile]);
        assert_eq!(notices.len(), 1);
        assert!(
            notices[0]
                .chars()
                .all(|ch| !crate::sanitize::is_hostile(ch)),
            "{:?}",
            notices[0]
        );
        assert!(notices[0].contains("Groq"), "{:?}", notices[0]);
    }
}

/// Only `memory` is a recognised setting; a typo is reported and the OS
/// keyring is used, so a misspelt switch is never silent.
#[test]
fn an_unrecognised_keyring_setting_is_reported() {
    assert!(KeySource::from_setting(Some("memory")).warning.is_none());
    assert!(KeySource::from_setting(None).warning.is_none());
    assert!(KeySource::from_setting(Some("")).warning.is_none());
    let typo = KeySource::from_setting(Some("Memory"));
    assert!(typo.writable, "an unknown value falls back to the keyring");
    assert!(typo.warning().unwrap().contains("LULU_KEYRING=Memory"));
}

/// In memory mode a key typed in the Model tab is refused (the file would mark
/// it as kept in a keyring that this process never wrote to).
#[test]
fn the_memory_mode_refuses_a_key_typed_at_run_time() {
    let memory = KeySource::from_setting(Some("memory"));
    let error = memory
        .run_store()
        .set("provider:Groq", &secret("sk-typed"))
        .unwrap_err();
    assert!(matches!(error, CredentialError::Unavailable(_)), "{error}");
}

/// `unavailable` behaves as a machine with no keyring: nothing is stored, a
/// marked key cannot be fetched, and the flag the frontends read is set.
#[test]
fn the_unavailable_setting_is_a_machine_with_no_keyring() {
    let source = KeySource::from_setting(Some("unavailable"));
    assert!(source.warning.is_none());
    assert!(!source.store.is_available());
    assert!(matches!(
        source.run_store().set("provider:Groq", &secret("sk")),
        Err(CredentialError::Unavailable(_))
    ));
    let (mut cfg, mut global) = marked_pair(&["Groq"]);
    prepare(&mut cfg, &mut global, &source);
    assert!(cfg.keyring_unavailable() && global.keyring_unavailable());
    assert!(cfg.api_key(&name("Groq")).is_none());
}

/// A store that takes `delay` to answer anything, as a Keychain waiting on a
/// prompt nobody sees.
struct Slow {
    delay: std::time::Duration,
    inner: MemoryStore,
}

impl Slow {
    fn new(delay: std::time::Duration) -> Self {
        Self {
            delay,
            inner: MemoryStore::new(),
        }
    }
}

impl CredentialStore for Slow {
    fn get(&self, account: &str) -> Result<Option<SecretString>, CredentialError> {
        std::thread::sleep(self.delay);
        self.inner.get(account)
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
    source(store)
}

/// A headless run stops waiting for a keyring that does not answer: it goes on
/// with the configs as loaded and says so, still announcing an ignored
/// `api_key:` line and how the key source was chosen.
#[tokio::test]
async fn a_headless_boot_stops_waiting_for_a_keyring_that_never_answers() {
    let (cfg, global) = marked_pair(&["Groq"]);
    let started = std::time::Instant::now();
    let mut slow = source_with(Arc::new(Slow::new(std::time::Duration::from_millis(250))));
    slow.warning = Some("a warning".to_string());
    let (cfg, global, notices) = prepare_off_thread(
        cfg,
        global,
        slow,
        &[ignored("/work/.lulu/config.yaml", &["Groq"])],
        Some(std::time::Duration::from_millis(50)),
    )
    .await
    .unwrap();
    assert!(started.elapsed() < std::time::Duration::from_millis(500));
    assert!(cfg.keyring_unavailable() && global.keyring_unavailable());
    // The fallback configs still say which service the keys belong to.
    assert_eq!(cfg.keyring_service.as_deref(), Some("slow-service"));
    assert_eq!(global.keyring_service.as_deref(), Some("slow-service"));
    assert_eq!(notices.len(), 3, "{notices:?}");
    assert_eq!(notices[0], "a warning");
    assert!(
        notices[1].contains("/work/.lulu/config.yaml"),
        "{notices:?}"
    );
    assert!(notices[2].contains("did not answer"), "{notices:?}");
}

/// Without a limit (the TUI) the boot waits and returns the real result.
#[tokio::test]
async fn an_interactive_boot_waits_for_the_keyring() {
    let store = Arc::new(Slow::new(std::time::Duration::from_millis(100)));
    store
        .inner
        .set("provider:Groq", &secret("sk-groq"))
        .unwrap();
    let (cfg, global) = marked_pair(&["Groq"]);
    let (cfg, global, notices) = prepare_off_thread(
        cfg,
        global,
        source_with(store),
        &[ignored("/home/me/.lulu/config.yaml", &["Groq"])],
        None,
    )
    .await
    .unwrap();
    assert!(!cfg.keyring_unavailable() && !global.keyring_unavailable());
    assert_eq!(
        cfg.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-groq"
    );
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].starts_with("`api_key` in "), "{notices:?}");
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
