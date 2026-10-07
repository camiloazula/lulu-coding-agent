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

/// The default home has a service of its own like any other home, named after
/// its canonical path, however it is spelled (a symlink, `..`); the one in force
/// is that of the Lulu home, and no home has the bare prefix.
#[test]
fn the_default_home_has_a_service_named_after_its_path() {
    use agent::credentials::{service_for_home, DEFAULT_SERVICE};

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

    let in_force = home_keyring_service();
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
                .entry(agent::credentials::service_for_home(home))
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
/// run reads and writes keys through (the test switches aside).
#[test]
fn the_service_of_the_home_reaches_the_store_a_run_uses() {
    let service = "lulu-coding-agent:/x";
    let source = KeySource::from_setting_in(None, service.to_string());
    assert_eq!(source.store.keyring_service(), Some(service));
    assert_eq!(source.run_store().keyring_service(), Some(service));

    // Memory mode keeps no keyring; `unavailable` is a keyring that cannot be asked,
    // and still names the service it would have used.
    let memory = KeySource::from_setting_in(Some("memory"), service.to_string());
    assert_eq!(memory.store.keyring_service(), None);
    assert_eq!(memory.run_store().keyring_service(), None);
    let unavailable = KeySource::from_setting_in(Some("unavailable"), service.to_string());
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
        .key_withheld = Some(agent::config::schema::WithheldKey {
        file: PathBuf::from(file),
        changed: vec!["base_url", "protocol"],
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
            .all(|ch| !crate::sanitize::is_hostile(ch)),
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
    store.set("provider:Groq", &secret("sk-groq")).unwrap();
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
        .or_insert_with(|| agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
            ..Default::default()
        })
        .project_api_key_env = Some(agent::config::schema::ProjectKeyVariable {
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
        .key_withheld = Some(agent::config::schema::WithheldKey {
        file: PathBuf::from("/p/.lulu/config.yaml"),
        changed: vec!["api_key_env"],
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
            .all(|ch| !crate::sanitize::is_hostile(ch)),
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
        agent::config::schema::ProviderConfig {
            protocol: Some(agent::BackendProtocol::OpenAi),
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
