//! What the guards (`milo-guards`) mean for each mode: the tables of
//! the policy, and the glue that reads a call's input for a guard.
//!
//! The shell guard reads a `bash` call's line:
//!
//! | Mode | Safe line that only reads inside the workspace | Other safe line | Risky line |
//! |---|---|---|---|
//! | `Manual` | runs, no question | asks, a session rule may cover it | asks with the findings; allow once or deny only |
//! | `Auto` | runs, no question and no classifier request | runs, the same | asks with the findings; allow once or deny only |
//! | `Bypass` | runs | runs | runs, but a [`denies_in_bypass`] rule denies it without asking |
//!
//! A line "only reads inside the workspace" when the guard's [`Effect`] for it
//! is `ReadsOnly(Reach::Workspace)`: every program in it is a known reader,
//! nothing is written, and every place it reads is in a workspace folder, a
//! temporary file or the null device (`ls`, `git status`, `rg TODO src`,
//! `cat src/main.rs`). The guard's secrets are places under the home folder
//! and the system, not names, so a file inside the workspace runs unasked
//! whatever it holds (`cat .env`, `cat secrets/id_rsa`, `cat server.pem`), as
//! the `read` tool allows. The guard judges a path as written, never on disk,
//! so `judge` looks at the places such a line reads on the disk too (`reach`):
//! a symlink in the workspace that points out of it makes the line
//! read beyond it. A line that reads beyond
//! the workspace (`cat /etc/passwd`, `grep -r password ~`,
//! `cat ~/.ssh/id_ed25519`), that changes the machine (`mkdir build`,
//! `cat a > b`) or that the guard cannot read in full (`./script.sh`,
//! `cat $f`) is the other safe line, and any [`Effect`] the guard learns later
//! falls to the ask. `Manual` promises to ask before anything that changes
//! the machine or reads beyond the workspace.
//!
//! The file guard reads the path a `read`, `write` or `edit` call names (and
//! the root a search names), before the read-only shortcut. The io tools
//! touch the place the gate judged and refuse nothing on their own, so this
//! table is the whole decision on where a file call may reach. A `read` with
//! no finding is not judged at all (`None`) and runs as it always did, bar one
//! that `Manual` finds lands beyond the workspace on the disk
//! ([`Judged::ReadBeyond`], lulu's own `read_outside`). A `write` or an `edit`
//! is always judged, because a safe one is a different row from a risky one:
//!
//! | Mode | `read` | `read` beyond the workspace | `write` or `edit` with no finding | With a finding |
//! |---|---|---|---|---|
//! | `Manual` | runs; asks only with a finding | asks; a rule for the folder may cover it | asks, a session rule may cover it | asks with the findings; allow once or deny only, bar `write_outside` alone (a rule for the folder) |
//! | `Auto` | runs; asks only with a finding | runs | runs, no question and no classifier request | asks with the findings; the classifier is not consulted |
//! | `Bypass` | runs | runs | runs | runs ([`denies_file_in_bypass`] denies nothing) |
//!
//! The secrets guard reads the text a `write` puts in a file (its `content`) and
//! the text an `edit` puts in (its `new_str`), and its findings join the file
//! guard's for that call: the question shows every one, by the guard's own rule
//! name. A finding asks like any file finding, and a risky call has no session
//! rule:
//!
//! | Mode | `write` or `edit` of text with no credential | Text with a credential |
//! |---|---|---|
//! | `Manual` | asks, a session rule may cover it | asks with the findings; allow once or deny only |
//! | `Auto` | runs, no question and no classifier request | asks with the findings; the classifier is not consulted |
//! | `Bypass` | runs | runs ([`denies_secret_in_bypass`] denies nothing) |
//!
//! Only a credential asks ([`asks_in_text`]): a key, a token, a password, a
//! private key. Personal data in the text (an email, a phone number, a card or
//! id number, a public address) is what ordinary source holds and does not. A
//! `.env` file (or one of its environments, `.env.local`: `ENV_SEGMENTS`) inside
//! the workspace is where a project keeps its credentials, so its text is not
//! read at all. A `read` is not judged for what
//! the file holds: a key already in a file is not the agent's doing.
//!
//! The URL guard reads the address a `web_fetch` call
//! opens, and the `url`, `uri` and `href`
//! string arguments of an MCP tool call (a discovered `mcp__server__tool`, or
//! the `arguments` of `mcp_call_tool`), before the read-only shortcut. An
//! address reached on its own (a redirect, a click) is judged with the same
//! guard by `web_fetch` at each hop, or by the plugins' egress proxy for a
//! plugin's server, never here:
//!
//! | Mode | Address with no finding | Address with a finding |
//! |---|---|---|
//! | `Manual` | as any call of the tool | asks with the findings, every time (no session rule covers an address) |
//! | `Auto` | as any call of the tool | asks with the findings; the classifier is not consulted |
//! | `Bypass` | as any call of the tool | runs ([`denies_url_in_bypass`] denies nothing) |
//!
//! `Bypass` promises never to interrupt, not to accept anything: the seven
//! shell rules that deny there are the ones where a weak local model being
//! wrong once costs a disk, a home directory, a running system, a key sent
//! off the machine, a database's data or a deployed resource, none of which
//! can be taken back. A tool no
//! guard reads is decided as it always was (in `Auto`, by the classifier).

