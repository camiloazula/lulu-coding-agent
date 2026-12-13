//! Each conversation's live settings: kept values, boundaries, and late or rejected events.

use super::*;

/// A value the agent kept is read after the conversation's own choice; a
/// kept event routed after a boundary it predates (the agent's reset for
/// that boundary not seen yet) is ignored, one after the reset is kept,
/// and a choice made since the boundary is never touched.
#[test]
fn a_kept_value_yields_to_a_choice_and_goes_with_the_reset() {
    let settings = SessionSettings::default();
    let openai = ProviderName::openai();
    settings.kept("a", capability_permission::MODE_SETTING, "manual", None);
    settings.kept("a", agent::EFFORT_SETTING, "low", Some(&openai));
    assert_eq!(settings.get("a"), Some(Mode::Manual));
    assert_eq!(settings.effort("a", &openai).as_deref(), Some("low"));
    settings.answered("a", Some(Mode::Bypass));
    assert_eq!(
        settings.get("a"),
        Some(Mode::Bypass),
        "its own choice first"
    );

    // The boundary, then a choice, then the stale kept event and the reset.
    settings.boundary("b");
    settings.profile_answered("b", Profile::Claude);
    settings.kept("b", agent::PROFILE_SETTING, "off", None);
    settings.kept("b", capability_permission::MODE_SETTING, "bypass", None);
    assert_eq!(
        settings.get("b"),
        None,
        "stale: back at the configured default"
    );
    settings.reset_routed("b");
    assert_eq!(
        settings.profile("b"),
        Some(Profile::Claude),
        "the choice stays"
    );
    settings.kept("b", capability_permission::MODE_SETTING, "manual", None);
    assert_eq!(
        settings.get("b"),
        Some(Mode::Manual),
        "after the reset: kept"
    );

    // The reset routed before the boundary's reply is recorded: what was
    // kept after it stays.
    settings.reset_routed("c");
    settings.kept("c", capability_permission::MODE_SETTING, "auto", None);
    settings.boundary("c");
    assert_eq!(settings.get("c"), Some(Mode::Auto));
}

#[test]
fn a_boundary_drops_one_conversation_and_keeps_the_others() {
    let modes = SessionSettings::default();
    for (conversation, mode) in [("a", Mode::Manual), ("b", Mode::Bypass)] {
        modes.issue(conversation);
        modes.answered(conversation, Some(mode));
    }
    modes.boundary("b");
    assert_eq!(modes.get("a"), Some(Mode::Manual));
    assert_eq!(modes.get("b"), None);
}

#[test]
fn effort_is_per_conversation_and_provider_and_a_boundary_drops_it() {
    let settings = SessionSettings::default();
    settings.effort_answered("a", &ProviderName::openai(), "high");
    settings.effort_answered("b", &ProviderName::openai(), "none");
    assert_eq!(
        settings.effort("a", &ProviderName::openai()).as_deref(),
        Some("high")
    );
    assert_eq!(settings.effort("a", &ProviderName::anthropic()), None);
    settings.boundary("a");
    assert_eq!(settings.effort("a", &ProviderName::openai()), None);
    assert_eq!(
        settings.effort("b", &ProviderName::openai()).as_deref(),
        Some("none")
    );
}

#[test]
fn thinking_is_per_conversation_and_provider_and_a_boundary_drops_it() {
    let settings = SessionSettings::default();
    settings.thinking_answered("a", &ProviderName::openai(), "off");
    settings.thinking_answered("b", &ProviderName::openai(), "on");
    assert_eq!(
        settings.thinking("a", &ProviderName::openai()).as_deref(),
        Some("off")
    );
    assert_eq!(settings.thinking("a", &ProviderName::anthropic()), None);
    settings.boundary("a");
    assert_eq!(settings.thinking("a", &ProviderName::openai()), None);
    assert_eq!(
        settings.thinking("b", &ProviderName::openai()).as_deref(),
        Some("on")
    );
}

#[test]
fn the_profile_is_per_conversation_and_a_boundary_drops_it() {
    let settings = SessionSettings::default();
    settings.profile_answered("a", Profile::Claude);
    settings.profile_answered("b", Profile::Agents);
    assert_eq!(settings.profile("a"), Some(Profile::Claude));
    assert_eq!(settings.profile("c"), None);
    settings.boundary("a");
    assert_eq!(settings.profile("a"), None);
    assert_eq!(settings.profile("b"), Some(Profile::Agents));
}

#[test]
fn an_event_from_before_the_boundary_is_ignored() {
    let modes = SessionSettings::default();
    modes.issue("a");
    modes.answered("a", Some(Mode::Bypass));
    modes.boundary("a");
    // The router catches up with the change the boundary undid.
    modes.routed("a", Mode::Bypass);
    assert_eq!(modes.get("a"), None);
    // A change after the boundary is applied, whichever source is first.
    modes.issue("a");
    modes.routed("a", Mode::Auto);
    assert_eq!(modes.get("a"), Some(Mode::Auto));
    modes.answered("a", Some(Mode::Auto));
    assert_eq!(modes.get("a"), Some(Mode::Auto));
}

#[test]
fn a_late_event_never_undoes_a_newer_reply() {
    let modes = SessionSettings::default();
    for mode in [Mode::Bypass, Mode::Manual] {
        modes.issue("a");
        modes.answered("a", Some(mode));
    }
    modes.routed("a", Mode::Bypass);
    assert_eq!(modes.get("a"), Some(Mode::Manual));
    modes.routed("a", Mode::Manual);
    assert_eq!(modes.get("a"), Some(Mode::Manual));
}

#[test]
fn a_rejected_change_expects_no_event_and_an_unasked_one_applies() {
    let modes = SessionSettings::default();
    modes.issue("a");
    modes.answered("a", None);
    assert_eq!(modes.get("a"), None);
    modes.routed("a", Mode::Auto);
    assert_eq!(modes.get("a"), Some(Mode::Auto));
}
