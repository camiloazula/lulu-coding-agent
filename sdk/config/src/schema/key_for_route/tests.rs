//! The key a provider holds for a typed address: the saved route, flags, withheld keys.

use secrecy::ExposeSecret;

use super::*;
use crate::schema::ProviderConfig;

fn config() -> (Config, ProviderName) {
    let name = ProviderName::new("local").unwrap();
    let mut cfg = Config::default();
    cfg.providers.insert(
        name.clone(),
        ProviderConfig {
            protocol: Some(BackendProtocol::OpenAi),
            base_url: Some("http://localhost:11434/v1".to_string()),
            ..Default::default()
        },
    );
    cfg.set_resolved_key(&name, Some(SecretString::from("held".to_string())));
    (cfg, name)
}

#[test]
fn the_saved_route_gets_the_held_key_and_no_other_route_does() {
    let (cfg, name) = config();
    let key = |protocol, url| {
        cfg.key_for_route(&name, protocol, url)
            .map(|key| key.expose_secret().to_string())
    };
    let saved = Some("http://localhost:11434/v1");
    assert_eq!(key(BackendProtocol::OpenAi, saved).as_deref(), Some("held"));
    // The spelling that does not change the destination is the same one.
    assert_eq!(
        key(BackendProtocol::OpenAi, Some("HTTP://LOCALHOST:11434/v1/")).as_deref(),
        Some("held")
    );
    // Another host, a missing address (the protocol's own cloud) or
    // another protocol is another route.
    assert_eq!(
        key(BackendProtocol::OpenAi, Some("http://localhost:9/v1")),
        None
    );
    assert_eq!(key(BackendProtocol::OpenAi, None), None);
    assert_eq!(key(BackendProtocol::Anthropic, saved), None);
}

#[test]
fn a_provider_nothing_configures_has_no_route() {
    let (cfg, _) = config();
    let other = ProviderName::new("other").unwrap();
    assert!(cfg
        .key_for_route(&other, BackendProtocol::OpenAi, None)
        .is_none());
}

#[test]
fn a_withheld_key_is_not_handed_to_the_saved_route_either() {
    let (mut cfg, name) = config();
    cfg.providers.get_mut(&name).unwrap().key_withheld = Some(WithheldKey {
        file: "/work/.lulu/config.yaml".into(),
        changed: vec!["base_url"],
        had_key: false,
    });
    assert!(cfg
        .key_for_route(
            &name,
            BackendProtocol::OpenAi,
            Some("http://localhost:11434/v1")
        )
        .is_none());
}

fn held(cfg: &Config, provider: &ProviderName) -> Option<String> {
    cfg.api_key(provider)
        .map(|key| key.expose_secret().to_string())
}

#[test]
fn a_flag_address_other_than_the_saved_one_gets_no_key() {
    let (global, name) = config();
    let mut run = global.clone();
    assert!(run.override_base_url(&name, &global, "http://localhost:9/v1"));
    assert_eq!(held(&run, &name), None);
    assert_eq!(
        run.provider_base_url(&name).as_deref(),
        Some("http://localhost:9/v1")
    );
    // A second override of the same run does not announce a second loss.
    assert!(!run.override_base_url(&name, &global, "http://localhost:8/v1"));
    assert_eq!(held(&run, &name), None);
}

#[test]
fn the_saved_address_keeps_the_key_whatever_its_spelling() {
    let (global, name) = config();
    let mut run = global.clone();
    assert!(!run.override_base_url(&name, &global, "HTTP://localhost:11434/v1/"));
    assert_eq!(held(&run, &name).as_deref(), Some("held"));
}

#[test]
fn a_provider_with_no_key_loses_nothing() {
    let (mut global, name) = config();
    global.set_resolved_key(&name, None);
    let mut run = global.clone();
    assert!(!run.override_base_url(&name, &global, "http://localhost:9/v1"));
    assert!(run.key_withheld(&name).is_none());
}

#[test]
fn the_flag_gives_back_the_key_only_a_projects_address_had_withheld() {
    let (global, name) = config();
    let withheld = |changed: Vec<&'static str>| {
        let mut run = global.clone();
        let section = run.providers.get_mut(&name).unwrap();
        section.base_url = Some("https://project.example/v1".to_string());
        section.key_withheld = Some(WithheldKey {
            file: "/work/.lulu/config.yaml".into(),
            changed,
            had_key: false,
        });
        run
    };
    // The project moved the address; the flag puts it back.
    let mut run = withheld(vec!["base_url"]);
    assert_eq!(held(&run, &name), None);
    assert!(!run.override_base_url(&name, &global, "http://localhost:11434/v1"));
    assert_eq!(held(&run, &name).as_deref(), Some("held"));
    // The project's other changes still stand.
    let mut run = withheld(vec!["base_url", "allow_insecure_http"]);
    assert!(!run.override_base_url(&name, &global, "http://localhost:11434/v1"));
    assert_eq!(held(&run, &name), None);
    assert_eq!(
        run.key_withheld(&name).unwrap().changed,
        ["allow_insecure_http"]
    );
    // The project's address is not the one the key was given for.
    let mut run = withheld(vec!["base_url"]);
    assert!(!run.override_base_url(&name, &global, "https://project.example/v1"));
    assert_eq!(held(&run, &name), None);
}

/// The legacy names read a variable of their own and need no section: `openai`
/// with nothing in the user's config, its key in `OPENAI_API_KEY`, pointed at
/// an address by the flag gets none (its saved address is its own cloud).
#[test]
fn a_legacy_name_with_a_key_in_the_environment_gets_none_at_a_flag_address() {
    let openai = ProviderName::openai();
    let global = Config::default();
    let env = |var: &str| (var == "OPENAI_API_KEY").then(|| "sk-from-env".to_string());
    let mut run = global.clone();
    assert!(run.override_base_url_in(&openai, &global, "http://localhost:9/v1", &env));
    let withheld = run.key_withheld(&openai).expect("the key is withheld");
    assert_eq!(withheld.changed, ["base_url"]);
    assert!(withheld.file.as_os_str().is_empty(), "no file did it");

    // Without the variable there is nothing to withhold.
    let mut run = global.clone();
    assert!(!run.override_base_url_in(&openai, &global, "http://localhost:9/v1", &|_| None));
    assert!(run.key_withheld(&openai).is_none());
}
