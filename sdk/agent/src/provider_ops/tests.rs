use std::sync::Arc;

use config::{BackendProtocol, Config, ProviderName};
use model::{Engine, EngineChoice};

use super::{
    check_base_url, check_key_variable, check_name, cloud_guard, create_provider, delete_provider,
    engine_without_address, Effect, NameCheck, NewProvider,
};
use crate::config_writer::ConfigWriter;
use crate::present::Frontend;

fn name(who: &str) -> ProviderName {
    ProviderName::new(who).expect("a valid provider name")
}

#[test]
fn a_name_is_free_the_same_or_refused() {
    let mut cfg = Config::default();
    cfg.provider_mut(&name("openai"));
    assert_eq!(
        check_name("local", None, &cfg, &cfg),
        NameCheck::Free(name("local"))
    );
    assert_eq!(
        check_name("openai", Some(&name("openai")), &cfg, &cfg),
        NameCheck::Same
    );
    assert!(matches!(
        check_name("openai", None, &cfg, &cfg),
        NameCheck::Refused(words) if words.contains("already exists")
    ));
    assert!(matches!(
        check_name("not a name!", None, &cfg, &cfg),
        NameCheck::Refused(words) if words.starts_with("Provider name:")
    ));
}

#[test]
fn a_draft_without_an_address_is_refused_unless_it_is_a_clouds_own() {
    let mut draft = NewProvider {
        name: Some(name("local")),
        ..NewProvider::default()
    };
    let mut cfg = Arc::new(Config::default());
    let mut global = Arc::clone(&cfg);
    let writer = ConfigWriter::test_sink();
    let refused = create_provider(&draft, &mut cfg, &mut global, &writer);
    assert!(matches!(&refused.effect, Effect::Say(words) if words.contains("base URL")));
    assert!(refused.created.is_none());

    draft.base_url = Some("http://127.0.0.1:1/v1".to_string());
    let created = create_provider(&draft, &mut cfg, &mut global, &writer);
    assert_eq!(created.created, Some(name("local")));
    assert!(
        matches!(created.effect, Effect::ReloadWith(words) if words == "Created provider local.")
    );
    assert!(cfg.providers.contains_key(&name("local")));
    assert!(global.providers.contains_key(&name("local")));
}

#[test]
fn a_protocol_chosen_takes_an_engine_that_does_not_serve_it_back_to_auto() {
    let mut draft = NewProvider::default();
    let engine = Engine::OpenAi;
    draft.engine = EngineChoice::Named(engine);
    draft.set_protocol(BackendProtocol::Anthropic);
    assert_eq!(draft.engine, EngineChoice::Auto);
    assert_eq!(draft.protocol, BackendProtocol::Anthropic);
}

#[test]
fn an_engine_chosen_fills_an_empty_address_with_its_usual_one() {
    let mut draft = NewProvider::default();
    draft.set_engine(EngineChoice::Named(Engine::Ollama));
    assert!(draft.address().is_some_and(|url| url.starts_with("http")));
    assert_eq!(draft.base_url, draft.address());
    // An address typed first is never overwritten.
    let mut typed = NewProvider {
        base_url: Some("http://example.test/v1".to_string()),
        ..NewProvider::default()
    };
    typed.set_engine(EngineChoice::Named(Engine::Ollama));
    assert_eq!(typed.base_url.as_deref(), Some("http://example.test/v1"));
}

#[test]
fn the_cloud_guard_keeps_a_key_from_another_vendors_server() {
    assert!(cloud_guard(&name("local"), BackendProtocol::OpenAi, None).is_some());
    assert!(cloud_guard(
        &name("local"),
        BackendProtocol::OpenAi,
        Some("http://x".into())
    )
    .is_none());
    assert!(cloud_guard(&name("openai"), BackendProtocol::OpenAi, None).is_none());
    assert!(engine_without_address(
        EngineChoice::Named(Engine::Ollama),
        Some(BackendProtocol::OpenAi),
        None
    )
    .is_some());
    assert!(
        engine_without_address(EngineChoice::Auto, Some(BackendProtocol::OpenAi), None).is_none()
    );
}

#[test]
fn a_key_variable_is_a_name_or_empty() {
    assert_eq!(check_key_variable(""), Ok(None));
    assert_eq!(check_key_variable("MY_KEY"), Ok(Some("MY_KEY".to_string())));
    assert!(check_key_variable("PATH").is_err());
    assert!(check_key_variable("1BAD").is_err());
}

#[test]
fn a_plain_http_address_off_the_machine_is_refused() {
    let cfg = Config::default();
    assert!(check_base_url(None, "", &cfg).is_ok());
    assert!(check_base_url(None, "http://127.0.0.1:8080/v1", &cfg).is_ok());
    assert!(check_base_url(None, "http://example.com/v1", &cfg).is_err());
}

#[test]
fn a_provider_only_the_project_declares_is_not_the_users_to_delete() {
    let cfg = Config::default();
    let mut runtime = Arc::new(cfg.clone());
    let mut global = Arc::new(cfg);
    let (effect, deleted) = delete_provider(
        &name("project-only"),
        &mut runtime,
        &mut global,
        &ConfigWriter::test_sink(),
        Frontend::Tui,
    );
    assert!(!deleted);
    assert!(matches!(effect, Effect::Say(words) if words.contains("this project's config")));
}

/// A deleted provider that served the model in use says where to pick another,
/// in the frontend's own place: the TUI's tab, the app's popover.
#[test]
fn a_deleted_provider_says_where_to_pick_another_model_for_each_frontend() {
    use super::deleted_words;
    for (frontend, place) in [
        (Frontend::Tui, "the Model tab"),
        (Frontend::App, "the Model popover"),
    ] {
        let words = deleted_words(&name("Groq"), true, false, frontend);
        assert_eq!(
            words,
            format!("Deleted provider Groq. It served the model in use: pick another in {place}.")
        );
        let kept = deleted_words(&name("Groq"), false, false, frontend);
        assert_eq!(kept, "Deleted provider Groq.");
    }
}
