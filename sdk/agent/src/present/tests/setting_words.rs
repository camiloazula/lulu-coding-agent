//! Tests of a setting's notices, the aside's notice and the waiting words.

/// A setting's notices read as the TUI's (§9.9).
#[test]
fn a_settings_notices_say_where_the_change_goes() {
    use super::{for_this_session_only, saved_as_default, SessionSetting};
    assert_eq!(
        for_this_session_only(SessionSetting::Mode, "bypass", "model change"),
        "Permission mode is bypass for this session; not saved while waiting for model change"
    );
    assert_eq!(
        saved_as_default(SessionSetting::Effort, "high", Some("openai")),
        "Saved as default: effort high for openai"
    );
    assert_eq!(
        saved_as_default(SessionSetting::Mode, "auto", None),
        "Saved as default: permission mode auto"
    );
    assert_eq!(super::delete_session("3fa2c1"), "Delete session 3fa2c1");
}

/// The aside's notice is its title and the question (§9.17).
#[test]
fn an_asides_notice_is_its_title_and_the_question() {
    assert_eq!(super::aside_notice("why?"), "Aside · why?");
    assert_eq!(
        super::notice(&super::aside_notice("why?")),
        "→ Aside · why?"
    );
}

#[test]
fn a_title_row_says_where_a_setting_is_kept() {
    assert_eq!(
        super::saved_scope("~/.lulu", false),
        "saved to ~/.lulu/config.yaml"
    );
    assert_eq!(
        super::saved_scope("~/.lulu", true),
        "saved to ~/.lulu/config.yaml · API keys in the OS keyring"
    );
}

#[test]
fn something_that_waits_for_the_turn_says_so() {
    assert_eq!(
        super::finish_turn_first("reloading MCP servers"),
        "Finish or cancel the current turn before reloading MCP servers."
    );
}
