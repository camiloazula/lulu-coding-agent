//! The convention profile: a live setting the SDK itself declares.
//!
//! A profile ([`config::Profile`]) picks the instruction files and skill
//! folders a session reads. It is not a feature, so no capability owns it:
//! the agent declares [`profile_setting`] for every bundle, and each session
//! keeps its own choice in its [`SessionState`](crate::SessionState),
//! defaulting to the configured profile. The capabilities that follow
//! conventions (`skills`, `workspace-context`) read the session's value with
//! [`SessionState::profile`](crate::SessionState::profile) on every request,
//! so a change (`AgentOp::SetSessionSetting` named [`PROFILE_SETTING`])
//! reaches the next one, and two sessions never share a profile.

use config::Profile;

use crate::LiveSetting;

/// The name frontends change the profile by.
pub const PROFILE_SETTING: &str = "profile";

/// The profile setting: every profile's canonical name, defaulting to
/// `default` (the configured one, [`config::Config::profile`]).
#[must_use]
pub fn profile_setting(default: Profile) -> LiveSetting {
    LiveSetting::new(
        PROFILE_SETTING,
        Profile::ALL
            .iter()
            .map(|profile| profile.as_str())
            .collect(),
        default.as_str(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SessionState;

    #[test]
    fn each_session_reads_its_own_profile_or_the_default() {
        let (first, second) = (SessionState::new(), SessionState::new());
        let setting = profile_setting(Profile::Agents);
        assert_eq!(setting.set(&first, "CLAUDE"), Some("claude"));
        assert_eq!(
            setting.set(&first, "codex"),
            None,
            "aliases are the frontend's"
        );
        assert_eq!(first.profile(Profile::Agents), Profile::Claude);
        assert_eq!(second.profile(Profile::Agents), Profile::Agents);
        assert_eq!(
            second.profile(Profile::Claude),
            Profile::Claude,
            "the default"
        );
    }

    #[test]
    fn every_profile_is_a_value() {
        let setting = profile_setting(Profile::Claude);
        assert_eq!(setting.default, "claude");
        for profile in Profile::ALL {
            assert_eq!(setting.canonical(profile.as_str()), Some(profile.as_str()));
        }
    }
}