use capabilities_core::guard_paths::{self, judge_address};
use capabilities_core::{
    fetches_url, mcp_addresses, mcp_commands, mcp_paths, mcp_texts, CapabilityContext,
    ToolIdentity, CONTENT_ARG, MCP_CALL_TOOL, MCP_GET_PROMPT, MCP_TOOL_PREFIX, PATH_ARG,
    READ_OUTSIDE_RULE, REPLACEMENT_ARG, URL_ARG,
};
use config::StorageDirs;
use milo_guards::file::{self, Access};
use milo_guards::secrets;
use milo_guards::shell::{effect, judge as judge_line, Effect, Reach, Rule};
use milo_guards::url;
use milo_guards::{Finding, RuleName};
use model::RiskFinding;
use serde_json::Value;

use crate::Mode;

mod bypass;
mod file_access;
mod reach;
mod scripts;
mod short_names;
mod summary;

use bypass::{
    asks_in_text, bypass_denial, denies_file_in_bypass, denies_in_bypass, denies_secret_in_bypass,
    denies_url_in_bypass,
};
use file_access::{judge_declared, judge_file, secrets_found, READS_BEYOND};

pub use summary::{denied_in_bypass, facts, on_finding, Guard, OnFinding};

/// What a guard found in a call.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Judged {
    /// A `bash` call: every finding of the shell guard (none: the line is
    /// safe), what the line does to the machine, and the credentials the
    /// secrets guard found written into the line itself (a token pasted
    /// after `Authorization:`, a key in an `export`), which leave the machine
    /// with it. The line is safe only when both lists are empty.
    Shell {
        findings: Vec<Finding<Rule>>,
        effect: Effect,
        secrets: Vec<Finding<secrets::Rule>>,
    },
    /// A fetch the URL guard found something in. An address with no finding
    /// is not judged at all (`None`): its call is decided as any call of its
    /// tool is.
    Url(Vec<Finding<url::Rule>>),
    /// A `read`, `write` or `edit`: what the file guard found in its path
    /// (none: the path is safe) and, for a `write` or an `edit`, what the
    /// secrets guard found in the text it puts in the file (none: it holds no
    /// credential, or the file is a `.env`). One variant holds both so that
    /// the question shows every finding of the call together, and the call is
    /// safe only when both lists are empty. A `read` with no finding is not
    /// judged at all (`None`); a write always is.
    File {
        file: Vec<Finding<file::Rule>>,
        secrets: Vec<Finding<secrets::Rule>>,
    },
    /// A `read` or a search the file guard found nothing in, whose path lands
    /// beyond the workspace on the disk (under no workspace folder, the Lulu
    /// home or a temporary folder): the place, absolute, as the tool will
    /// touch it. Only `Manual` looks, as it looks at a shell line's reach, so
    /// only `Manual` asks; the question carries lulu's own `read_outside`
    /// finding ([`READ_OUTSIDE_RULE`]), which a session rule for the folder
    /// may cover.
    ReadBeyond(String),
    /// A call judged by its arguments, each with the guard for what it
    /// holds: what the URL guard found in its addresses, the file guard in
    /// its paths, the shell guard in its commands and the secrets guard in
    /// the text it sends. What an argument holds is what the tool declared
    /// (`CallScope::guarded`) or, for an MCP tool, what its key
    /// says. One variant holds every list so that the question shows every
    /// finding of the call together. A call with no such argument, or with
    /// no finding in them, is not judged at all (`None`): it is decided as
    /// its tool is.
    Args {
        url: Vec<Finding<url::Rule>>,
        file: Vec<Finding<file::Rule>>,
        shell: Vec<Finding<Rule>>,
        /// The credentials the secrets guard found in any string argument of
        /// the call: text sent to the server.
        secrets: Vec<Finding<secrets::Rule>>,
    },
}

