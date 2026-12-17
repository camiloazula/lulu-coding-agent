//! Model tab tests of a provider's key: typed in the sheet, refused, missing or withheld.

use super::*;

/// A key typed in the details sheet is written to the keyring and the config
/// file records only the mark: the YAML on disk holds no key, and a restart's
/// hydration brings it back.
#[tokio::test]
async fn a_key_typed_in_the_sheet_goes_to_the_keyring_and_not_the_file() {
    const KEY: &str = "sk-typed-CANARY-0123456789";
    let path = std::env::temp_dir().join(format!(
        "lulu-panel-key-{}-{}.yaml",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since_epoch| since_epoch.as_nanos())
    ));
    let writer = ConfigWriter::new(path.clone());
    let mut offline = in_use("anthropic:claude-test");
    offline
        .providers
        .entry(ProviderName::anthropic())
        .or_default()
        .base_url = Some("http://127.0.0.1:9".to_string());
    let mut cfg = Arc::new(offline);
    let mut global = Arc::clone(&cfg);
    let mut sheet = sheet(&cfg);
    sheet.open_provider(ProviderName::anthropic(), &cfg);
    sheet.sheet_mut().set_focus(API_KEY);

    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    type_text(&mut sheet, KEY, &mut cfg, &mut global, &writer);
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    assert!(matches!(action, PanelAction::ReloadConfig));
    writer.flush().expect("the writer flushes");

    let text = std::fs::read_to_string(&path).expect("the config was written");
    assert!(!text.contains(KEY) && !text.contains("api_key"), "{text}");
    assert!(text.contains("has_keyring_secret: true"), "{text}");

    // A restart: read the file again and fetch from the same keyring.
    let mut reloaded = agent::config::read_config_file(&path).expect("the file reads");
    assert_eq!(
        reloaded.resolved_key_names().count(),
        0,
        "the file holds no key"
    );
    let outcome = agent::credentials::hydrate_keys(&mut reloaded, writer.credentials().as_ref());
    assert!(outcome.is_complete(), "{outcome:?}");
    assert_eq!(
        reloaded
            .api_key(&ProviderName::anthropic())
            .unwrap()
            .expose_secret(),
        KEY
    );
    std::fs::remove_file(&path).ok();
}

/// When the keyring cannot be written the sheet says so, nothing changes, and
/// the key is not written anywhere: no plaintext fallback.
#[tokio::test]
async fn a_key_the_keyring_refuses_is_reported_and_saved_nowhere() {
    const KEY: &str = "sk-refused-CANARY-0123456789";
    let mut writer = ConfigWriter::test_sink();
    writer.set_credentials(Arc::new(agent::credentials::MemoryStore::unavailable()));
    let mut offline = in_use("anthropic:claude-test");
    offline
        .providers
        .entry(ProviderName::anthropic())
        .or_default()
        .base_url = Some("http://127.0.0.1:9".to_string());
    let mut cfg = Arc::new(offline);
    let mut global = Arc::clone(&cfg);
    let mut sheet = sheet(&cfg);
    sheet.open_provider(ProviderName::anthropic(), &cfg);
    sheet.sheet_mut().set_focus(API_KEY);

    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    type_text(&mut sheet, KEY, &mut cfg, &mut global, &writer);
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    let PanelAction::Message(text) = action else {
        panic!("the failure is a message, got {action:?}");
    };
    assert!(text.contains("not saved anywhere"), "{text}");
    assert!(
        !text.contains(KEY),
        "the key never reaches a message: {text}"
    );
    // The failed write is how the keyring was found to be unavailable.
    assert!(cfg.keyring_unavailable() && global.keyring_unavailable());
    // Whatever the environment holds, the process holds no key.
    assert_eq!(cfg.resolved_key_names().count(), 0);
    assert_eq!(global.resolved_key_names().count(), 0);
    assert!(!global.providers[&ProviderName::anthropic()].has_keyring_secret);
    assert!(
        matches!(sheet.sub, Some(ModelSubScreen::Provider(..))),
        "the sheet stays open"
    );
}

/// With no OS keyring the key row says so (in `err`) instead of `not set`, its
/// detail names the environment variable, and editing it is refused with the
/// same words: nothing is stored anywhere.
#[tokio::test]
async fn without_a_keyring_the_key_row_says_so_and_editing_is_refused() {
    const KEY: &str = "sk-nokeyring-CANARY-0123456789";
    let writer = ConfigWriter::test_sink();
    let mut offline = in_use("anthropic:claude-test");
    offline
        .providers
        .entry(ProviderName::anthropic())
        .or_default()
        .base_url = Some("http://127.0.0.1:9".to_string());
    offline.set_keyring_unavailable(true);
    let mut cfg = Arc::new(offline);
    let mut global = Arc::clone(&cfg);
    let mut sheet = sheet(&cfg);
    sheet.open_provider(ProviderName::anthropic(), &cfg);
    sheet.sheet_mut().set_focus(API_KEY);

    let row = sheet
        .sheet()
        .rows()
        .iter()
        .find(|row| row.id == API_KEY)
        .unwrap();
    assert_eq!(
        row.kind,
        RowKind::Value {
            value: None,
            unset: Unset::KeyringUnavailable.render()
        }
    );
    assert!(row.failed, "drawn in err");
    assert_eq!(
        row.detail,
        "No OS keyring on this machine. Set ANTHROPIC_API_KEY in the environment instead."
    );

    press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    type_text(&mut sheet, KEY, &mut cfg, &mut global, &writer);
    let action = press(&mut sheet, KeyCode::Enter, &mut cfg, &mut global, &writer);
    let PanelAction::Message(text) = action else {
        panic!("the refusal is a message, got {action:?}");
    };
    assert!(text.contains("No OS keyring"), "{text}");
    assert!(!text.contains(KEY), "{text}");
    assert_eq!(cfg.resolved_key_names().count(), 0);
    assert!(!global.providers[&ProviderName::anthropic()].has_keyring_secret);
    assert!(writer
        .credentials()
        .get("provider:anthropic")
        .unwrap()
        .is_none());
}

