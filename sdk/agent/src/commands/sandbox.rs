//! `/sandbox`: the OS sandbox the model's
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

use crate::commands::security::{waits_for_sandbox, DORMANT_NOTE};

/// What `/sandbox <arg>` asks of a frontend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SandboxAsk {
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
    (
        "secrets",
        keys::SECRETS,
        "Hiding credentials from commands and hooks",
    ),
    (
        "credentials",
        keys::SECRETS,
        "Hiding credentials from commands and hooks",
    ),
    ("processes", keys::PROCESSES, "Signals to other processes"),
    ("signals", keys::PROCESSES, "Signals to other processes"),
];

/// `/sandbox` with whatever followed it, in `cfg`, the config in force: a
/// switch that needs the sandbox, saved while `sandbox` is off, says it
/// applies when Sandbox is on ([`DORMANT_NOTE`]).
#[must_use]
pub fn parse(arg: &str, cfg: &Config) -> SandboxAsk {
    if !PLATFORM_HAS_SANDBOX {
        return SandboxAsk::Say(UNAVAILABLE.to_string());
    }
    let words: Vec<String> = arg.split_whitespace().map(str::to_lowercase).collect();
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let on_off = |word: &str| match word {
        "on" => Some(true),
        "off" => Some(false),
        _ => None,
    };
    match words.as_slice() {
        [] => SandboxAsk::Open,
        [word] => match on_off(word) {
            Some(on) => set(keys::SANDBOX, on, "Sandbox", cfg),
            None => SandboxAsk::Error(USAGE.to_string()),
        },
        [name, word] => {
            let switch = SWITCHES.iter().find(|(switch, _, _)| switch == name);
            match (switch, on_off(word)) {
                (Some((_, key, label)), Some(on)) => set(key, on, label, cfg),
                _ => SandboxAsk::Error(USAGE.to_string()),
            }
        }
        _ => SandboxAsk::Error(USAGE.to_string()),
    }
}

fn set(key: &'static str, on: bool, label: &str, cfg: &Config) -> SandboxAsk {
    let said = if waits_for_sandbox(key) && !Settings::from_config(cfg).enabled {
        // Saved all the same, and kept for when the sandbox is on again.
        format!("{label} {}. {DORMANT_NOTE}", if on { "on" } else { "off" })
    } else {
        saved(label, on)
    };
    SandboxAsk::Set { key, on, said }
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
mod tests;
