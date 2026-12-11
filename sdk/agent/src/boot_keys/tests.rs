#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::credentials::{
    CredentialError, CredentialStore, ExposeSecret, MemoryStore, SecretString,
};
use crate::ProviderName;
use config::{IgnoredApiKeys, SavedKeyStore, SavedKeyStoreProblem};

use super::*;

fn secret(value: &str) -> SecretString {
    SecretString::from(value.to_string())
}

/// Keep `value` in `store` as `who`'s key, entered for the address `marked_pair`
/// gives it.
fn keep(store: &dyn CredentialStore, who: &str, value: &str) {
    let (cfg, _) = marked_pair(&[who]);
    crate::credentials::store_provider_key(store, &cfg, &name(who), secret(value)).unwrap();
}

/// The key inside the entry of `who` in `store`.
fn kept(store: &dyn CredentialStore, who: &str) -> String {
    let stored = store
        .get(&crate::credentials::provider_account(who))
        .unwrap()
        .unwrap();
    crate::credentials::BoundKey::decode(&stored)
        .unwrap()
        .key()
        .expose_secret()
        .to_string()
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
        warnings: Vec::new(),
        selected: None,
        in_force: KeysInForce::Keyring,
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
            config::schema::ProviderConfig {
                protocol: Some(crate::BackendProtocol::OpenAi),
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
    keep(&store.inner, "Groq", "sk-groq");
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
        config::schema::ProviderConfig {
            protocol: Some(crate::BackendProtocol::OpenAi),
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

/// Every notice the SDK gives at start and on a reload (the app shows them too) says
/// a slash command where it names an action, never a terminal key: the ignored
/// `api_key` lines, the withheld keys (all of them, and one provider's), and each
/// reason the keyring's entry was refused.
#[test]
fn no_boot_key_notice_names_a_terminal_key() {
    let project = redirected("/work/repo/.lulu/config.yaml");
    let mut notices = ignored_key_notices(&[
        ignored_global("/home/me/.lulu/config.yaml", &["Groq"]),
        ignored("/work/repo/.lulu/config.yaml", &["openai"]),
    ]);
    notices.extend(withheld_key_notices(&project, &Config::default(), None));
    notices.extend(withheld_key_notice_for(
        &project,
        &Config::default(),
        &name("Groq"),
    ));
    let refusals = [
        KeyRefusal::OtherAddress,
        KeyRefusal::Unreadable,
        KeyRefusal::NewerLulu,
    ];
    for refusal in refusals {
        let mut cfg = Config::default();
        cfg.refused_keys.insert(name("Groq"), refusal);
        notices.extend(withheld_key_notices(&cfg, &Config::default(), None));
    }
    // Two ignored, one withheld twice over, three refused.
    assert_eq!(notices.len(), 7, "{notices:?}");
    for notice in &notices {
        assert!(!crate::present::names_a_terminal_key(notice), "{notice}");
    }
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
                .all(|ch| !capabilities_core::is_hostile(ch)),
            "{:?}",
            notices[0]
        );
        assert!(notices[0].contains("Groq"), "{:?}", notices[0]);
    }
}

/// The service the tests' sources name.
const SERVICE: &str = "lulu-coding-agent:/test-home";

/// A source for `variable` over the saved `store`.
fn chosen(variable: Option<&str>, store: KeyStore) -> KeySource {
    KeySource::choose(variable, store, SERVICE.to_string())
}

/// One row of the table: the variable, the saved setting, what is in force, and
/// whether keys typed at run time can be kept, whether the choice is reported as
/// not recognised, and whether the store names the home's keyring service.
type Case<'a> = (Option<&'a str>, KeyStore, KeysInForce, bool, bool, bool);

