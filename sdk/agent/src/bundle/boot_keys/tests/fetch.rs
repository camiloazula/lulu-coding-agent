//! Boot-key tests of fetching marked keys, ignored keys, and which key store is chosen.

use super::*;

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
        cfg.held_keys.refused_keys.insert(name("Groq"), refusal);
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
