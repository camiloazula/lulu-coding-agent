//! What a typed settings command asks, decided once for every frontend:
//! `/effort`, `/thinking` and `/profile` (design spec §10), and `/resume`.
//!
//! A frontend holds the state (the model in use, the current level, whether a
//! rebuild is in flight) and passes what the decision reads; it gets back an
//! [`Ask`] to carry out: open the settings section, switch to a value, or say
//! why nothing changes. The words of every notice are built here, so the
//! terminal's transcript and the app's notices read the same. (`/mode` needs
//! the permission capability's `Mode`, which the SDK does not depend on; its
//! words are in [`present`](crate::present) like these.)

use config::{Config, ModelRef, Profile};

use crate::commands::split_save_flag;
use crate::effort::{effort_levels_for, effort_unavailable};
use crate::present::{self, Setting};

/// What a settings command asks for, from the words typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask<T> {
    /// Nothing was typed: open the setting's section, on the `focus` row when
    /// there is one.
    Open { focus: Option<String> },
    /// Switch to `value` for this session; with `save`, make it the
    /// configured default too.
    Set { value: T, save: bool },
    /// Nothing changes, and it is not an error: a notice says why.
    Notice(String),
    /// Nothing changes, and the words are an error.
    Error(String),
}

/// Why a change is refused, for a value that did not come from typed words
/// (a settings row chosen).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// Nothing to say: there is nothing to change.
    Silent,
    /// A notice.
    Notice(String),
    /// An error.
    Error(String),
}

/// What `/effort` reads of the session.
#[derive(Debug, Clone, Copy)]
pub struct EffortState<'a> {
    /// The model in use; effort is per provider, so with none there is
    /// nothing to configure.
    pub model: Option<&'a ModelRef>,
    pub cfg: &'a Config,
    /// The session's level now.
    pub current: &'a str,
    /// What the agent is rebuilding for, when it is: the valid levels and the
    /// slot the agent stores a level under both follow the provider it is
    /// rebuilding for, which a frontend learns only from the reply. A turn
    /// never blocks it, only a model, config or MCP rebuild does.
    pub blocker: Option<&'a str>,
}

/// Said while a rebuild is in flight, for the setting `noun`.
fn waiting(label: &str, noun: &str) -> String {
    format!("Still waiting for {label}; the {noun} is unchanged.")
}