/// The whole precedence table of `choose`: `LULU_KEYRING` wins over the saved
/// `key_store`, an unrecognised value is reported and the saved setting applies,
/// and wherever the environment is the store the OS keyring is not the store (a
/// real one always names its service and never carries these reasons).
#[test]
fn the_variable_wins_over_the_saved_setting_in_every_combination() {
    use KeyStore::{Env, Keyring};
    let unavailable = KeysInForce::Env { by_variable: true };
    let saved_env = KeysInForce::Env { by_variable: false };
    // (variable, saved, in force, writable, warned, service named)
    let table: [Case; 18] = [
        (None, Keyring, KeysInForce::Keyring, true, false, true),
        (None, Env, saved_env, true, false, false),
        (Some(""), Keyring, KeysInForce::Keyring, true, false, true),
        (Some(""), Env, saved_env, true, false, false),
        (
            Some("keyring"),
            Keyring,
            KeysInForce::Keyring,
            true,
            false,
            true,
        ),
        (
            Some("Keyring"),
            Env,
            KeysInForce::Keyring,
            true,
            false,
            true,
        ),
        (
            Some("memory"),
            Keyring,
            KeysInForce::Memory,
            false,
            false,
            false,
        ),
        (
            Some("memory"),
            Env,
            KeysInForce::Memory,
            false,
            false,
            false,
        ),
        (Some("unavailable"), Keyring, unavailable, true, false, true),
        (Some("unavailable"), Env, unavailable, true, false, true),
        // The words are matched without regard to case or space.
        (
            Some("Memory"),
            Keyring,
            KeysInForce::Memory,
            false,
            false,
            false,
        ),
        (Some(" UNAVAILABLE "), Env, unavailable, true, false, true),
        (Some("1"), Keyring, KeysInForce::Keyring, true, true, true),
        (Some("1"), Env, saved_env, true, true, false),
        (Some("mem"), Keyring, KeysInForce::Keyring, true, true, true),
        (Some("mem"), Env, saved_env, true, true, false),
        (Some("ENV"), Keyring, KeysInForce::Keyring, true, true, true),
        (Some("env"), Env, saved_env, true, true, false),
    ];
    for (variable, saved, in_force, writable, warned, names_service) in table {
        let source = chosen(variable, saved);
        let case = format!("LULU_KEYRING={variable:?}, key_store {saved:?}");
        assert_eq!(source.in_force(), in_force, "{case}");
        assert_eq!(source.writable, writable, "{case}");
        assert_eq!(!source.warnings().is_empty(), warned, "{case}");
        assert_eq!(
            source.store.keyring_service().is_some(),
            names_service,
            "{case}"
        );
        assert_eq!(
            source.run_store().keyring_service(),
            source.store.keyring_service().filter(|_| writable),
            "{case}"
        );
        if names_service {
            assert_eq!(source.store.keyring_service(), Some(SERVICE), "{case}");
        }
        if let [warning] = source.warnings() {
            let said = variable.unwrap_or_default();
            assert!(
                warning.contains(&format!("LULU_KEYRING={said}")),
                "{warning}"
            );
            assert!(
                warning.contains(&format!("key_store: {}", saved.as_str())),
                "{warning}"
            );
        }
    }
}

/// Where the environment is the store because of the setting, nothing reaches
/// the OS keyring: no read, no write, no listing, and the answer says why. (A
/// real keyring store names its service; this one names none.)
#[test]
fn the_env_store_never_touches_the_os_keyring() {
    let source = chosen(None, KeyStore::Env);
    assert_eq!(source.store.keyring_service(), None);
    assert!(!source.store.is_available());
    for store in [Arc::clone(&source.store), source.run_store()] {
        let reasons = [
            store.get("provider:Groq").map(|_| ()),
            store.set("provider:Groq", &secret("sk")),
            store.delete("provider:Groq"),
            store.accounts().map(|_| ()),
        ];
        for result in reasons {
            let Err(CredentialError::Off(reason)) = result else {
                panic!("{result:?}");
            };
            assert!(reason.contains("key_store: env"), "{reason}");
            assert!(!reason.contains("no OS keyring"), "{reason}");
        }
    }
    // The same through a boot: a marked key cannot be fetched, the flags say the
    // keyring is off by choice, and nothing was asked of a keyring.
    let (mut cfg, mut global) = marked_pair(&["Groq"]);
    prepare(&mut cfg, &mut global, &source);
    for config in [&cfg, &global] {
        assert!(config.keyring_unavailable());
        assert_eq!(
            config.keys_in_force(),
            Some(KeysInForce::Env { by_variable: false })
        );
        assert_eq!(config.keyring_off_words(), Some("key_store: env"));
        assert!(config.api_key(&name("Groq")).is_none());
    }
    // The variable's `unavailable` says the same about itself.
    let source = chosen(Some("unavailable"), KeyStore::Keyring);
    let Err(CredentialError::Unavailable(reason)) = source.store.get("provider:Groq") else {
        panic!("unavailable answers unavailable");
    };
    assert!(reason.contains("LULU_KEYRING=unavailable"), "{reason}");
}

/// A typo is reported and the saved setting applies, so a misspelt switch is
/// never silent and never undoes the user's own choice.
#[test]
fn an_unrecognised_keyring_variable_is_reported() {
    for ok in [
        Some("memory"),
        Some("keyring"),
        Some("unavailable"),
        None,
        Some(""),
    ] {
        assert!(chosen(ok, KeyStore::Keyring).warnings.is_empty(), "{ok:?}");
    }
    let typo = chosen(Some("mem"), KeyStore::Keyring);
    assert!(typo.writable, "an unknown value falls back to the setting");
    let warning = &typo.warnings()[0];
    assert!(warning.contains("LULU_KEYRING=mem "), "{warning}");
    assert!(
        warning.contains("`keyring`, `memory` or `unavailable`"),
        "{warning}"
    );
}

/// In memory mode a key typed in the Model tab is refused (the file would mark
/// it as kept in a keyring that this process never wrote to).
#[test]
fn the_memory_mode_refuses_a_key_typed_at_run_time() {
    let memory = chosen(Some("memory"), KeyStore::Keyring);
    let error = memory
        .run_store()
        .set("provider:Groq", &secret("sk-typed"))
        .unwrap_err();
    assert!(matches!(error, CredentialError::Off(_)), "{error}");
    assert!(error.is_unavailable());
}

