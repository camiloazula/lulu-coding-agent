//! `/sandbox` (§10, `docs/design/sandbox.md`): the OS sandbox the model's
//! commands run in, on or off, and each of its switches. What it takes, does
//! and says is here, once; a frontend opens its own Settings page for the
//! bare command and saves through its own writer.
//!
//! The settings are the io capability's (`capabilities_core::sandbox`), and
//! global: a change applies to every session's next command, so the words
//! never say "for this session".

use capabilities_core::sandbox::{self as keys, Settings, Support, PLATFORM_HAS_SANDBOX};
use config::Config;

/// What `/sandbox <arg>` asks of a frontend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// The bare command: Settings › Capabilities on io's sandbox switches
    /// (an editor, which has no sheet, says [`state`] instead).
    Open,
    /// Save `key` as `on` ([`apply`]), reload, and say `said`.
    Set {
        key: &'static str,
        on: bool,
        said: String,
    },
    /// Say this; nothing changes (Windows).
    Say(String),
    /// The arguments are not a form of the command: the usage.
    Error(String),
}

/// The usage line, as every frontend shows it on a bad argument.
pub const USAGE: &str =
    "Usage: /sandbox [on | off | network on|off | secrets on|off | processes on|off]";

/// What a platform without the sandbox says to every form of the command.
pub const UNAVAILABLE: &str = "The sandbox is unavailable on Windows: commands run without it.";

/// A switch's name as the command takes it, its key, and how its notice
/// names it.
const SWITCHES: &[(&str, &str, &str)] = &[
    ("network", keys::NETWORK, "Sandbox network"),
    ("secrets", keys::SECRETS, "Hiding credentials from commands"),
    (
        "credentials",
        keys::SECRETS,
        "Hiding credentials from commands",
    ),
    ("processes", keys::PROCESSES, "Signals to other processes"),
    ("signals", keys::PROCESSES, "Signals to other processes"),
];

/// `/sandbox` with whatever followed it.
#[must_use]
pub fn parse(arg: &str) -> Ask {
    if !PLATFORM_HAS_SANDBOX {
        return Ask::Say(UNAVAILABLE.to_string());
    }
    let words: Vec<String> = arg.split_whitespace().map(str::to_lowercase).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let on_off = |word: &str| match word {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    };
    match words.as_slice() {
        [] => Ask::Open,
        [word] => match on_off(word) {
            Some(on) => set(keys::SANDBOX, on, "Sandbox"),
            None => Ask::Error(USAGE.to_string()),
        },
        [name, word] => {
            let switch = SWITCHES.iter().find(|(switch, _, _)| switch == name);
            match (switch, on_off(word)) {
                (Some((_, key, label)), Some(on)) => set(key, on, label),
                _ => Ask::Error(USAGE.to_string()),
            }
        }
        _ => Ask::Error(USAGE.to_string()),
    }
}

fn set(key: &'static str, on: bool, label: &str) -> Ask {
    Ask::Set {
        key,
        on,
        said: saved(label, on),
    }
}

/// What a saved switch says: global, from each session's next turn (the
/// command waits for a turn in flight, and a session that is running one
/// takes the new config when it ends). Another lulu running takes it when it
/// starts again.
#[must_use]
pub fn saved(label: &str, on: bool) -> String {
    let state = if on { "on" } else { "off" };
    format!("{label} {state}. Applies from each session's next turn.")
}

/// Save `key` as `on` in `cfg` (the io capability's settings).
pub fn apply(cfg: &mut Config, key: &str, on: bool) {
    cfg.set_capability_config_value(keys::CAPABILITY, key, serde_json::Value::Bool(on));
}

/// The sandbox as `cfg` sets it, in `/status`'s words: `Sandbox: on (Seatbelt)
/// · network on · …`. What the kernel itself allows (a Linux without
/// Landlock) is `/status`'s, which asks it.
#[must_use]
pub fn state(cfg: &Config) -> String {
    let (support, signals_scoped) = keys::kernel();
    let words = Settings::from_config(cfg).status_words(&support, signals_scoped);
    match support {
        Support::Unavailable { .. } if !PLATFORM_HAS_SANDBOX => UNAVAILABLE.to_string(),
        _ => format!("Sandbox: {words}. {USAGE}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(unix, not(lulu_no_sandbox)))]
    #[test]
    fn each_form_names_the_key_it_saves() {
        assert_eq!(parse(""), Ask::Open);
        assert_eq!(parse("  "), Ask::Open);
        let cases = [
            ("off", keys::SANDBOX, false),
            ("ON", keys::SANDBOX, true),
            ("network off", keys::NETWORK, false),
            ("secrets on", keys::SECRETS, true),
            ("credentials off", keys::SECRETS, false),
            ("processes off", keys::PROCESSES, false),
            ("signals on", keys::PROCESSES, true),
        ];
        for (arg, key, on) in cases {
            match parse(arg) {
                Ask::Set {
                    key: got, on: was, ..
                } => assert_eq!((got, was), (key, on), "{arg}"),
                other => panic!("{arg}: {other:?}"),
            }
        }
        for bad in [
            "maybe",
            "network",
            "network maybe",
            "disk off",
            "off now please",
        ] {
            assert_eq!(parse(bad), Ask::Error(USAGE.to_string()), "{bad}");
        }
    }

    #[cfg(all(unix, not(lulu_no_sandbox)))]
    #[test]
    fn a_saved_switch_says_it_applies_to_every_session() {
        let Ask::Set { said, .. } = parse("network off") else {
            panic!("a set");
        };
        assert_eq!(
            said,
            "Sandbox network off. Applies from each session's next turn."
        );
    }

    #[cfg(all(unix, not(lulu_no_sandbox)))]
    #[test]
    fn a_change_is_what_the_io_capability_reads() {
        let mut cfg = Config::default();
        assert!(Settings::from_config(&cfg).enabled);
        apply(&mut cfg, keys::SANDBOX, false);
        apply(&mut cfg, keys::NETWORK, false);
        let settings = Settings::from_config(&cfg);
        assert!(!settings.enabled && !settings.network);
        assert!(state(&cfg).starts_with("Sandbox: off."), "{}", state(&cfg));
    }

    #[cfg(any(not(unix), lulu_no_sandbox))]
    #[test]
    fn every_form_says_the_sandbox_is_unavailable_on_windows() {
        for arg in ["", "off", "network off", "nonsense"] {
            assert_eq!(parse(arg), Ask::Say(UNAVAILABLE.to_string()), "{arg}");
        }
        assert_eq!(state(&Config::default()), UNAVAILABLE);
    }
}