/// `/effort`: open Settings › Effort. `/effort <level>` switches the current
/// session's reasoning effort for the selected provider, applied by the
/// agent at once (the next model request carries it, mid-turn included) and
/// never written to the config. `--save` also makes it the configured
/// default; `/effort --save` alone saves the current one.
#[must_use]
pub fn effort(arg: &str, state: &EffortState<'_>) -> Ask<&'static str> {
    let (words, save) = split_save_flag(arg);
    if words.is_empty() && !save {
        return Ask::Open { focus: None };
    }
    let Some(model) = state.model else {
        return Ask::Notice(
            "Choose a model first with /model: the effort levels are its provider's.".to_string(),
        );
    };
    // Checked before validating: while a rebuild is pending, the levels may be
    // the outgoing provider's, not the one the agent will check against.
    if let Some(label) = state.blocker {
        return Ask::Notice(waiting(label, "effort"));
    }
    if let Some(reason) = effort_unavailable(state.cfg, model) {
        return Ask::Error(reason.notice().to_string());
    }
    let levels = effort_levels_for(state.cfg, model);
    let requested = match words.as_slice() {
        [] => Some(state.current),
        [word] => Some(*word),
        _ => None,
    };
    // Validate against THIS provider's levels, so `max` is rejected on
    // OpenAI rather than silently clamped.
    let level =
        requested.and_then(|requested| levels.iter().find(|l| l.eq_ignore_ascii_case(requested)));
    match level {
        Some(&level) => Ask::Set { value: level, save },
        None => Ask::Error(present::unknown_setting(
            Setting::Effort,
            &words.join(" "),
            Some(model.provider.as_str()),
            &levels,
        )),
    }
}

/// Whether `level` may be set now, for a level that came from a settings row
/// (the tab's levels may be an earlier model's: checked against the provider
/// in use, as `/effort <level>` does).
pub fn check_effort(level: &str, state: &EffortState<'_>) -> Result<&'static str, Refusal> {
    let Some(model) = state.model else {
        return Err(Refusal::Silent);
    };
    if let Some(label) = state.blocker {
        return Err(Refusal::Notice(waiting(label, "effort")));
    }
    if let Some(reason) = effort_unavailable(state.cfg, model) {
        return Err(Refusal::Error(reason.notice().to_string()));
    }
    let levels = effort_levels_for(state.cfg, model);
    levels
        .iter()
        .find(|known| **known == level)
        .copied()
        .ok_or_else(|| {
            Refusal::Error(present::unknown_setting(
                Setting::Effort,
                level,
                Some(model.provider.as_str()),
                &levels,
            ))
        })
}

/// What a switched effort says: for this session, or saved as the default of
/// `provider`, and when thinking is off that the level applies once it is on.
#[must_use]
pub fn effort_message(level: &str, provider: &str, save: bool, thinking_off: bool) -> String {
    let message = if save {
        present::saved_as_default(Setting::Effort, level, Some(provider))
    } else {
        present::for_this_session(Setting::Effort, level)
    };
    // Stored while thinking is off, and used again when it is on.
    if thinking_off {
        present::applies_when_thinking_is_on(&message)
    } else {
        message
    }
}

/// What `/thinking` reads of the session.
#[derive(Debug, Clone, Copy)]
pub struct ThinkingState<'a> {
    pub has_model: bool,
    /// `on` or `off` now, when the engine has a switch to read.
    pub current: Option<&'a str>,
    /// Whether the engine's profile records an off switch.
    pub has_switch: bool,
    /// What the agent is rebuilding for ([`EffortState::blocker`]).
    pub blocker: Option<&'a str>,
}

/// `/thinking`: open Settings › Effort. `/thinking on` and `/thinking off`
/// turn the current session's thinking on or off for the selected provider,
/// applied by the agent at once and never written to the config; the effort
/// level is kept and applies again when thinking is on. `--save` also makes
/// it the configured default. Where the engine has no independent thinking
/// switch it says so, rather than map `on` or `off` onto an effort level.
#[must_use]
pub fn thinking(arg: &str, state: &ThinkingState<'_>) -> Ask<&'static str> {
    let (words, save) = split_save_flag(arg);
    if words.is_empty() && !save {
        // Open on the Thinking group's chosen row where there is one.
        return Ask::Open {
            focus: state.current.map(|state| format!("thinking:{state}")),
        };
    }
    if !state.has_model {
        return Ask::Notice(
            "Choose a model first with /model: thinking is its engine's.".to_string(),
        );
    }
    if let Some(label) = state.blocker {
        return Ask::Notice(waiting(label, "thinking"));
    }
    let requested = match words.as_slice() {
        [] => state.current,
        [word] => Some(*word),
        _ => None,
    };
    let value = requested.and_then(|requested| {
        ["on", "off"]
            .into_iter()
            .find(|value| value.eq_ignore_ascii_case(requested))
    });
    match value {
        Some(value) => Ask::Set { value, save },
        // No state given and no switch to read, or a word that is neither.
        None if requested.is_none() && !state.has_switch => {
            Ask::Error(present::THINKING_UNSUPPORTED.to_string())
        }
        None => Ask::Error(present::unknown_setting(
            Setting::Thinking,
            &words.join(" "),
            None,
            &["on", "off"],
        )),
    }
}

/// Whether thinking may be switched now, for a value that came from a
/// settings row.
pub fn check_thinking(state: &ThinkingState<'_>) -> Result<(), Refusal> {
    if !state.has_model {
        return Err(Refusal::Silent);
    }
    if let Some(label) = state.blocker {
        return Err(Refusal::Notice(waiting(label, "thinking")));
    }
    // There is a thinking switch only where the engine's profile records an
    // off switch; anywhere else this says so instead of picking an effort
    // level for `on` or `off`.
    if !state.has_switch {
        return Err(Refusal::Error(present::THINKING_UNSUPPORTED.to_string()));
    }
    Ok(())
}

/// What a switched thinking says.
#[must_use]
pub fn thinking_message(state: &str, provider: &str, save: bool) -> String {
    if save {
        present::saved_as_default(Setting::Thinking, state, Some(provider))
    } else {
        present::for_this_session(Setting::Thinking, state)
    }
}

/// `/profile`: open Settings › Profile. `/profile <profile>` switches the
/// current session, applied by the agent at once (the next model request
/// reads that profile's instruction files and skills, mid-turn included) and
/// never written to the config. `--save` also makes it the configured
/// default; `/profile --save` alone saves the current one.
#[must_use]
pub fn profile(arg: &str, current: Profile) -> Ask<Profile> {
    let (words, save) = split_save_flag(arg);
    if words.is_empty() && !save {
        return Ask::Open { focus: None };
    }
    let profile = match words.as_slice() {
        [] => Some(current),
        [word] => Profile::parse(word),
        _ => None,
    };
    let Some(value) = profile else {
        let names: Vec<&str> = Profile::ALL
            .iter()
            .map(|profile| profile.as_str())
            .collect();
        return Ask::Error(present::unknown_setting(
            Setting::Profile,
            &words.join(" "),
            None,
            &names,
        ));
    };
    Ask::Set { value, save }
}

/// Said while a rebuild is in flight, for a profile that was asked for.
#[must_use]
pub fn profile_waiting(label: &str) -> String {
    waiting(label, "profile")
}

/// What a switched profile says, on one line: what the profile reads.
#[must_use]
pub fn profile_message(profile: Profile, save: bool) -> String {
    let message = if save {
        present::saved_as_default(Setting::Profile, profile.as_str(), None)
    } else {
        present::for_this_session(Setting::Profile, profile.as_str())
    };
    format!("{message}; {}", present::profile_reads(profile))
}

/// What `/resume` (`/session` and `/sessions` are its aliases) asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resume {
    /// The sessions picker, `limit` of them; archived sessions are left out.
    Pick { limit: usize },
    /// The sessions picker over the archived sessions alone, `limit` of them.
    PickArchived { limit: usize },
    /// Load the session `id`.
    Load(String),
    /// Ask to delete the session `id` (a destructive action always asks).
    Delete(String),
    /// Said for words that fit no form.
    Usage(String),
}

/// The flag that lists the archived sessions, alone, in place of the others.
pub const ARCHIVED_FLAG: &str = "--archived";

/// Read what follows `/resume`: nothing (the picker), `list`, `--archived`
/// (the archived sessions), `load <id>`, `delete <id>`, or one word, a
/// session's id.
#[must_use]
pub fn resume(arg: &str) -> Resume {
    let (sub, sub_arg) = crate::commands::command_parts(arg);
    match sub.to_ascii_lowercase().as_str() {
        "" => Resume::Pick { limit: 50 },
        "list" if sub_arg.eq_ignore_ascii_case(ARCHIVED_FLAG) => {
            Resume::PickArchived { limit: 20 }
        }
        "list" => Resume::Pick { limit: 20 },
        ARCHIVED_FLAG if sub_arg.is_empty() => Resume::PickArchived { limit: 50 },
        "load" if sub_arg.is_empty() => Resume::Usage("Usage: /resume <id>".to_string()),
        "load" => Resume::Load(sub_arg.to_string()),
        "delete" if sub_arg.is_empty() => Resume::Usage("Usage: /resume delete <id>".to_string()),
        "delete" => Resume::Delete(sub_arg.to_string()),
        // One word: a session's id.
        _ if sub_arg.is_empty() => Resume::Load(sub.to_string()),
        _ => Resume::Usage(format!(
            "Unknown resume argument: {arg}. Use /resume [id], /resume --archived or /resume delete <id>."
        )),
    }
}

/// What `/copy` asks: nothing typed is the last answer, `/copy 2` the one
/// before it, and so on (`Transcript::answer_back`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CopyAsk {
    /// Put `text`, scrubbed, on the clipboard and then say `copied`.
    Text { text: String, copied: String },
    /// Nothing to copy, and it is not an error: a notice says why.
    Notice(String),
    /// The words fit no form.
    Usage(String),
}