/// A custom provider has no environment variable, and the note says that.
#[test]
fn the_note_for_a_custom_provider_says_it_has_no_key_source() {
    let note = Config::default().keyring_unavailable_note(&ProviderName::new("Groq").unwrap());
    assert!(
        note.contains("only the providers named `anthropic` and `openai`"),
        "{note}"
    );
    assert!(note.contains("Groq"), "{note}");
}

/// The words of the list for `provider` when the fetch does not start.
fn not_asked(provider: &ProviderName, cfg: &Config) -> String {
    let state = Arc::new(Mutex::new(ModelListState::Loading));
    assert!(spawn_models_fetch(Arc::clone(&state), provider, cfg, ActionWords::Tui).is_none());
    let words = match &*state.lock().unwrap() {
        ModelListState::Error(problem) => problem.summary.clone(),
        other => panic!("not an error: {other:?}"),
    };
    words
}

/// A key `cfg` holds for the official `openai`, taken away by a project config.
fn withheld_openai() -> Config {
    let mut cfg = in_use("openai:gpt-test");
    cfg.set_resolved_key(
        &ProviderName::openai(),
        Some(agent::credentials::SecretString::from(
            "sk-fake-key-for-a-test",
        )),
    );
    cfg.providers
        .get_mut(&ProviderName::openai())
        .unwrap()
        .key_withheld = Some(agent::config::schema::WithheldKey {
        file: std::path::PathBuf::from("/work/repo/.lulu/config.yaml"),
        changed: vec!["protocol"],
        had_key: true,
    });
    cfg
}

/// The Model tab used to say `No API key: ctrl+e to add one.` for a key lulu
/// would not use: it names why.
#[test]
fn a_key_a_project_took_away_is_named_not_called_missing() {
    let cfg = withheld_openai();
    assert!(agent::providers::resolver::api_key_missing(
        &ProviderName::openai(),
        &cfg
    ));
    assert_eq!(
        not_asked(&ProviderName::openai(), &cfg),
        "No API key used: a project config changed where its key goes. ctrl+e for details."
    );
    assert_eq!(
        provider_note(&ProviderName::openai(), &cfg),
        "Provider  base URL default · key not used (project config) · strict tool calls"
    );
}

/// A key the project took lives only in the environment of a legacy name whose
/// protocol it changed: the merged config reads no variable any more, and the mark
/// still says there was a key to lose.
#[test]
fn a_key_only_the_marks_record_says_was_lost_is_still_named() {
    let mut cfg = in_use("openai:gpt-test");
    cfg.providers
        .get_mut(&ProviderName::openai())
        .unwrap()
        .key_withheld = Some(agent::config::schema::WithheldKey {
        file: std::path::PathBuf::from("/work/repo/.lulu/config.yaml"),
        changed: vec!["protocol"],
        had_key: true,
    });
    assert_eq!(
        not_asked(&ProviderName::openai(), &cfg),
        "No API key used: a project config changed where its key goes. ctrl+e for details."
    );
}

#[test]
fn a_key_the_keyring_entry_refuses_is_named_not_called_missing() {
    use agent::credentials::KeyRefusal;
    for (refusal, line, fact) in [
        (
            KeyRefusal::OtherAddress,
            "No API key used: the saved key was entered for another address. ctrl+e to enter it again.",
            "key not used (entered for another address)",
        ),
        (
            KeyRefusal::Unreadable,
            "No API key used: the saved key could not be read. ctrl+e to enter it again.",
            "key not used (unreadable)",
        ),
        (
            KeyRefusal::NewerLulu,
            "No API key used: the saved key was written by a newer lulu. Update lulu first.",
            "key not used (written by a newer lulu)",
        ),
    ] {
        let mut cfg = in_use("openai:gpt-test");
        cfg.held_keys.refused_keys.insert(ProviderName::openai(), refusal);
        assert_eq!(not_asked(&ProviderName::openai(), &cfg), line);
        assert!(provider_note(&ProviderName::openai(), &cfg).contains(fact));
    }
}

/// What does not change: no key at all is still the generic line, and a
/// withheld mark on a provider with nothing to lose is no reason; neither is
/// the machine's missing keyring, which keeps its own words.
#[test]
fn a_provider_with_no_key_to_lose_keeps_the_generic_line() {
    let mut cfg = in_use("openai:gpt-test");
    cfg.providers
        .get_mut(&ProviderName::openai())
        .unwrap()
        .key_withheld = Some(agent::config::schema::WithheldKey {
        file: std::path::PathBuf::from("/work/repo/.lulu/config.yaml"),
        changed: vec!["protocol"],
        had_key: false,
    });
    assert_eq!(
        not_asked(&ProviderName::openai(), &cfg),
        "No API key: ctrl+e to add one."
    );
    assert!(provider_note(&ProviderName::openai(), &cfg).contains("no API key"));

    let mut offline = withheld_openai();
    offline.set_keyring_unavailable(true);
    assert_eq!(
        not_asked(&ProviderName::openai(), &offline),
        offline.keyring_unavailable_note(&ProviderName::openai())
    );
}