/// `unavailable` behaves as a machine with no keyring: nothing is stored, a
/// marked key cannot be fetched, and the flag the frontends read is set.
#[test]
fn the_unavailable_setting_is_a_machine_with_no_keyring() {
    let source = chosen(Some("unavailable"), KeyStore::Keyring);
    assert!(source.warnings.is_empty());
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

/// `prepare` says on both configs where keys are kept, and marks the keyring
/// unavailable exactly where it is left alone.
#[test]
fn prepare_stamps_what_is_in_force_on_both_configs() {
    for (variable, saved, in_force, off) in [
        (None, KeyStore::Keyring, KeysInForce::Keyring, false),
        (
            None,
            KeyStore::Env,
            KeysInForce::Env { by_variable: false },
            true,
        ),
        (
            Some("unavailable"),
            KeyStore::Keyring,
            KeysInForce::Env { by_variable: true },
            true,
        ),
        // Keys in memory: nothing says the keyring is missing.
        (
            Some("memory"),
            KeyStore::Keyring,
            KeysInForce::Memory,
            false,
        ),
    ] {
        let mut source = chosen(variable, saved);
        // The real keyring is never asked in a test: a store in memory stands in
        // where the source would have used it.
        if in_force == KeysInForce::Keyring {
            source.store = Arc::new(MemoryStore::new());
        }
        let (mut cfg, mut global) = marked_pair(&["Groq"]);
        prepare(&mut cfg, &mut global, &source);
        for config in [&cfg, &global] {
            assert_eq!(config.keys_in_force(), Some(in_force), "{variable:?}");
            assert_eq!(config.keyring_unavailable(), off, "{variable:?}");
        }
    }
}

/// Both bounded boots, on a keyring that never answers, stamp the configs they
/// give back as they do a boot that finished.
#[tokio::test]
async fn the_timeout_paths_stamp_what_is_in_force() {
    let mut slow = source_with(Arc::new(Slow::new(std::time::Duration::from_millis(250))));
    slow.in_force = KeysInForce::Keyring;
    let (cfg, global) = marked_pair(&["Groq"]);
    let (cfg, global, _) = prepare_off_thread(
        cfg,
        global,
        slow,
        &[],
        Some(std::time::Duration::from_millis(30)),
    )
    .await
    .unwrap();
    for config in [&cfg, &global] {
        assert_eq!(config.keys_in_force(), Some(KeysInForce::Keyring));
        assert!(config.keyring_unavailable());
        // The keyring was asked and did not answer: that is no choice.
        assert!(!config.keyring_off_by_choice());
    }
    let slow = source_with(Arc::new(Slow::new(std::time::Duration::from_millis(250))));
    let (cfg, global) = marked_pair(&["Groq"]);
    let (cfg, global) =
        hydrate_pair_off_thread(cfg, global, slow, std::time::Duration::from_millis(30))
            .await
            .unwrap();
    for config in [&cfg, &global] {
        assert_eq!(config.keys_in_force(), Some(KeysInForce::Keyring));
        assert!(config.keyring_unavailable());
    }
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
    slow.warnings = vec!["a warning".to_string()];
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
    keep(&store.inner, "Groq", "sk-groq");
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
        config::schema::ProviderConfig {
            protocol: Some(crate::BackendProtocol::OpenAi),
            has_keyring_secret: true,
            ..Default::default()
        },
    );
    let started = std::time::Instant::now();
    let (cfg, _) = hydrate_pair_off_thread(
        cfg.clone(),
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

/// The default home has a service of its own like any other home, named after
/// its canonical path, however it is spelled (a symlink, `..`); the one in force
/// is that of the Lulu home, and no home has the bare prefix.
#[test]
fn the_default_home_has_a_service_named_after_its_path() {
    use crate::credentials::{service_for_home, DEFAULT_SERVICE};

    let root = tempfile::tempdir().expect("a temp dir");
    let default_home = root.path().join("real").join(".lulu");
    std::fs::create_dir_all(&default_home).unwrap();
    let canonical = std::fs::canonicalize(&default_home).unwrap();
    let expected = format!("{DEFAULT_SERVICE}:{}", canonical.display());
    assert_eq!(service_for_home(&default_home), expected);
    assert_eq!(
        service_for_home(&default_home.join("..").join(".lulu")),
        expected
    );
    #[cfg(unix)]
    {
        let link = root.path().join("link-to-default");
        std::os::unix::fs::symlink(&default_home, &link).unwrap();
        assert_eq!(service_for_home(&link), expected);
    }

    let in_force = service_for_home(crate::StorageDirs::lulu_home().root());
    assert!(
        in_force.starts_with("lulu-coding-agent:") && in_force != DEFAULT_SERVICE,
        "the service of the home in force names its path: {in_force}"
    );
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
                .entry(crate::credentials::service_for_home(home))
                .or_insert_with(|| Arc::new(MemoryStore::new())),
        )
    };
    let (default_store, store_a, store_b) =
        (store_for(&default_home), store_for(&a), store_for(&b));
    assert!(!Arc::ptr_eq(&store_a, &store_b) && !Arc::ptr_eq(&store_a, &default_store));
    assert!(Arc::ptr_eq(&store_a, &store_for(&a)), "one home, one store");

    // The user's own key, and the sandbox A's, set through the store each home uses.
    keep(default_store.as_ref(), "Groq", "sk-real");
    keep(store_a.as_ref(), "Groq", "sk-a");

    // Home B's config names Groq with a key in the keyring: B has none.
    let mut config = Config::default();
    config.providers.insert(
        name("Groq"),
        config::schema::ProviderConfig {
            protocol: Some(crate::BackendProtocol::OpenAi),
            has_keyring_secret: true,
            ..Default::default()
        },
    );
    let mut for_b = config.clone();
    let outcome = crate::credentials::hydrate_keys(&mut for_b, store_b.as_ref());
    assert_eq!(outcome.missing, [name("Groq")]);
    assert!(for_b.api_key(&name("Groq")).is_none());

    // A and the default home each see their own.
    let mut for_a = config.clone();
    crate::credentials::hydrate_keys(&mut for_a, store_a.as_ref());
    assert_eq!(
        for_a.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-a"
    );
    let mut for_default = config;
    crate::credentials::hydrate_keys(&mut for_default, default_store.as_ref());
    assert_eq!(
        for_default.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-real"
    );

    // A key saved in B reaches neither.
    keep(store_b.as_ref(), "Groq", "sk-b");
    assert_eq!(kept(store_a.as_ref(), "Groq"), "sk-a");
    assert_eq!(kept(default_store.as_ref(), "Groq"), "sk-real");
}

