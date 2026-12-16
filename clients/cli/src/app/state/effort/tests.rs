//! A session's reasoning: no effort levels, a boundary, renamed and swapped providers.

use super::*;

/// An app on an llama.cpp `openai` provider: an independent thinking switch.
fn switch_app() -> App {
    let mut cfg = agent::Config::default();
    cfg.providers.insert(
        ProviderName::openai(),
        agent::ProviderConfig {
            engine: Some(agent::model::EngineChoice::Named(
                agent::model::Engine::LlamaCpp,
            )),
            effort_levels: Some(crate::app::test_effort_levels()),
            ..Default::default()
        },
    );
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        std::sync::Arc::new(cfg.clone()),
        std::sync::Arc::new(cfg),
        None,
        Vec::new(),
    );
    app.session_id = Some("s-1".to_string());
    app
}

/// A provider with no effort levels (its protocol cannot be resolved)
/// shows no `Effort: low` it does not run at: the words are empty, as are
/// the status row's reasoning brief.
#[test]
fn a_provider_with_no_effort_levels_shows_no_effort() {
    let mut cfg = agent::Config::default();
    cfg.providers.insert(
        ProviderName::new("Stray").unwrap(),
        agent::ProviderConfig::default(),
    );
    let mut app = App::new(
        Some("Stray:test".parse().unwrap()),
        std::sync::Arc::new(cfg.clone()),
        std::sync::Arc::new(cfg),
        None,
        Vec::new(),
    );
    assert_eq!(app.reasoning_words(), "");
    // A resolvable provider still shows its default, and no model keeps
    // saying `not set`.
    let mut known = switch_app();
    assert_eq!(known.reasoning_words(), "Thinking: on · Effort: low");
    known.settings.model = None;
    assert_eq!(known.reasoning_words(), "Effort: not set");
    app.settings.model = None;
    assert_eq!(app.reasoning_words(), "Effort: not set");
}

/// A session boundary puts thinking back to the configured default, as it
/// does the effort.
#[test]
fn a_session_boundary_puts_thinking_back_to_the_default() {
    let mut app = switch_app();
    app.session_setting_changed("s-1", "thinking", "off");
    assert_eq!(app.thinking_state().as_deref(), Some("off"));
    app.reset_session_settings();
    assert_eq!(app.thinking_state().as_deref(), Some("on"));
    assert_eq!(app.reasoning_words(), "Thinking: on · Effort: low");
}

/// A renamed provider keeps the session's thinking switch, and none is
/// left under the old name.
#[test]
fn a_renamed_provider_keeps_the_sessions_thinking() {
    let mut app = switch_app();
    app.session_setting_changed("s-1", "thinking", "off");
    let home = ProviderName::new("Home").unwrap();
    app.rename_session_efforts(&[(ProviderName::openai(), home.clone())]);
    assert_eq!(
        app.settings.session_thinking.get(&home).map(String::as_str),
        Some("off")
    );
    assert!(!app
        .settings
        .session_thinking
        .contains_key(&ProviderName::openai()));
}

fn names(names: &[&str]) -> BTreeSet<ProviderName> {
    names
        .iter()
        .map(|name| ProviderName::new(name).unwrap())
        .collect()
}

/// A rename whose new name the config the agent took does not have moved
/// nothing (renamed, then deleted before the agent heard of either): the
/// level chosen for the old name goes, and neither name inherits it.
#[test]
fn a_rename_whose_new_name_is_not_configured_moved_nothing() {
    let (work, home) = (
        ProviderName::new("Work").unwrap(),
        ProviderName::new("Home").unwrap(),
    );
    let mut app = switch_app();
    app.settings.agent_providers = names(&["Work"]);
    app.settings
        .session_effort
        .insert(work.clone(), "high".into());
    app.settings
        .session_thinking
        .insert(work.clone(), "off".into());

    app.agent_adopted(names(&[]), &[(work.clone(), home.clone())]);

    for name in [&work, &home] {
        assert!(!app.settings.session_effort.contains_key(name), "{name}");
        assert!(!app.settings.session_thinking.contains_key(name), "{name}");
    }
    assert!(app.settings.agent_providers.is_empty());
}

/// Renames apply all at once: two names swapped swap their levels.
#[test]
fn swapped_names_swap_their_levels() {
    let (first, second) = (
        ProviderName::new("A").unwrap(),
        ProviderName::new("B").unwrap(),
    );
    let mut app = switch_app();
    app.settings
        .session_effort
        .insert(first.clone(), "high".into());
    app.settings
        .session_effort
        .insert(second.clone(), "low".into());
    app.settings
        .session_thinking
        .insert(first.clone(), "off".into());

    app.rename_session_efforts(&[
        (first.clone(), second.clone()),
        (second.clone(), first.clone()),
    ]);

    assert_eq!(
        app.settings.session_effort.get(&second).map(String::as_str),
        Some("high")
    );
    assert_eq!(
        app.settings.session_effort.get(&first).map(String::as_str),
        Some("low")
    );
    assert_eq!(
        app.settings
            .session_thinking
            .get(&second)
            .map(String::as_str),
        Some("off")
    );
    assert!(!app.settings.session_thinking.contains_key(&first));
}
