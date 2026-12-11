//! `/sandbox` (§10, `docs/design/sandbox.md`): the OS sandbox the model's
//! commands run in, on or off, and each of its switches. What it takes, does
//! and says is here, once; a frontend opens its own Settings page (Security,
//! `commands::security`) for the bare command and saves through its own
//! writer.
//!
//! The settings are the io capability's (`capabilities_core::sandbox`), and
//! global: a change applies to every session's next command, so the words
//! never say "for this session".

use std::path::PathBuf;

use capabilities_core::sandbox::{self as keys, Refusal, Settings, PLATFORM_HAS_SANDBOX};
use config::Config;

use crate::commands::security::DORMANT_NOTE;

/// What `/sandbox <arg>` asks of a frontend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ask {
    /// The bare command: Settings › Security on the sandbox's switches (an
    /// editor, which has no sheet, says the page's Markdown and [`USAGE`]).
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

/// `/sandbox` with whatever followed it, in `cfg`, the config in force: a
/// switch saved while `sandbox` is off says it applies when Sandbox is on
/// ([`DORMANT_NOTE`]).
#[must_use]
pub fn parse(arg: &str, cfg: &Config) -> Ask {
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
            Some(on) => set(keys::SANDBOX, on, "Sandbox", cfg),
            None => Ask::Error(USAGE.to_string()),
        },
        [name, word] => {
            let switch = SWITCHES.iter().find(|(switch, _, _)| switch == name);
            match (switch, on_off(word)) {
                (Some((_, key, label)), Some(on)) => set(key, on, label, cfg),
                _ => Ask::Error(USAGE.to_string()),
            }
        }
        _ => Ask::Error(USAGE.to_string()),
    }
}

fn set(key: &'static str, on: bool, label: &str, cfg: &Config) -> Ask {
    let said = if key != keys::SANDBOX && !Settings::from_config(cfg).enabled {
        // Saved all the same, and kept for when the sandbox is on again.
        format!("{label} {}. {DORMANT_NOTE}", if on { "on" } else { "off" })
    } else {
        saved(label, on)
    };
    Ask::Set { key, on, said }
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

/// The notice a session opens with when the sandbox is on and no command
/// can run in `workspace_dirs` (lulu started from a folder its commands may
/// write, a workspace that holds the home folder): the reason and the fix, so
/// the person hears it before the model's first command is refused. `None`
/// when commands can run, the sandbox is off or the platform has none.
/// Shown at every session start, not once a folder: a session that cannot run
/// a command should say so each time.
#[must_use]
pub fn start_notice(cfg: &Config, workspace_dirs: &[PathBuf]) -> Option<String> {
    if !PLATFORM_HAS_SANDBOX {
        return None;
    }
    keys::blocked(workspace_dirs, &Settings::from_config(cfg)).map(|refusal| notice_of(&refusal))
}

/// The notice's words for `refusal`. A path in them is the person's own and
/// may hold a terminal control.
fn notice_of(refusal: &Refusal) -> String {
    let said = refusal.to_string();
    let notice = format!(
        "The sandbox is on, but commands cannot run: {}. See /security.",
        said.trim_end_matches('.')
    );
    capabilities_core::mark_hostile(&notice).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notice_gives_the_reason_the_fix_and_where_to_look() {
        let refusal = Refusal {
            brief: "a few words".to_string(),
            why: "this program runs from /work/lulu/target/debug/lulu-app".to_string(),
            fix: Some("Run an installed lulu.".to_string()),
        };
        assert_eq!(
            notice_of(&refusal),
            "The sandbox is on, but commands cannot run: this program runs from \
             /work/lulu/target/debug/lulu-app. Run an installed lulu. See /security."
        );
        // A reason with no fix, as the kernel words it, keeps one full stop.
        assert_eq!(
            notice_of(&Refusal::said("Landlock not available.")),
            "The sandbox is on, but commands cannot run: Landlock not available. See /security."
        );
        let hostile = Refusal::said("run from /work/a\u{1b}[2Jb");
        assert!(!notice_of(&hostile).contains('\u{1b}'));
    }

    #[test]
    fn nothing_is_said_while_no_check_is_recorded() {
        // This libtest binary never calls `enter`, so nothing can be asked.
        assert_eq!(start_notice(&Config::default(), &[]), None);
    }

    #[cfg(all(unix, not(lulu_no_sandbox)))]
    #[test]
    fn each_form_names_the_key_it_saves() {
        assert_eq!(parse("", &Config::default()), Ask::Open);
        assert_eq!(parse("  ", &Config::default()), Ask::Open);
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
            match parse(arg, &Config::default()) {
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
            assert_eq!(
                parse(bad, &Config::default()),
                Ask::Error(USAGE.to_string()),
                "{bad}"
            );
        }
    }

    #[cfg(all(unix, not(lulu_no_sandbox)))]
    #[test]
    fn a_saved_switch_says_it_applies_to_every_session() {
        let Ask::Set { said, .. } = parse("network off", &Config::default()) else {
            panic!("a set");
        };
        assert_eq!(
            said,
            "Sandbox network off. Applies from each session's next turn."
        );
    }

    /// While the sandbox is off a saved switch changes nothing yet: the reply
    /// says it applies when Sandbox is on. The switch itself, and any switch
    /// with the sandbox on, say what they always said.
    #[cfg(all(unix, not(lulu_no_sandbox)))]
    #[test]
    fn a_switch_saved_while_the_sandbox_is_off_says_it_applies_when_it_is_on() {
        let mut cfg = Config::default();
        apply(&mut cfg, keys::SANDBOX, false);
        let said = |arg: &str, cfg: &Config| match parse(arg, cfg) {
            Ask::Set { said, .. } => said,
            other => panic!("{arg}: {other:?}"),
        };
        assert_eq!(
            said("network off", &cfg),
            "Sandbox network off. Applies when Sandbox is on."
        );
        assert_eq!(
            said("secrets on", &cfg),
            "Hiding credentials from commands on. Applies when Sandbox is on."
        );
        assert_eq!(
            said("processes off", &cfg),
            "Signals to other processes off. Applies when Sandbox is on."
        );
        assert_eq!(
            said("on", &cfg),
            "Sandbox on. Applies from each session's next turn."
        );
        assert_eq!(
            said("off", &cfg),
            "Sandbox off. Applies from each session's next turn."
        );
        apply(&mut cfg, keys::SANDBOX, true);
        assert_eq!(
            said("network off", &cfg),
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
    }

    #[cfg(any(not(unix), lulu_no_sandbox))]
    #[test]
    fn every_form_says_the_sandbox_is_unavailable_on_windows() {
        for arg in ["", "off", "network off", "nonsense"] {
            assert_eq!(
                parse(arg, &Config::default()),
                Ask::Say(UNAVAILABLE.to_string()),
                "{arg}"
            );
        }
    }
}