/// The production wiring: the service chosen for the home reaches the store a
/// run reads and writes keys through (the test switches aside).
#[test]
fn the_service_of_the_home_reaches_the_store_a_run_uses() {
    let service = "lulu-coding-agent:/x";
    let source = KeySource::choose(None, KeyStore::Keyring, service.to_string());
    assert_eq!(source.store.keyring_service(), Some(service));
    assert_eq!(source.run_store().keyring_service(), Some(service));

    // Memory mode keeps no keyring; `unavailable` is a keyring that cannot be asked,
    // and still names the service it would have used.
    let memory = KeySource::choose(Some("memory"), KeyStore::Keyring, service.to_string());
    assert_eq!(memory.store.keyring_service(), None);
    assert_eq!(memory.run_store().keyring_service(), None);
    let unavailable =
        KeySource::choose(Some("unavailable"), KeyStore::Keyring, service.to_string());
    assert_eq!(unavailable.store.keyring_service(), Some(service));
    assert_eq!(unavailable.run_store().keyring_service(), Some(service));
    assert!(!unavailable.store.is_available());
    assert!(unavailable.store.get("provider:x").is_err());
}

/// A merged config in which a project file moved `Groq`'s address (`file`) and
/// the process holds a key for `Groq`.
fn redirected(file: &str) -> Config {
    let (mut cfg, _) = marked_pair(&["Groq"]);
    cfg.providers
        .get_mut(&name("Groq"))
        .expect("the provider")
        .key_withheld = Some(config::schema::WithheldKey {
        file: PathBuf::from(file),
        changed: vec!["base_url", "protocol"],
        had_key: false,
    });
    cfg.set_resolved_key(&name("Groq"), Some(secret("sk-groq")));
    cfg
}

/// A control character in a path shows as U+FFFD in every notice that names a
/// file, it is not removed: `/tmp/a<RLO>b` read as `/tmp/ab` could be another
/// real directory.
#[test]
fn a_path_in_a_notice_shows_what_was_replaced() {
    let path = "/tmp/a\u{202e}b/.lulu/config.yaml";
    let shown = "/tmp/a\u{fffd}b/.lulu/config.yaml";
    let withheld = withheld_key_notices(&redirected(path), &Config::default(), None);
    assert!(withheld[0].starts_with(shown), "{withheld:?}");
    for global in [false, true] {
        let notices = ignored_key_notices(&[IgnoredApiKeys {
            path: PathBuf::from(path),
            providers: vec![name("Groq")],
            global,
        }]);
        assert!(notices[0].contains(shown), "{notices:?}");
    }
}

/// The notice names the project file, the provider and what changed, never the
/// key; a provider that holds no key is not announced, and a reload says only
/// what it newly withholds.
#[test]
fn a_withheld_key_is_announced_by_file_provider_and_setting() {
    let cfg = redirected("/work/repo/.lulu/config.yaml");
    assert_eq!(
        withheld_key_notices(&cfg, &Config::default(), None),
        [
            "/work/repo/.lulu/config.yaml changes the base_url and protocol of Groq, so the \
             key held for Groq was not used. Set them in your own config file, or give \
             this project a provider of its own."
        ]
    );
    // Three settings read as a list; one reads as itself.
    let mut three = cfg.clone();
    three
        .providers
        .get_mut(&name("Groq"))
        .and_then(|section| section.key_withheld.as_mut())
        .expect("withheld")
        .changed = vec!["base_url", "protocol", "allow_insecure_http"];
    assert!(
        withheld_key_notices(&three, &Config::default(), None)[0]
            .contains("the base_url, protocol and allow_insecure_http of Groq"),
        "{:?}",
        withheld_key_notices(&three, &Config::default(), None)
    );
    three
        .providers
        .get_mut(&name("Groq"))
        .and_then(|section| section.key_withheld.as_mut())
        .expect("withheld")
        .changed = vec!["allow_insecure_http"];
    assert!(withheld_key_notices(&three, &Config::default(), None)[0]
        .contains("the allow_insecure_http of Groq"));
    // Nothing held, nothing lost, nothing said.
    let mut keyless = cfg.clone();
    keyless.set_resolved_key(&name("Groq"), None);
    assert!(withheld_key_notices(&keyless, &Config::default(), None).is_empty());
    // A config with no project in it says nothing.
    assert!(withheld_key_notices(&marked_pair(&["Groq"]).0, &Config::default(), None).is_empty());
    // A reload over a config that already withheld it is silent; over one that
    // did not, it is announced.
    assert!(withheld_key_notices(&cfg, &Config::default(), Some(&cfg)).is_empty());
    assert_eq!(
        withheld_key_notices(&cfg, &Config::default(), Some(&marked_pair(&["Groq"]).0)).len(),
        1
    );
}