impl Judged {
    /// The findings as the question shows them.
    pub(crate) fn risks(&self) -> Vec<RiskFinding> {
        match self {
            Self::Shell {
                findings, secrets, ..
            } => risks(findings)
                .into_iter()
                .chain(bounded(risks(secrets)))
                .collect(),
            Self::Url(findings) => risks(findings),
            Self::File { file, secrets } => risks(file)
                .into_iter()
                .chain(bounded(risks(secrets)))
                .collect(),
            Self::ReadBeyond(place) => vec![RiskFinding {
                rule: READ_OUTSIDE_RULE.to_string(),
                reason: READS_BEYOND.to_string(),
                target: Some(place.clone()),
                instead: None,
            }],
            Self::Args {
                url,
                file,
                shell,
                secrets,
            } => risks(url)
                .into_iter()
                .chain(risks(file))
                .chain(risks(shell))
                .chain(bounded(risks(secrets)))
                .collect(),
        }
    }
}

/// What the guard and the mode decide for a call before a session rule, the
/// classifier or the user are consulted.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Stance {
    /// Runs without asking.
    Run,
    /// Does not run; the string is the tool's result after `denied: `.
    Deny(String),
    /// Asks the user.
    Ask,
    /// Asks the auto-mode classifier, and the user when it does not clear it:
    /// a call no guard has an opinion on in `Auto`.
    Classify,
}

/// The stance for a call in `mode`. `judged` is what a guard found in a call
/// it reads (a shell line, a fetched address with a finding) and `None` for
/// any other call.
pub(crate) fn stance(mode: Mode, judged: Option<&Judged>) -> Stance {
    match (mode, judged) {
        (Mode::Bypass, Some(Judged::Shell { findings, .. })) => {
            bypass_denial(findings, denies_in_bypass).map_or(Stance::Run, Stance::Deny)
        }
        (Mode::Bypass, Some(Judged::Url(findings))) => {
            bypass_denial(findings, denies_url_in_bypass).map_or(Stance::Run, Stance::Deny)
        }
        (Mode::Bypass, Some(Judged::File { file, secrets })) => {
            bypass_denial(file, denies_file_in_bypass)
                .or_else(|| bypass_denial(secrets, denies_secret_in_bypass))
                .map_or(Stance::Run, Stance::Deny)
        }
        // A line sent to an MCP server is denied for the rules a `bash` line
        // is: the server is likely this machine's, and the cost of being
        // wrong is the same.
        (
            Mode::Bypass,
            Some(Judged::Args {
                url, file, shell, ..
            }),
        ) => bypass_denial(url, denies_url_in_bypass)
            .or_else(|| bypass_denial(file, denies_file_in_bypass))
            .or_else(|| bypass_denial(shell, denies_in_bypass))
            .map_or(Stance::Run, Stance::Deny),
        (Mode::Bypass, Some(Judged::ReadBeyond(_)) | None) => Stance::Run,
        // A safe line that only reads, and reads only what is the project's,
        // changes nothing and shows nothing the project does not hold: it
        // runs. Everything else asks, a line that reads beyond the workspace,
        // one that changes, one the guard cannot read in full, and an answer
        // the guard gives later.
        (
            Mode::Manual,
            Some(Judged::Shell {
                findings,
                effect: Effect::ReadsOnly(Reach::Workspace),
                secrets,
            }),
        ) if findings.is_empty() && secrets.is_empty() => Stance::Run,
        (Mode::Manual, _) => Stance::Ask,
        (
            Mode::Auto,
            Some(Judged::Shell {
                findings, secrets, ..
            }),
        ) if findings.is_empty() && secrets.is_empty() => Stance::Run,
        // A safe write or edit is the guard's to clear, with no classifier
        // request; a risky one, like a risky line, asks.
        (Mode::Auto, Some(Judged::File { file, secrets }))
            if file.is_empty() && secrets.is_empty() =>
        {
            Stance::Run
        }
        // A read beyond the workspace runs in `Auto`, as `cat /etc/hosts`
        // does; only `Manual` asks about it (`judge` judges it only there).
        (Mode::Auto, Some(Judged::ReadBeyond(_))) => Stance::Run,
        (Mode::Auto, Some(_)) => Stance::Ask,
        (Mode::Auto, None) => Stance::Classify,
    }
}

/// The most secret findings a question lists. A text can hold thousands (a
/// megabyte of `password="`); the user needs to see what kind and a few
/// examples, not a page of them.
const MAX_SECRET_FINDINGS: usize = 20;

