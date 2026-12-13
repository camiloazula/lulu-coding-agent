//! What each guard's finding does in each mode, as a page can show it.
//!
//! The guards have no switch: the four are compiled in, and what lulu does with
//! a finding is the mode's (`stance`, in the parent). So that a page that lists
//! the guards cannot drift from the policy, [`on_finding`] does not keep a
//! table of its own: it builds a one-finding [`Judged`] for each rule of the
//! guard and asks the real `stance`.

use capabilities_core::{
    GuardFact, ModeFact, Outcome, PermissionFacts, ProtectedAct, ProtectedFact,
};
use milo_guards::file;
use milo_guards::secrets;
use milo_guards::shell::{Effect, Rule};
use milo_guards::url;
use milo_guards::Finding;

use super::{asks_in_text, stance, Judged, Stance};
use crate::Mode;

/// A guard lulu reads a call with, in the order the pages list them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    /// The line of a `bash` call, and the commands in an MCP tool's arguments.
    Shell,
    /// The path of a `read`, `write` or `edit`, and the paths in an MCP tool's
    /// arguments.
    File,
    /// The credentials in the text a `write` or `edit` puts in a file, in a
    /// shell line, and in an MCP tool's arguments.
    Secrets,
    /// The address of a fetch, and the addresses in an MCP tool's arguments.
    Url,
}

impl Guard {
    /// Every guard, in the order a page lists them.
    pub const ALL: [Self; 4] = [Self::Shell, Self::File, Self::Secrets, Self::Url];

    /// The guard's name: the `milo-guards` feature that compiles it in.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::File => "file",
            Self::Secrets => "secrets",
            Self::Url => "url",
        }
    }

    /// What the guard reads, in a few words.
    #[must_use]
    pub const fn reads(self) -> &'static str {
        match self {
            Self::Shell => {
                "the line of a shell command, and the commands in an MCP tool's arguments"
            }
            Self::File => {
                "the path of a read, write or edit, and the paths in an MCP tool's arguments"
            }
            Self::Secrets => {
                "the keys and passwords in the text a write or edit puts in a file, in a shell \
                 line and in an MCP tool's arguments"
            }
            Self::Url => "the address of a fetch, and the addresses in an MCP tool's arguments",
        }
    }
}

/// What lulu does with a call the guard found something in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OnFinding {
    /// It asks before the call runs.
    Asks,
    /// It runs without asking.
    Runs,
    /// It runs without asking, bar a finding of one of these rules (wire
    /// names), which it denies.
    RunsBarDenied(Vec<&'static str>),
}

impl OnFinding {
    /// The outcome in words.
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Self::Asks => "asks before it runs".to_string(),
            Self::Runs => "runs without asking".to_string(),
            Self::RunsBarDenied(rules) => {
                format!("runs without asking, but denies {}", rules.join(", "))
            }
        }
    }
}

/// What `mode` does with a call that `guard` found something in, from the
/// `stance` the gate itself uses for every rule of the guard.
#[must_use]
pub fn on_finding(mode: Mode, guard: Guard) -> OnFinding {
    let mut asks = false;
    let mut denied = Vec::new();
    for (name, judged) in one_finding_each(guard) {
        match stance(mode, Some(&judged)) {
            Stance::Run => {}
            Stance::Deny(_) => denied.push(name),
            Stance::Ask | Stance::Classify => asks = true,
        }
    }
    if !denied.is_empty() {
        OnFinding::RunsBarDenied(denied)
    } else if asks {
        OnFinding::Asks
    } else {
        OnFinding::Runs
    }
}

/// The facts a page shows for `mode`: every mode, and what `mode` does with a
/// finding of each guard ([`on_finding`]).
#[must_use]
pub fn facts(mode: Mode) -> PermissionFacts {
    PermissionFacts {
        mode: mode.as_str(),
        modes: Mode::ALL
            .into_iter()
            .map(|mode| ModeFact {
                id: mode.as_str(),
                title: mode.title(),
                blurb: mode.blurb(),
            })
            .collect(),
        guards: Guard::ALL
            .into_iter()
            .map(|guard| GuardFact {
                name: guard.name(),
                reads: guard.reads(),
                on_finding: on_finding(mode, guard).words(),
            })
            .collect(),
        denied_in_bypass: denied_in_bypass(),
        protected: protected(mode),
    }
}

/// What `mode` does with each act on lulu's own folders (the protected
/// places): the one-finding call each act comes to, through the real `stance`.
/// A delete is the shell's `Delete`, which `Bypass` denies; a write by a
/// command is its `Overwrite` and a write or edit by a tool the file guard's
/// `WriteProtected`, which `Bypass` runs.
fn protected(mode: Mode) -> Vec<ProtectedFact> {
    let shell = |rule| Judged::Shell {
        findings: vec![found(rule)],
        effect: Effect::Changes,
        secrets: Vec::new(),
    };
    let file = Judged::File {
        file: vec![found(file::Rule::WriteProtected)],
        secrets: Vec::new(),
    };
    [
        (ProtectedAct::Delete, shell(Rule::Delete)),
        (ProtectedAct::WriteByCommand, shell(Rule::Overwrite)),
        (ProtectedAct::WriteByTool, file),
    ]
    .into_iter()
    .map(|(act, judged)| ProtectedFact {
        act,
        outcome: match stance(mode, Some(&judged)) {
            Stance::Run => Outcome::Runs,
            Stance::Deny(_) => Outcome::Refused,
            Stance::Ask | Stance::Classify => Outcome::Asks,
        },
    })
    .collect()
}

/// The rules of the shell guard that deny a line in `Bypass`, by wire name.
#[must_use]
pub fn denied_in_bypass() -> Vec<&'static str> {
    match on_finding(Mode::Bypass, Guard::Shell) {
        OnFinding::RunsBarDenied(rules) => rules,
        OnFinding::Asks | OnFinding::Runs => Vec::new(),
    }
}

/// A call judged for one finding of each rule of `guard`, with the rule's
/// wire name. The secrets guard has the rules that ask only: personal data in
/// a text is not a finding the gate looks at.
fn one_finding_each(guard: Guard) -> Vec<(&'static str, Judged)> {
    match guard {
        Guard::Shell => Rule::ALL
            .into_iter()
            .map(|rule| {
                (
                    rule.name(),
                    Judged::Shell {
                        findings: vec![found(rule)],
                        effect: Effect::Changes,
                        secrets: Vec::new(),
                    },
                )
            })
            .collect(),
        Guard::File => file::Rule::ALL
            .into_iter()
            .map(|rule| {
                (
                    rule.name(),
                    Judged::File {
                        file: vec![found(rule)],
                        secrets: Vec::new(),
                    },
                )
            })
            .collect(),
        Guard::Secrets => secrets::Rule::ALL
            .into_iter()
            .filter(|rule| asks_in_text(*rule))
            .map(|rule| {
                (
                    rule.name(),
                    Judged::File {
                        file: Vec::new(),
                        secrets: vec![found(rule)],
                    },
                )
            })
            .collect(),
        Guard::Url => url::Rule::ALL
            .into_iter()
            .map(|rule| (rule.name(), Judged::Url(vec![found(rule)])))
            .collect(),
    }
}

fn found<R>(rule: R) -> Finding<R> {
    Finding {
        rule,
        reason: String::new(),
        target: None,
        instead: None,
    }
}

#[cfg(test)]
mod tests;