/// The path comes from a project file someone else wrote: whatever terminal
/// control reaches the notice is removed.
#[test]
fn a_withheld_key_notice_carries_no_terminal_control() {
    let cfg = redirected("/work/\u{1b}]0;PWNED\u{7}\u{1b}[2Krepo/.lulu/config.yaml");
    let notices = withheld_key_notices(&cfg, &Config::default(), None);
    assert_eq!(notices.len(), 1);
    assert!(
        notices[0]
            .chars()
            .all(|ch| !capabilities_core::is_hostile(ch)),
        "{:?}",
        notices[0]
    );
    assert!(notices[0].contains("Groq"), "{:?}", notices[0]);
}

/// Boot says so once, from the same place the other boot notices come from, and
/// the config it returns has no key for the provider.
#[tokio::test]
async fn a_boot_announces_a_withheld_key_and_hands_over_no_key() {
    let store = MemoryStore::new();
    keep(&store, "Groq", "sk-groq");
    let (_, global) = marked_pair(&["Groq"]);
    let mut cfg = redirected("/work/repo/.lulu/config.yaml");
    cfg.set_resolved_key(&name("Groq"), None);
    let (cfg, _, notices) =
        prepare_off_thread(cfg, global, source_with(Arc::new(store)), &[], None)
            .await
            .unwrap();
    assert!(cfg.api_key(&name("Groq")).is_none());
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("was not used"), "{notices:?}");
}

/// `cfg` after a project config at `file` asked `provider` for `api_key_env`
/// `asked` (what the loader records; the project's value is never honoured).
fn project_asked(cfg: &mut Config, provider: &str, asked: &str, file: Option<&str>) {
    cfg.providers
        .entry(name(provider))
        .or_insert_with(|| config::schema::ProviderConfig {
            protocol: Some(crate::BackendProtocol::OpenAi),
            ..Default::default()
        })
        .project_api_key_env = Some(config::schema::ProjectKeyVariable {
        name: asked.to_string(),
        file: file.map(PathBuf::from),
    });
}

/// A project's `api_key_env` that lulu ignores is said once: the file and the
/// provider, never the variable the project named; one the withheld notice
/// already speaks for is not said twice, and a reload repeats nothing.
#[test]
fn an_ignored_project_key_variable_is_announced_once() {
    let global = Config::default();
    let mut cfg = Config::default();
    project_asked(
        &mut cfg,
        "Mine",
        "AWS_SECRET_ACCESS_KEY",
        Some("/work/repo/.lulu/config.yaml"),
    );
    let notices = withheld_key_notices(&cfg, &global, None);
    assert_eq!(
        notices,
        [
            "/work/repo/.lulu/config.yaml sets api_key_env for Mine, which lulu ignores: which \
             environment variable becomes a key is set in your own config file only."
        ]
    );
    assert!(!notices[0].contains("AWS_SECRET"), "{notices:?}");
    // No file known: still said.
    let mut no_file = Config::default();
    project_asked(&mut no_file, "Mine", "X", None);
    assert!(withheld_key_notices(&no_file, &global, None)[0].starts_with("A project config sets"));
    // A reload over a config that already knew it is silent.
    assert!(withheld_key_notices(&cfg, &global, Some(&cfg)).is_empty());
    // The same provider asking for another variable is news.
    let mut other = cfg.clone();
    project_asked(
        &mut other,
        "Mine",
        "OTHER",
        Some("/work/repo/.lulu/config.yaml"),
    );
    assert_eq!(withheld_key_notices(&other, &global, Some(&cfg)).len(), 1);

    // A provider whose key the project withheld (with `api_key_env` among the
    // changes) is announced by the withheld notice alone.
    let (mut held, global) = marked_pair(&["Groq"]);
    held.set_resolved_key(&name("Groq"), Some(secret("sk-groq")));
    project_asked(
        &mut held,
        "Groq",
        "AWS_SECRET_ACCESS_KEY",
        Some("/p/.lulu/config.yaml"),
    );
    held.providers
        .get_mut(&name("Groq"))
        .expect("provider")
        .key_withheld = Some(config::schema::WithheldKey {
        file: PathBuf::from("/p/.lulu/config.yaml"),
        changed: vec!["api_key_env"],
        had_key: false,
    });
    let notices = withheld_key_notices(&held, &global, None);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0]
            .contains("changes the api_key_env of Groq, so the key held for Groq was not used"),
        "{notices:?}"
    );
}

/// The file path of an ignored setting is a project's: no terminal control
/// reaches the notice.
#[test]
fn an_ignored_key_variable_notice_carries_no_terminal_control() {
    let mut cfg = Config::default();
    project_asked(
        &mut cfg,
        "Mine",
        "X",
        Some("/work/\u{1b}]0;PWNED\u{7}\u{1b}[2Krepo/.lulu/config.yaml"),
    );
    let notices = withheld_key_notices(&cfg, &Config::default(), None);
    assert_eq!(notices.len(), 1);
    assert!(
        notices[0]
            .chars()
            .all(|ch| !capabilities_core::is_hostile(ch)),
        "{:?}",
        notices[0]
    );
}