/// Read what follows `/copy` against the answers `transcript` holds.
#[must_use]
pub fn copy(arg: &str, transcript: &crate::turn::Transcript) -> CopyAsk {
    let arg = arg.trim();
    let back = if arg.is_empty() {
        1
    } else {
        match arg.parse::<usize>() {
            Ok(back) if back > 0 => back,
            _ => return CopyAsk::Usage(present::COPY_USAGE.to_string()),
        }
    };
    match transcript.answer_back(back) {
        Some(answer) => {
            let text = capabilities_core::sanitize_text(&answer).into_owned();
            let chars = text.chars().count();
            let copied = if back == 1 {
                present::copied_last_response(chars)
            } else {
                present::copied_response_back(back, chars)
            };
            CopyAsk::Text { text, copied }
        }
        None if back == 1 => CopyAsk::Notice(present::NOTHING_TO_COPY.to_string()),
        None => CopyAsk::Notice(present::no_response_back(back, transcript.answer_count())),
    }
}

/// Said for a verb that is no command.
#[must_use]
pub fn unknown_command(verb: &str) -> String {
    format!("Unknown command: {verb}. Type /keys to see every command.")
}

/// Said when a capability's command did not handle its verb.
#[must_use]
pub fn unhandled_command(verb: &str) -> String {
    format!("Capability did not handle {verb}. Type /keys to see every command.")
}
