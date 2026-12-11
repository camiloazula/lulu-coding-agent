//! The convention profile: a live setting the SDK itself declares.
//!
//! A profile ([`config::Profile`]) picks the instruction files and skill
//! folders a session reads. It is not a feature, so no capability owns it:
//! the agent declares [`profile_setting`] for every bundle, and each session
//! keeps its own choice in its [`SessionState`], defaulting to the configured
//! profile. The capabilities that follow conventions (`skills`,
//! `workspace-context`) read the session's value with
//! [`SessionState::profile`] on every request, so a change
//! (`AgentOp::SetSessionSetting` named [`PROFILE_SETTING`]) reaches the next
//! one, and two sessions never share a profile.

use config::Profile;

use crate::{LiveSetting, SessionState};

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

impl SessionState {
    /// The profile this session uses: its own choice, else `default`, the
    /// configured one.
    #[must_use]
    pub fn profile(&self, default: Profile) -> Profile {
        Profile::parse(profile_setting(default).current(self)).unwrap_or(default)
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    #[test]
    fn each_session_reads_its_own_profile_or_the_default() {
        let (a, b) = (SessionState::new(), SessionState::new());
        let setting = profile_setting(Profile::Agents);
        assert_eq!(setting.set(&a, "CLAUDE"), Some("claude"));
        assert_eq!(setting.set(&a, "codex"), None, "aliases are the frontend's");
        assert_eq!(a.profile(Profile::Agents), Profile::Claude);
        assert_eq!(b.profile(Profile::Agents), Profile::Agents);
        assert_eq!(b.profile(Profile::Claude), Profile::Claude, "the default");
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