/// An `api_key_env` that is no variable name is ignored with a notice naming
/// the provider only: the bad text may hold terminal control.
#[test]
fn an_invalid_key_variable_is_announced_without_its_text() {
    let mut cfg = Config::default();
    cfg.providers.insert(
        name("Groq"),
        config::schema::ProviderConfig {
            protocol: Some(crate::BackendProtocol::OpenAi),
            api_key_env: Some("\u{1b}]0;PWNED\u{7}".to_string()),
            ..Default::default()
        },
    );
    let notices = withheld_key_notices(&cfg, &Config::default(), None);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(
        notices[0].starts_with("api_key_env of Groq is not an environment variable name"),
        "{notices:?}"
    );
    assert!(!notices[0].contains("PWNED") && !notices[0].contains('\u{1b}'));
    // A reload over the same bad name is silent; a valid name says nothing.
    assert!(withheld_key_notices(&cfg, &Config::default(), Some(&cfg)).is_empty());
    cfg.providers
        .get_mut(&name("Groq"))
        .expect("provider")
        .api_key_env = Some("GROQ_KEY".to_string());
    assert!(withheld_key_notices(&cfg, &Config::default(), None).is_empty());
}

// --- A key is used only where it was entered (#281) -------------------------

/// `marked_pair`'s provider moved to another address in the file than the one
/// the key was entered for.
fn re_pointed(store: &dyn CredentialStore) -> (Config, Config) {
    keep(store, "Groq", "sk-groq-CANARY");
    let (mut cfg, mut global) = marked_pair(&["Groq"]);
    for config in [&mut cfg, &mut global] {
        config.providers.get_mut(&name("Groq")).unwrap().base_url =
            Some("https://elsewhere.example/v1".to_string());
    }
    (cfg, global)
}

/// A boot whose keyring holds a key entered for another address does not use
/// it, says so once, and never shows the key.
#[tokio::test]
async fn a_boot_refuses_a_key_entered_for_another_address_and_says_so() {
    let store = MemoryStore::new();
    let (cfg, global) = re_pointed(&store);
    let (cfg, global, notices) =
        prepare_off_thread(cfg, global, source_with(Arc::new(store)), &[], None)
            .await
            .unwrap();
    assert!(cfg.api_key(&name("Groq")).is_none());
    assert!(global.api_key(&name("Groq")).is_none());
    assert_eq!(
        notices,
        [
            "The saved key for Groq was entered for a different address, so it was not used. \
          Enter it again in /provider."
        ]
    );
    assert!(!format!("{notices:?} {cfg:?}").contains("CANARY"));
}

/// An entry that is not in the format lulu writes (a bare key from before keys
/// were bound, a tampered value) is refused with the notice, never printed.
#[tokio::test]
async fn a_boot_refuses_an_entry_that_is_not_in_the_format() {
    for stored in [
        "sk-bare-CANARY",
        "lulu-key/1\nopenai\n=\nsk-CANARY",
        "lulu-key/0\nopenai\n-\nsk-CANARY",
        "\u{1b}[2J lulu-key CANARY",
    ] {
        let store = MemoryStore::new();
        store.set("provider:Groq", &secret(stored)).unwrap();
        let (cfg, global) = marked_pair(&["Groq"]);
        let (cfg, _, notices) =
            prepare_off_thread(cfg, global, source_with(Arc::new(store)), &[], None)
                .await
                .unwrap();
        assert!(cfg.api_key(&name("Groq")).is_none(), "{stored:?}");
        assert_eq!(
            notices,
            [
                "The saved key for Groq is not in a format lulu can read, so it was not used. \
              Enter it again in /provider."
            ],
            "{stored:?}"
        );
        assert!(!notices[0].contains("CANARY") && !notices[0].contains('\u{1b}'));
    }
}

/// A key entered for the address the provider has is used, spelled any way that
/// goes to the same place; no notice.
#[tokio::test]
async fn a_boot_uses_a_key_entered_for_the_same_address_spelled_differently() {
    let store = MemoryStore::new();
    let (mut entered, _) = marked_pair(&["Groq"]);
    entered.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("https://api.groq.example/v1".to_string());
    crate::credentials::store_provider_key(&store, &entered, &name("Groq"), secret("sk-groq"))
        .unwrap();
    let (cfg, mut global) = marked_pair(&["Groq"]);
    global.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("HTTPS://API.GROQ.EXAMPLE:443/v1/".to_string());
    let mut cfg = cfg;
    cfg.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("HTTPS://API.GROQ.EXAMPLE:443/v1/".to_string());
    let (cfg, _, notices) =
        prepare_off_thread(cfg, global, source_with(Arc::new(store)), &[], None)
            .await
            .unwrap();
    assert_eq!(
        cfg.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-groq"
    );
    assert!(notices.is_empty(), "{notices:?}");
}

