//! Boot-key tests of the notices of withheld and ignored keys, and of a key entered elsewhere.

use super::*;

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
