//! The tray's facts: a reload, the configured defaults, what the agent confirms, the meter.

use super::*;

fn with_providers(names: &[&str]) -> Config {
    let mut cfg = Config::default();
    for name in names {
        cfg.add_provider(
            ProviderName::new(name).unwrap(),
            agent::ProviderConfig {
                protocol: Some(agent::config::BackendProtocol::OpenAi),
                base_url: Some("http://127.0.0.1:1/v1".to_string()),
                ..Default::default()
            },
        );
    }
    cfg
}

/// Renaming the provider in use keeps the tray's model (the agent's answer
/// names it) and moves the session's effort with the name; a deleted
/// provider's choices are forgotten, so a later one under that name starts
/// at the default.
#[test]
fn a_reload_moves_the_sessions_choices_with_a_rename_and_forgets_a_deleted_provider() {
    let old: ModelRef = "Local:m".parse().unwrap();
    let mut facts = Facts::new(with_providers(&["Local", "Other"]), Some(old));
    facts.setting_changed(agent::EFFORT_SETTING, "high");
    let renamed: ModelRef = "Home:m".parse().unwrap();
    let rename = (
        ProviderName::new("Local").unwrap(),
        ProviderName::new("Home").unwrap(),
    );
    facts.reloaded(
        with_providers(&["Home", "Other"]),
        std::slice::from_ref(&rename),
        Some(renamed.clone()),
    );
    assert_eq!(
        facts.model_ref(),
        Some(&renamed),
        "the tray keeps its model"
    );
    assert_eq!(facts.effort(), "high", "the effort moved with the name");
    // The provider is deleted: the agent has no model, and the choices go.
    let mut gone = with_providers(&["Other"]);
    gone.model = None;
    facts.reloaded(gone, &[], None);
    assert!(facts.model_ref().is_none());
    facts.set_model(renamed);
    assert_ne!(facts.effort(), "high", "nothing is left for a later one");
}

#[test]
fn a_session_that_chose_nothing_shows_the_configured_defaults() {
    let facts = Facts::new(Config::default(), None);
    assert_eq!(facts.mode(), Mode::Auto, "a config that names no mode");
    assert_eq!(facts.model(), "not set");
    assert_eq!(facts.reasoning(), "Effort: not set");
    assert_eq!(facts.profile(), Config::default().profile());
    assert_eq!(facts.percent(), None, "an unknown window has no figure");
    assert!(!facts.near_full(), "an unknown window never warns");
}

#[test]
fn what_the_agent_confirms_moves_the_fact_until_a_boundary() {
    let mut facts = Facts::new(Config::default(), None);
    facts.setting_changed(capability_permission::MODE_SETTING, "bypass");
    facts.setting_changed(agent::PROFILE_SETTING, "claude");
    assert_eq!(facts.mode(), Mode::Bypass);
    assert_eq!(facts.profile(), agent::config::Profile::Claude);
    facts.reset_settings();
    assert_eq!(facts.mode(), Mode::Auto);
}

#[test]
fn the_meter_rounds_down_and_warns_at_the_plan_threshold() {
    let mut facts = Facts::new(Config::default(), None);
    facts.context_usage(4_299, 10_000, agent::ContextSplit::default());
    assert_eq!(facts.percent(), Some(42));
    assert!(!facts.near_full());
    facts.context_usage(9_990, 10_000, agent::ContextSplit::default());
    assert_eq!(facts.percent(), Some(99));
    assert!(facts.near_full());
    assert!((facts.fraction() - 0.999).abs() < 1e-6);
}

#[test]
fn the_model_shows_without_its_provider() {
    let model: ModelRef = "openai:qwen3-coder".parse().unwrap();
    let facts = Facts::new(Config::default(), Some(model));
    assert_eq!(facts.model(), "qwen3-coder");
    assert!(facts.has_model());
}