/// `findings` without a repeat (the same rule and masked target say the same
/// thing twice) and at most [`MAX_SECRET_FINDINGS`] of them, with a last
/// finding, rule `more`, that says how many were left out. A cut keeps the
/// first finding of every distinct rule before it fills the rest in text order,
/// so a private key after a page of passwords is still on the question. What
/// is kept stays in text order.
fn bounded(findings: Vec<RiskFinding>) -> Vec<RiskFinding> {
    let mut seen = std::collections::HashSet::new();
    let distinct: Vec<RiskFinding> = findings
        .into_iter()
        .filter(|finding| seen.insert((finding.rule.clone(), finding.target.clone())))
        .collect();
    if distinct.len() <= MAX_SECRET_FINDINGS {
        return distinct;
    }
    let mut keep = vec![false; distinct.len()];
    let mut rules = std::collections::HashSet::new();
    let mut kept = 0;
    for (at, finding) in distinct.iter().enumerate() {
        if rules.insert(finding.rule.clone()) && kept < MAX_SECRET_FINDINGS {
            keep[at] = true;
            kept += 1;
        }
    }
    for flag in &mut keep {
        if kept == MAX_SECRET_FINDINGS {
            break;
        }
        if !*flag {
            *flag = true;
            kept += 1;
        }
    }
    let left_out = distinct.len() - kept;
    let mut shown: Vec<RiskFinding> = distinct
        .into_iter()
        .zip(keep)
        .filter_map(|(finding, kept)| kept.then_some(finding))
        .collect();
    shown.push(RiskFinding {
        rule: "more".to_string(),
        reason: format!("and {left_out} more findings"),
        target: None,
        instead: None,
    });
    shown
}

/// The findings as the question shows them.
fn risks<R: RuleName>(findings: &[Finding<R>]) -> Vec<RiskFinding> {
    findings
        .iter()
        .map(|finding| RiskFinding {
            // The rule's stable name on the wire is the guard's.
            rule: finding.rule.name().to_string(),
            reason: finding.reason.clone(),
            target: finding.target.clone(),
            instead: finding.instead.clone(),
        })
        .collect()
}

/// What the guard that reads `tool_name(args)` found in it: `None` when no
/// guard reads the call, or the URL guard found nothing in a fetch; else
/// every finding. A shell call with no command to read is risky, never safe,
/// and so is a fetch with no URL to read.
/// `mode` is the session's: only `Manual` reads a line's effect, so only there
/// is the disk looked at for a read the guard calls inside the workspace.
pub(crate) fn judge(
    ctx: &CapabilityContext,
    mode: Mode,
    tool_name: &str,
    read_only: bool,
    args: &Value,
) -> Option<Judged> {
    // A tool that declared what its arguments hold is judged by that, each
    // argument with the guard it named, before its name says anything.
    if !ctx.call.guarded.is_empty() {
        return judge_declared(ctx, args);
    }
    if fetches_url(tool_name) {
        return judge_url(ctx, args);
    }
    if tool_name.starts_with(MCP_TOOL_PREFIX)
        || tool_name == MCP_CALL_TOOL
        || tool_name == MCP_GET_PROMPT
    {
        return judge_mcp(ctx, tool_name, read_only, args);
    }
    match ToolIdentity::parse(tool_name)? {
        ToolIdentity::Read => return judge_file(ctx, mode, Access::Read, None, args),
        ToolIdentity::Write => {
            return judge_file(ctx, mode, Access::Write, Some(CONTENT_ARG), args)
        }
        ToolIdentity::Edit => {
            return judge_file(ctx, mode, Access::Write, Some(REPLACEMENT_ARG), args)
        }
        ToolIdentity::Bash => {}
        // A search's root is judged as `read`'s path is: under a key it asks
        // in Manual and Auto, beyond the workspace it asks in Manual, and the
        // tool then searches where the gate let it. No root is the workspace
        // itself, and safe.
        ToolIdentity::TextSearch
        | ToolIdentity::AstSearch
        | ToolIdentity::RepoMap
        | ToolIdentity::DetectLanguages => {
            return args
                .get(PATH_ARG)
                .is_some()
                .then(|| judge_file(ctx, mode, Access::Read, None, args))
                .flatten();
        }
        // `wait` and `stop` take no argument: they act on the session's own job.
        ToolIdentity::WebSearch
        | ToolIdentity::WebFetch
        | ToolIdentity::UseSkill
        | ToolIdentity::Wait
        | ToolIdentity::Stop => return None,
    }
    let Some(command) = args.get("command").and_then(Value::as_str) else {
        return Some(Judged::Shell {
            findings: vec![Finding {
                rule: Rule::Unreadable,
                reason: "the command could not be read".to_string(),
                target: None,
                instead: None,
            }],
            effect: Effect::Unknown,
            secrets: Vec::new(),
        });
    };
    let shell = guard_paths::line_shell();
    let paths = guard_paths::guard_paths(ctx);
    let mut findings = judge_line(command, shell, &paths).findings().to_vec();
    // The guard trusts a project's own scripts and reads no file: what
    // `npm run clean` or `just clean` runs is read here, from the disk, and
    // judged as lines of their own.
    findings.extend(scripts::findings(command, shell, &paths));
    if cfg!(windows) {
        findings.extend(short_names::findings(command, shell, &paths));
    }
    let mut effect = effect(command, shell, &paths);
    // The guard places each read by its spelling, so a read it calls inside
    // the workspace is looked at on the disk: a link that leads
    // out, or anything that cannot be confirmed, is a read beyond it. Only a
    // line that would run unasked is looked at: Default is the one mode that
    // reads the effect, and the others ask anyway.
    if mode == Mode::Manual
        && findings.is_empty()
        && effect == Effect::ReadsOnly(Reach::Workspace)
        && !reach::stays_inside(command, shell, &paths, StorageDirs::lulu_home().root())
    {
        effect = Effect::ReadsOnly(Reach::Beyond);
    }
    // A credential written into the line itself leaves the machine with it:
    // the secrets guard reads the line as it reads a `write`'s text.
    let secrets = secrets_found(command);
    Some(Judged::Shell {
        findings,
        effect,
        secrets,
    })
}

