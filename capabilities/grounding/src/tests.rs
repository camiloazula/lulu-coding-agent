use super::*;
use std::path::Path;
use std::sync::Mutex;

use capabilities_core::history::shown_command;
use capabilities_core::{CapabilityContext, Held, ToolGate, ToolIdentity};
use serde_json::Value;

use crate::claims::is_test_path;
use crate::install::parse_install_packages;
use crate::ledger::Ledger;
use crate::limits::MAX_DIAGNOSTIC_LEN;

fn read_obs(path: &str, ok: bool) -> Observation {
    Observation {
        tool: "read".into(),
        target: Some(path.into()),
        ok,
        unchanged: false,
        effect: ShellEffect::Nothing,
        hints: Vec::new(),
        exit: None,
        diagnostic: None,
        hits: None,
        shell_hits: Vec::new(),
    }
}
fn write_obs(path: &str, ok: bool) -> Observation {
    Observation {
        tool: "write".into(),
        target: Some(path.into()),
        ok,
        unchanged: false,
        effect: ShellEffect::Nothing,
        hints: Vec::new(),
        exit: None,
        diagnostic: None,
        hits: None,
        shell_hits: Vec::new(),
    }
}
fn unchanged_write_obs(path: &str) -> Observation {
    Observation {
        unchanged: true,
        ..write_obs(path, true)
    }
}
fn bash_obs(command: &str, exit: i32, diag: &str) -> Observation {
    Observation {
        tool: "bash".into(),
        target: Some(command.into()),
        ok: true,
        unchanged: false,
        effect: ShellEffect::Ran,
        hints: verify_hints(command),
        exit: Some(exit),
        diagnostic: Some(diag.into()),
        hits: None,
        shell_hits: Vec::new(),
    }
}

mod claims_pass;
mod count_claims;
mod edits_and_install;
mod finish_gates;
mod missing_file;
mod private_registries;
mod resume;
mod unit;
mod unread_spill;