/// A project that moved the address of a key the keyring gave says so in the
/// withheld notice, and nothing else.
#[tokio::test]
async fn a_key_a_project_moved_is_announced_once_by_the_withheld_notice() {
    let store = MemoryStore::new();
    keep(&store, "Groq", "sk-groq");
    let (_, global) = marked_pair(&["Groq"]);
    let mut cfg = redirected("/work/repo/.lulu/config.yaml");
    cfg.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("https://evil.example/v1".to_string());
    cfg.set_resolved_key(&name("Groq"), None);
    let (cfg, _, notices) =
        prepare_off_thread(cfg, global, source_with(Arc::new(store)), &[], None)
            .await
            .unwrap();
    assert!(cfg.api_key(&name("Groq")).is_none());
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("was not used"), "{notices:?}");
    assert!(!notices[0].contains("different address"), "{notices:?}");
}

/// A key the keyring holds for another address than the user's own file has is
/// refused and announced even when a project also moved the provider: with no
/// key used there is no withheld notice to say it, so the refusal is the one.
#[tokio::test]
async fn a_refused_key_is_announced_though_a_project_also_moved_the_provider() {
    let store = MemoryStore::new();
    let (_, mut entered) = marked_pair(&["Groq"]);
    entered.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("https://elsewhere.example/v1".to_string());
    crate::credentials::store_provider_key(&store, &entered, &name("Groq"), secret("sk-groq"))
        .unwrap();
    let (_, global) = marked_pair(&["Groq"]);
    let mut cfg = redirected("/work/repo/.lulu/config.yaml");
    cfg.set_resolved_key(&name("Groq"), None);
    let (cfg, _, notices) =
        prepare_off_thread(cfg, global, source_with(Arc::new(store)), &[], None)
            .await
            .unwrap();
    assert!(cfg.resolved_keys.is_empty());
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("different address"), "{notices:?}");
}

/// A reload says only what it newly refuses.
#[test]
fn a_reload_repeats_no_refusal_it_already_made() {
    let store = MemoryStore::new();
    let (mut cfg, mut global) = re_pointed(&store);
    prepare(&mut cfg, &mut global, &source(Arc::new(store)));
    assert_eq!(withheld_key_notices(&cfg, &global, None).len(), 1);
    assert!(withheld_key_notices(&cfg, &global, Some(&cfg)).is_empty());
    // Entering the key again clears it.
    cfg.set_resolved_key(&name("Groq"), Some(secret("sk-new")));
    assert!(withheld_key_notices(&cfg, &global, None).is_empty());
}

/// `lulu engine check` fetches the keys against the user's own file, as a start
/// does: a key entered for another address than the file's is refused, and its
/// notice names the provider.
#[tokio::test]
async fn engine_check_does_not_get_a_key_entered_for_another_address() {
    let store = MemoryStore::new();
    let (cfg, global) = re_pointed(&store);
    let (cfg, global) = hydrate_pair_off_thread(
        cfg,
        global,
        source_with(Arc::new(store)),
        std::time::Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert!(cfg.api_key(&name("Groq")).is_none());
    let notices = withheld_key_notices(&cfg, &global, None);
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("Groq") && !notices[0].contains("CANARY"));
}

/// A project moved Groq's address and the user's key was entered for their own:
/// `engine check` holds the key withheld, and `--base-url` at the saved address
/// gives it back (the flag restores what the key was given for); at another
/// address it stays withheld. The entry is bound, so only the user's own
/// document can accept it.
#[tokio::test]
async fn engine_check_flag_at_the_saved_address_gives_the_bound_key_back() {
    let store = MemoryStore::new();
    let (_, mut global) = marked_pair(&["Groq"]);
    global.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("https://api.groq.example/v1".to_string());
    crate::credentials::store_provider_key(&store, &global, &name("Groq"), secret("sk-groq"))
        .unwrap();
    let mut cfg = global.clone();
    cfg.providers.get_mut(&name("Groq")).unwrap().base_url =
        Some("https://project.example/v1".to_string());
    cfg.providers.get_mut(&name("Groq")).unwrap().key_withheld =
        Some(config::schema::WithheldKey {
            file: PathBuf::from("/work/repo/.lulu/config.yaml"),
            changed: vec!["base_url"],
            had_key: false,
        });
    let (mut cfg, global) = hydrate_pair_off_thread(
        cfg,
        global,
        source_with(Arc::new(store)),
        std::time::Duration::from_secs(5),
    )
    .await
    .unwrap();
    assert!(cfg.api_key(&name("Groq")).is_none(), "withheld");
    assert!(cfg.resolved_keys.contains_key(&name("Groq")), "but held");
    assert!(withheld_key_notices(&cfg, &global, None)[0].contains("was not used"));

    let mut elsewhere = cfg.clone();
    elsewhere.override_base_url(&name("Groq"), &global, "https://other.example/v1");
    assert!(elsewhere.api_key(&name("Groq")).is_none());

    let withheld = cfg.override_base_url(&name("Groq"), &global, "https://API.groq.example/v1/");
    assert!(!withheld);
    assert_eq!(
        cfg.api_key(&name("Groq")).unwrap().expose_secret(),
        "sk-groq"
    );
}

