//! Tests of the provider summaries and the words for a key that is not used.

/// The Providers list and ACP's `/provider` say where a key comes from in the
/// same words: `API key from $NAME` while the variable is the key, the plain
/// words otherwise.
#[test]
fn a_summary_names_the_variable_its_key_comes_from() {
    use super::{ProviderKey, ProviderSummary};
    let summary = |key, key_variable: Option<&str>| ProviderSummary {
        name: model::ProviderName::new("Groq").unwrap(),
        protocol: "openai-compatible".to_string(),
        endpoint: "https://x.example/v1".to_string(),
        engine: "auto".to_string(),
        key,
        key_variable: key_variable.map(str::to_string),
    };
    assert_eq!(
        summary(ProviderKey::FromVariable, Some("GROQ_KEY")).key_words(),
        "API key from $GROQ_KEY"
    );
    assert_eq!(summary(ProviderKey::Set, None).key_words(), "API key set");
    assert_eq!(summary(ProviderKey::NotSet, None).key_words(), "no API key");
    assert_eq!(
        summary(ProviderKey::KeyringUnavailable, None).key_words(),
        "keyring unavailable"
    );
}

/// A provider whose `api_key_env` names a variable that is not set reads as it
/// does without one (the keyring or nothing), never as `from $NAME`.
#[test]
fn an_unset_variable_is_not_a_key_source_in_the_summary() {
    let mut cfg = config::Config::default();
    cfg.providers.insert(
        model::ProviderName::new("Groq").unwrap(),
        config::schema::ProviderConfig {
            protocol: Some(model::BackendProtocol::OpenAi),
            api_key_env: Some("LULU_TEST_VARIABLE_THAT_IS_NEVER_SET".to_string()),
            ..config::schema::ProviderConfig::default()
        },
    );
    let summaries = super::provider_summaries(&cfg);
    assert_eq!(summaries[0].key, super::ProviderKey::NotSet);
    assert_eq!(summaries[0].key_words(), "no API key");
    assert_eq!(summaries[0].key_variable, None);
}

/// A key that exists and is not used is named in the Providers list, the Model
/// tab's note and ACP's `/provider` alike, whichever way it came about.
#[test]
fn a_summary_names_why_a_key_is_not_used() {
    use super::{KeyNotUsed, ProviderKey};
    let groq = model::ProviderName::new("Groq").unwrap();
    let mut cfg = config::Config::default();
    cfg.providers.insert(
        groq.clone(),
        config::schema::ProviderConfig {
            protocol: Some(model::BackendProtocol::OpenAi),
            ..config::schema::ProviderConfig::default()
        },
    );
    let words = |cfg: &config::Config| super::provider_summaries(cfg)[0].key_words();
    assert_eq!(words(&cfg), "no API key");
    assert_eq!(super::provider_key_words(&cfg, &groq), "no API key");

    cfg.held_keys
        .refused_keys
        .insert(groq.clone(), config::credentials::KeyRefusal::OtherAddress);
    assert_eq!(
        super::provider_summaries(&cfg)[0].key,
        ProviderKey::NotUsed(KeyNotUsed::OtherAddress)
    );
    assert_eq!(words(&cfg), "key not used (entered for another address)");
    assert_eq!(
        super::provider_key_words(&cfg, &groq),
        "key not used (entered for another address)"
    );

    cfg.held_keys.refused_keys.clear();
    cfg.set_resolved_key(&groq, Some("sk-fake".to_string().into()));
    cfg.providers.get_mut(&groq).unwrap().key_withheld = Some(config::schema::WithheldKey {
        file: "/work/.lulu/config.yaml".into(),
        changed: vec!["base_url"],
        had_key: true,
    });
    assert_eq!(words(&cfg), "key not used (project config)");
}

/// Both frontends' words, walked: every sentence starts with the reason, the
/// TUI's are exactly the words its screens were blessed with, and the app's
/// name no terminal key.
#[test]
fn a_key_not_used_has_its_words_for_each_frontend() {
    use super::{names_a_terminal_key, ActionWords, KeyNotUsed};
    let reasons = [
        (
            KeyNotUsed::ProjectConfig,
            "No API key used: a project config changed where its key goes. ctrl+e for details.",
            "No API key used: a project config changed where its key goes.",
        ),
        (
            KeyNotUsed::OtherAddress,
            "No API key used: the saved key was entered for another address. ctrl+e to enter it again.",
            "No API key used: the saved key was entered for another address.",
        ),
        (
            KeyNotUsed::Unreadable,
            "No API key used: the saved key could not be read. ctrl+e to enter it again.",
            "No API key used: the saved key could not be read.",
        ),
        (
            KeyNotUsed::NewerLulu,
            "No API key used: the saved key was written by a newer lulu. Update lulu first.",
            "No API key used: the saved key was written by a newer lulu. Update lulu first.",
        ),
    ];
    // A reason added to `ALL` needs its words here, for both frontends.
    assert_eq!(reasons.len(), KeyNotUsed::ALL.len());
    for (reason, tui, app) in reasons {
        assert!(KeyNotUsed::ALL.contains(&reason), "{reason:?}");
        assert!(reason.line(ActionWords::Tui).starts_with(reason.reason()));
        assert!(!names_a_terminal_key(reason.reason()), "{reason:?}");
        assert_eq!(reason.line(ActionWords::Tui), tui, "{reason:?}");
        assert_eq!(reason.line(ActionWords::App), app, "{reason:?}");
        assert!(
            !names_a_terminal_key(&reason.line(ActionWords::App)),
            "{reason:?}"
        );
    }
    assert_eq!(
        ActionWords::Tui.no_api_key(),
        "No API key: ctrl+e to add one."
    );
    assert_eq!(ActionWords::App.no_api_key(), "No API key.");
}

/// The places a notice sends someone to: the TUI's tabs, and the app's popover
/// and Settings section. The TUI's words are the ones its tests pin.
#[test]
fn a_place_has_its_name_in_each_frontend() {
    use super::{names_a_terminal_key, ActionWords};
    assert_eq!(ActionWords::Tui.model_place(), "the Model tab");
    assert_eq!(ActionWords::App.model_place(), "the Model popover");
    // A tab is a place, not a key, but the app has none: its words name neither.
    let words = ActionWords::App.model_place();
    assert!(
        !names_a_terminal_key(words) && !words.contains("tab"),
        "{words}"
    );
}

#[test]
fn the_websearch_command_words() {
    assert_eq!(
        super::web_search_chosen("lulu-tavily"),
        "Web search uses lulu-tavily from the next turn."
    );
    assert_eq!(
        super::web_search_already("DuckDuckGo"),
        "Web search already uses DuckDuckGo."
    );
    assert_eq!(
        super::unknown_web_search(" brave ", &[]),
        "No web search choice is named brave: there is none."
    );
}
