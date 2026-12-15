//! The words for a setting: reasoning and effort, where a change lasts, profiles and asides.

use super::FACT_SEPARATOR;

/// A session setting a command changes (§9.9): the permission mode, the
/// reasoning effort or the convention profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionSetting {
    Mode,
    Effort,
    Thinking,
    Profile,
}

impl SessionSetting {
    /// Its name at the start of a notice: `Permission mode`.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Mode => "Permission mode",
            Self::Effort => "Effort",
            Self::Thinking => "Thinking",
            Self::Profile => "Profile",
        }
    }

    /// Its name inside a notice: `permission mode`.
    #[must_use]
    pub const fn words(self) -> &'static str {
        match self {
            Self::Mode => "permission mode",
            Self::Effort => "effort",
            Self::Thinking => "thinking",
            Self::Profile => "profile",
        }
    }
}

/// The reasoning a session runs at, in the words every frontend shows:
/// `Thinking: on · Effort: low`, `Thinking: off` (the effort is
/// kept, but without thinking there is none to show), or just
/// `Effort: low` on an engine with no independent thinking switch, where there
/// is no `thinking` to show; empty with neither. `thinking` is `Some` only
/// for an engine that has the switch.
#[must_use]
pub fn reasoning(thinking: Option<&str>, effort: Option<&str>) -> String {
    match (thinking, effort) {
        (Some("off"), _) => "Thinking: off".to_string(),
        (Some(state), Some(level)) => {
            format!("Thinking: {state}{FACT_SEPARATOR}Effort: {level}")
        }
        (Some(state), None) => format!("Thinking: {state}"),
        (None, Some(level)) => format!("Effort: {level}"),
        (None, None) => String::new(),
    }
}

/// The reasoning in one or two words, for a place that already says it is
/// the reasoning (the app's tray, behind its brain icon): the effort's title
/// while thinking is on or has no switch (`Low`), `Off` while thinking is
/// off, `On` where there is a switch and no effort; empty with neither. The
/// full sentence is [`reasoning`]'s.
#[must_use]
pub fn reasoning_brief(thinking: Option<&str>, effort: Option<&str>) -> String {
    match (thinking, effort) {
        (Some("off"), _) => "Off".to_string(),
        (_, Some(level)) => effort_title(level),
        (Some(state), None) => effort_title(state),
        (None, None) => String::new(),
    }
}

/// An effort level, or a thinking state, as a choice's name: `xhigh` is
/// `Extra`, any other its own word with a capital (`none` is `None`, `max`
/// is `Max`, `on` is `On`).
#[must_use]
pub fn effort_title(level: &str) -> String {
    if level == "xhigh" {
        return "Extra".to_string();
    }
    let mut chars = level.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

/// What `/thinking` says where the engine has no independent thinking switch
/// recorded: it reports that instead of mapping `on` or `off` onto some effort
/// level.
pub const THINKING_UNSUPPORTED: &str = "This engine has no independent thinking switch: lulu has not detected it yet or has no recorded off switch for it. Use /effort to set how much it reasons.";

/// What `/effort` says where the engine ignores a reasoning-effort hint (its
/// profile records it, measured or documented) or the model's list says it
/// takes none: there is no level to set, and lulu sends none. `/thinking`
/// still works where the engine has a switch.
pub const EFFORT_IGNORED: &str = "This engine or model takes no reasoning-effort hint, so there is no effort to set and lulu sends none. Use /thinking to turn its thinking on or off where it has a switch.";

/// What `/effort` says where lulu cannot tell which levels the engine or model
/// takes (no list read for it, no engine row, none declared): it offers and
/// sends none, because it will not claim a control it cannot back (#356).
pub const EFFORT_UNKNOWN: &str = "lulu does not know which reasoning-effort levels this engine or model takes, so it offers and sends none. Declare them under the provider in your config (effort_levels: [low, medium, high]; names the protocol does not have are ignored), or run `lulu engine check --efforts` to find out.";

/// An effort notice said while thinking is off: the level
/// is stored, and applies once thinking is turned on.
#[must_use]
pub fn applies_when_thinking_is_on(notice: &str) -> String {
    format!("{notice}; it applies when thinking is on")
}

/// The notice for a change the session took that could not be saved yet,
/// because the agent is rebuilding for `waiting` (§9.9): `Permission mode is
/// bypass for this session; not saved while waiting for model change`.
/// A change is saved as the default otherwise ([`saved_as_default`]).
#[must_use]
pub fn for_this_session_only(setting: SessionSetting, value: &str, waiting: &str) -> String {
    format!(
        "{} is {value} for this session; not saved while waiting for {waiting}",
        setting.label()
    )
}

/// The notice for a change saved as the default (§9.9): `Saved as default:
/// effort high for openai`; `for` names the provider an effort is saved
/// for.
#[must_use]
pub fn saved_as_default(setting: SessionSetting, value: &str, provider: Option<&str>) -> String {
    let mut notice = format!("Saved as default: {} {value}", setting.words());
    if let Some(provider) = provider {
        notice.push_str(" for ");
        notice.push_str(provider);
    }
    notice
}

/// What a convention profile reads, after its notice (§9.9): `it reads
/// AGENTS.md and the skills in .agents/skills`.
#[must_use]
pub fn profile_reads(profile: config::Profile) -> String {
    if profile.instruction_files().is_empty() && profile.skill_roots().is_empty() {
        return "it reads no guide and no skills".to_string();
    }
    format!(
        "it reads {} and the skills in {}",
        profile.instruction_files().join(", "),
        profile.skill_roots().join(", ")
    )
}

/// The aside card's title (§9.17).
pub const ASIDE: &str = "Aside";

/// What `/aside` with no question says (§9.17).
pub const ASIDE_NEEDS_QUESTION: &str = "Ask a question after /aside.";

/// The notice an aside's answer follows (§9.17): `Aside · <question>`.
#[must_use]
pub fn aside_notice(question: &str) -> String {
    format!("{ASIDE}{FACT_SEPARATOR}{question}")
}

#[cfg(test)]
mod profile_reads_tests {
    use super::profile_reads;
    use config::Profile;

    #[test]
    fn each_profile_says_what_it_reads_and_off_reads_nothing() {
        assert_eq!(
            profile_reads(Profile::Claude),
            "it reads CLAUDE.md and the skills in .claude/skills"
        );
        assert_eq!(
            profile_reads(Profile::Off),
            "it reads no guide and no skills"
        );
    }
}