/// The URL guard's findings for a fetch of the address in `args`.
fn judge_url(ctx: &CapabilityContext, args: &Value) -> Option<Judged> {
    let findings = match args.get(URL_ARG).and_then(Value::as_str) {
        Some(address) => judge_address(address, &guard_paths::guard_paths(ctx)),
        None => vec![Finding {
            rule: url::Rule::Unreadable,
            reason: "the URL could not be read".to_string(),
            target: None,
            instead: None,
        }],
    };
    (!findings.is_empty()).then_some(Judged::Url(findings))
}

/// What the guards find in the arguments an MCP tool call carries, each by
/// its key (lulu has no metadata that says what an argument of a
/// discovered tool is, so the key is what tells): the URL guard's findings
/// for its addresses (`mcp_addresses`), the file guard's for its paths
/// (`mcp_paths`, read where the tool is read-only and written otherwise) and
/// the shell guard's for its commands (`mcp_commands`, read with the shell
/// `bash` runs in, the best guess for a server on this machine; only the
/// findings, since where the server runs the line is its own). A call with
/// no such argument, or none with a finding, is not judged, and is decided
/// as an MCP tool is.
fn judge_mcp(
    ctx: &CapabilityContext,
    tool_name: &str,
    read_only: bool,
    args: &Value,
) -> Option<Judged> {
    let addresses = mcp_addresses(tool_name, args).unwrap_or_default();
    let paths_named = mcp_paths(tool_name, args).unwrap_or_default();
    let commands = mcp_commands(tool_name, args).unwrap_or_default();
    let texts = mcp_texts(tool_name, args).unwrap_or_default();
    if addresses.is_empty() && paths_named.is_empty() && commands.is_empty() && texts.is_empty() {
        return None;
    }
    let paths = guard_paths::guard_paths(ctx);
    let url: Vec<_> = addresses
        .iter()
        .flat_map(|address| judge_address(address, &paths))
        .collect();
    let access = if read_only {
        Access::Read
    } else {
        Access::Write
    };
    let tool_paths = guard_paths::tool_guard_paths(ctx);
    let file: Vec<_> = paths_named
        .iter()
        .flat_map(|path| file::judge(access, path, &tool_paths).findings().to_vec())
        .collect();
    let shell_kind = guard_paths::line_shell();
    let shell: Vec<_> = commands
        .iter()
        .flat_map(|command| judge_line(command, shell_kind, &paths).findings().to_vec())
        .collect();
    // Every other string sent to the server is read for a credential; an
    // address the URL guard read is its finding (`credentials`), not a
    // second one for the same password.
    let secrets: Vec<_> = texts
        .iter()
        .filter(|text| !addresses.contains(text))
        .flat_map(|text| secrets_found(text))
        .collect();
    (!url.is_empty() || !file.is_empty() || !shell.is_empty() || !secrets.is_empty()).then_some(
        Judged::Args {
            url,
            file,
            shell,
            secrets,
        },
    )
}

#[cfg(test)]
mod tests;