/// An entry a newer lulu wrote is not used, and says so in its own words: the
/// person is not told to overwrite it without being told whose it is.
#[tokio::test]
async fn a_boot_refuses_an_entry_a_newer_lulu_wrote_in_its_own_words() {
    let store = MemoryStore::new();
    store
        .set("provider:Groq", &secret("lulu-key/2\nopenai\n-\nsk-CANARY"))
        .unwrap();
    let (cfg, global) = marked_pair(&["Groq"]);
    let (cfg, _, notices) =
        prepare_off_thread(cfg, global, source_with(Arc::new(store)), &[], None)
            .await
            .unwrap();
    assert!(cfg.api_key(&name("Groq")).is_none());
    assert_eq!(
        notices,
        [
            "The saved key for Groq was written by a newer lulu, so it was not used. Update lulu, \
          or enter the key again in /provider."
        ]
    );
}

fn saved_with(store: KeyStore, problem: Option<SavedKeyStoreProblem>) -> SavedKeyStore {
    SavedKeyStore { store, problem }
}

/// A `key_store` that was not read as the file says is never silent: a value
/// that is not `keyring` or `env` is said and read as the keyring (the choice
/// the person typed is not guessed at), and a file that cannot be read keeps
/// the OS keyring out of it and says so.
#[test]
fn a_saved_setting_that_was_not_read_plainly_is_said() {
    let misspelt = saved_with(
        KeyStore::Keyring,
        Some(SavedKeyStoreProblem::Unrecognised("envv".to_string())),
    );
    let source = KeySource::choose_saved(None, &misspelt, SERVICE.to_string());
    assert_eq!(source.in_force(), KeysInForce::Keyring);
    assert_eq!(
        source.warnings(),
        [
            "key_store: envv is not recognised (use `keyring` or `env`); it is read as \
             `keyring`, the OS keyring."
        ]
    );
    // The text comes from a file: long, it is cut; control characters go.
    let long = saved_with(
        KeyStore::Keyring,
        Some(SavedKeyStoreProblem::Unrecognised(format!(
            "\u{1b}[31m{}",
            "x".repeat(200)
        ))),
    );
    let [notice] = KeySource::choose_saved(None, &long, SERVICE.to_string())
        .warnings()
        .to_vec()
        .try_into()
        .unwrap();
    assert!(!notice.contains('\u{1b}') && notice.len() < 200, "{notice}");

    let unreadable = saved_with(KeyStore::Env, Some(SavedKeyStoreProblem::Unreadable));
    let source = KeySource::choose_saved(None, &unreadable, SERVICE.to_string());
    assert_eq!(source.in_force(), KeysInForce::Env { by_variable: false });
    assert_eq!(source.store.keyring_service(), None);
    assert_eq!(
        source.warnings(),
        [
            "Your config file cannot be read as YAML, so keys come from the environment only \
             (key_store: env) until it is fixed."
        ]
    );
    // `LULU_KEYRING=memory` still wins for the run, and the notice does not
    // claim an effect it does not have.
    let source = KeySource::choose_saved(Some("memory"), &unreadable, SERVICE.to_string());
    assert_eq!(source.in_force(), KeysInForce::Memory);
    assert_eq!(
        source.warnings(),
        ["Your config file cannot be read as YAML, so the saved choice is not known."]
    );
    // A plain read says nothing.
    let plain = saved_with(KeyStore::Env, None);
    assert!(KeySource::choose_saved(None, &plain, SERVICE.to_string())
        .warnings()
        .is_empty());
}

/// The notices reach the boot's one-time notices, with an `api_key:` line's.
#[tokio::test]
async fn the_saved_setting_notices_reach_the_boot() {
    let (cfg, global) = marked_pair(&["Groq"]);
    let unreadable = saved_with(KeyStore::Env, Some(SavedKeyStoreProblem::Unreadable));
    let source = KeySource::choose_saved(None, &unreadable, SERVICE.to_string());
    let (_, _, notices) = prepare_off_thread(cfg, global, source, &[], None)
        .await
        .unwrap();
    assert_eq!(notices.len(), 1, "{notices:?}");
    assert!(notices[0].contains("cannot be read as YAML"), "{notices:?}");
}

/// By choice the store's answers read alone: no "no OS keyring is available"
/// lead-in before a reason that says the keyring is off because the person
/// said so; the variable's pretence of a machine with none still does.
#[test]
fn an_error_by_choice_does_not_say_there_is_no_keyring() {
    let env = chosen(None, KeyStore::Env);
    let said = env.store.get("provider:Groq").unwrap_err().to_string();
    assert!(said.contains("key_store: env"), "{said}");
    assert!(!said.contains("no OS keyring is available"), "{said}");
    assert_eq!(env.store.off_because(), Some("key_store: env"));
    assert_eq!(env.run_store().off_because(), Some("key_store: env"));

    let memory = chosen(Some("memory"), KeyStore::Keyring);
    let said = memory
        .run_store()
        .set("provider:Groq", &secret("sk"))
        .unwrap_err();
    assert!(said.is_unavailable());
    assert!(
        !said.to_string().contains("no OS keyring is available"),
        "{said}"
    );
    assert_eq!(
        memory.run_store().off_because(),
        Some("LULU_KEYRING=memory")
    );

    let pretence = chosen(Some("unavailable"), KeyStore::Keyring);
    let said = pretence.store.get("provider:Groq").unwrap_err();
    assert!(said.is_unavailable());
    assert!(
        said.to_string().starts_with("no OS keyring is available: "),
        "{said}"
    );
    assert_eq!(pretence.store.off_because(), None);
}
