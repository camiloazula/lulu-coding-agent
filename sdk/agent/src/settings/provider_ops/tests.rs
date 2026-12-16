use std::sync::Arc;

use config::{BackendProtocol, Config, ProviderName};
use model::{Engine, EngineChoice};

use super::{
    check_base_url, check_key_variable, check_name, cloud_guard, create_provider, delete_provider,
    engine_without_address, Effect, NameCheck, NewProvider,
};
use crate::present::ActionWords;
use crate::settings::config_writer::ConfigWriter;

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
    assert_eq!(check_key_variable("").unwrap(), None);
    assert_eq!(
        check_key_variable("MY_KEY").unwrap(),
        Some("MY_KEY".to_string())
    );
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
        ActionWords::Tui,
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
        (ActionWords::Tui, "the Model tab"),
        (ActionWords::App, "the Model popover"),
    ] {
        let words = deleted_words(&name("Groq"), true, None, frontend);
        assert_eq!(
            words,
            format!("Deleted provider Groq. It served the model in use: pick another in {place}.")
        );
        let kept = deleted_words(&name("Groq"), false, None, frontend);
        assert_eq!(kept, "Deleted provider Groq.");
    }
}

/// A configured provider "Groq", at an address of its own, with a key variable.
fn groq_config() -> Config {
    let mut cfg = Config::default();
    let section = cfg.provider_mut(&name("Groq"));
    section.protocol = Some(BackendProtocol::OpenAi);
    section.base_url = Some("http://127.0.0.1:1/v1".to_string());
    section.api_key_env = Some("GROQ_KEY".to_string());
    cfg
}

/// A provider key typed where the keyring is off (`key_store: env`, in force) is
/// refused with the words of the choice, whichever way it is typed (the form's
/// key field, a saved provider, a new provider's draft), and nothing is
/// written to the keyring.
#[test]
fn a_key_typed_under_env_is_refused_in_the_words_of_the_choice() {
    let mut cfg = groq_config();
    cfg.set_key_store(config::KeyStore::Env);
    cfg.set_keys_in_force(config::KeysInForce::Env { by_variable: false });
    cfg.set_keyring_unavailable(true);

    let words = super::keyring_refusal(Some(&name("Groq")), &cfg).expect("a refusal");
    assert!(
        words.starts_with("The OS keyring is off (key_store: env)"),
        "{words}"
    );
    assert!(words.contains("Set GROQ_KEY in the environment"), "{words}");
    assert!(!words.contains("on this machine"), "{words}");

    let effect = super::save_key(
        &name("Groq"),
        crate::credentials::SecretString::from("sk-typed".to_string()),
        &cfg,
        &cfg,
    );
    assert!(
        matches!(&effect, Effect::Say(said) if *said == words),
        "{effect:?}"
    );
}

/// The person chose `env` in this run, which still has the keyring (the choice
/// applies from the next start): a key typed now is refused all the same, and
/// the words say it applies from the next start. Chosen back, it is not.
#[test]
fn a_key_typed_after_choosing_env_in_the_same_run_is_refused() {
    let mut cfg = groq_config();
    cfg.set_keys_in_force(config::KeysInForce::Keyring);
    assert_eq!(super::keyring_refusal(Some(&name("Groq")), &cfg), None);

    cfg.set_key_store(config::KeyStore::Env);
    let words = super::keyring_refusal(Some(&name("Groq")), &cfg).expect("a refusal");
    assert!(
        words.starts_with("key_store: env is chosen, so keys are not kept in the OS keyring"),
        "{words}"
    );
    assert!(words.contains("from the next start"), "{words}");
    assert!(
        words.contains("Set GROQ_KEY in the environment instead."),
        "{words}"
    );

    // Through `save_key` and the draft of a new provider: nothing is written.
    let effect = super::save_key(
        &name("Groq"),
        crate::credentials::SecretString::from("sk-typed".to_string()),
        &cfg,
        &cfg,
    );
    assert!(
        matches!(&effect, Effect::Say(said) if *said == words),
        "{effect:?}"
    );
    let draft = NewProvider {
        name: Some(name("Other")),
        base_url: Some("http://127.0.0.1:2/v1".to_string()),
        key: Some(crate::credentials::SecretString::from(
            "sk-draft".to_string(),
        )),
        ..NewProvider::default()
    };
    let mut live = Arc::new(cfg.clone());
    let mut global = Arc::clone(&live);
    let created = create_provider(&draft, &mut live, &mut global, &ConfigWriter::test_sink());
    assert!(
        matches!(&created.effect, Effect::Say(said) if said.contains("key_store: env is chosen")),
        "{:?}",
        created.effect
    );
    assert!(created.created.is_none());

    cfg.set_key_store(config::KeyStore::Keyring);
    assert_eq!(super::keyring_refusal(Some(&name("Groq")), &cfg), None);
}

/// The form's own key field refuses before the provider's draft or section is
/// touched.
#[test]
fn the_provider_form_refuses_a_key_under_env() {
    use crate::settings::provider_form::Form;

    let mut cfg = groq_config();
    cfg.set_key_store(config::KeyStore::Env);
    let mut form = Form::edit(name("Groq"));
    let effect = form.save_key("sk-typed", &cfg, &cfg);
    assert!(
        matches!(&effect, Effect::Say(said) if said.contains("key_store: env is chosen")),
        "{effect:?}"
    );
}
