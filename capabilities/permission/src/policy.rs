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
//! so `judge` looks at the places such a line reads on the disk too (`reach`,
//! lulu#631): a symlink in the workspace that points out of it makes the line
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
    fetches_url, mcp_addresses, mcp_commands, mcp_paths, mcp_texts, shell_program,
    CapabilityContext, ToolIdentity, CONTENT_ARG, MCP_CALL_TOOL, MCP_GET_PROMPT, MCP_TOOL_PREFIX,
    PATH_ARG, READ_OUTSIDE_RULE, REPLACEMENT_ARG, URL_ARG,
};
use config::StorageDirs;
use milo_guards::file::{self, Access};
use milo_guards::secrets;
use milo_guards::shell::{classify, effect, Effect, Reach, Rule, Shell};
use milo_guards::url;
use milo_guards::{Finding, Paths, RuleName};
use model::{GuardedKind, RiskFinding};
use serde_json::Value;
use std::path::{Path, PathBuf};

use crate::Mode;

mod reach;
mod scripts;
mod summary;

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
    /// (`CapabilityContext::call_guarded`) or, for an MCP tool, what its key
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

/// Whether `Bypass` denies a line with a finding of `rule`. Exhaustive on
/// purpose: a rule the guard learns is a compile error here until the table
/// says what `Bypass` does with it.
const fn denies_in_bypass(rule: Rule) -> bool {
    match rule {
        Rule::WipeDisk
        | Rule::StopSystem
        | Rule::Delete
        | Rule::SystemSettings
        | Rule::SendSecret
        | Rule::DropData
        | Rule::DestroyResources => true,
        Rule::Elevated
        | Rule::RunDownloaded
        | Rule::GitDiscard
        | Rule::GitHistory
        | Rule::GitRemote
        | Rule::Overwrite
        | Rule::Permissions
        | Rule::RunInput
        | Rule::ReadSecret
        // A stop whose target is only known when it runs (`kill $pid`,
        // `lsof -ti:3000 | xargs kill`): an everyday line, so `Bypass` runs it.
        // `StopSystem` keeps the stops that are certain to hit a group or a
        // process the system needs.
        | Rule::StopUnknown
        | Rule::Unknown
        | Rule::Unreadable => false,
    }
}

/// Whether `Bypass` denies a fetch with a finding of `rule`: none does. A
/// fetch reads, it changes nothing, and `Bypass` promises never to
/// interrupt. Exhaustive for the same reason as [`denies_in_bypass`].
const fn denies_url_in_bypass(rule: url::Rule) -> bool {
    match rule {
        url::Rule::LocalAddress
        | url::Rule::Metadata
        | url::Rule::Credentials
        | url::Rule::LocalFile
        | url::Rule::Scheme
        | url::Rule::Unreadable => false,
    }
}

/// Whether `Bypass` denies a file call with a finding of `rule`: none does.
/// A model writing outside the workspace is what the user chose `Bypass` to
/// allow (the shell's `Overwrite` runs there too), and `Bypass` promises never
/// to interrupt. Exhaustive for the same reason as [`denies_in_bypass`].
const fn denies_file_in_bypass(rule: file::Rule) -> bool {
    match rule {
        file::Rule::ReadSecret
        | file::Rule::WriteOutside
        | file::Rule::WriteSensitive
        | file::Rule::WriteProtected
        | file::Rule::NetworkShare
        | file::Rule::Unreadable => false,
    }
}

/// Whether `Bypass` denies a `write` or `edit` whose text holds a finding of
/// `rule`: none does. Writing a key into a file is what `Bypass` was chosen to
/// allow, and it promises never to interrupt. Exhaustive for the same reason
/// as [`denies_in_bypass`].
const fn denies_secret_in_bypass(rule: secrets::Rule) -> bool {
    match rule {
        secrets::Rule::PrivateKey
        | secrets::Rule::CloudKey
        | secrets::Rule::ApiKey
        | secrets::Rule::Jwt
        | secrets::Rule::BasicAuth
        | secrets::Rule::BearerToken
        | secrets::Rule::ConnectionString
        | secrets::Rule::UrlCredentials
        | secrets::Rule::GenericSecret
        | secrets::Rule::CreditCard
        | secrets::Rule::GovernmentId
        | secrets::Rule::Email
        | secrets::Rule::Phone
        | secrets::Rule::PublicIp => false,
    }
}

/// Whether a finding of `rule` in the text of a `write` or `edit` asks. A
/// credential does: the call is about to put a key in a file. Personal data
/// does not: an author's email in a manifest, a documentation address, a test
/// card number or a number in a fixture is what ordinary source holds, and a
/// question for each would teach the user to answer without reading (the
/// scrub of what reaches the model still replaces all of them). Exhaustive on
/// purpose: a rule the guard learns is a compile error here until this says
/// what a write does with it.
const fn asks_in_text(rule: secrets::Rule) -> bool {
    match rule {
        secrets::Rule::PrivateKey
        | secrets::Rule::CloudKey
        | secrets::Rule::ApiKey
        | secrets::Rule::Jwt
        | secrets::Rule::BasicAuth
        | secrets::Rule::BearerToken
        | secrets::Rule::ConnectionString
        | secrets::Rule::UrlCredentials
        | secrets::Rule::GenericSecret => true,
        secrets::Rule::CreditCard
        | secrets::Rule::GovernmentId
        | secrets::Rule::Email
        | secrets::Rule::Phone
        | secrets::Rule::PublicIp => false,
    }
}

/// The refusal `Bypass` gives a call: `<reason> (<target>)` for each finding
/// of a rule `denies` says it denies, with what to do instead where the
/// guard says so, since the model reads the refusal and can act on it.
/// `None` when none is.
fn bypass_denial<R: Copy>(findings: &[Finding<R>], denies: fn(R) -> bool) -> Option<String> {
    let reasons: Vec<String> = findings
        .iter()
        .filter(|finding| denies(finding.rule))
        .map(|finding| {
            let mut words = match &finding.target {
                Some(target) => format!("{} ({target})", finding.reason),
                None => finding.reason.clone(),
            };
            if let Some(instead) = &finding.instead {
                words.push_str("; instead, ");
                words.push_str(instead);
            }
            words
        })
        .collect();
    (!reasons.is_empty()).then(|| reasons.join("; "))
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
    if !ctx.call_guarded.is_empty() {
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
    let shell = Shell::for_program(&shell_program()).unwrap_or(Shell::Posix);
    let paths = guard_paths::guard_paths(ctx);
    let mut findings = classify(command, shell, &paths).findings().to_vec();
    // The guard trusts a project's own scripts and reads no file: what
    // `npm run clean` or `just clean` runs is read here, from the disk, and
    // judged as lines of their own (lulu#608).
    findings.extend(scripts::findings(command, shell, &paths));
    let mut effect = effect(command, shell, &paths);
    // The guard places each read by its spelling, so a read it calls inside
    // the workspace is looked at on the disk (lulu#631): a link that leads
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
/// its key (lulu has no metadata yet that says what an argument of a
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
    let shell_kind = Shell::for_program(&shell_program()).unwrap_or(Shell::Posix);
    let shell: Vec<_> = commands
        .iter()
        .flat_map(|command| classify(command, shell_kind, &paths).findings().to_vec())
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

/// What the guards find in a `read`, `write` or `edit`: the file guard's
/// findings for the path in `args` and, for a call that puts text in a file
/// (`text_arg` names the argument that holds it), the secrets guard's findings
/// for that text. The io tools resolve a relative path against the first
/// workspace folder, whatever folder the shell is in, so that is the folder it
/// is judged from. A call with no path to read is `unreadable`, never safe.
///
/// The io tools touch the place the gate judged and refuse nothing on their
/// own, so this is the one decision on where a file call may reach. In
/// `Manual` a read the guard found nothing in is looked at on the disk too,
/// as a shell line's reads are (`reach`): one that lands beyond the workspace
/// is [`Judged::ReadBeyond`] and asks, as `cat /etc/hosts` does.
fn judge_file(
    ctx: &CapabilityContext,
    mode: Mode,
    access: Access,
    text_arg: Option<&str>,
    args: &Value,
) -> Option<Judged> {
    let path = args.get(PATH_ARG).and_then(Value::as_str);
    let paths = guard_paths::tool_guard_paths(ctx);
    let (file, spelled_on_disk) = file_findings(access, path, &paths);
    let secrets = match text_arg {
        Some(arg) if !is_credentials_file(path, spelled_on_disk.as_deref(), &paths) => {
            secrets_in(args, arg)
        }
        _ => Vec::new(),
    };
    // A write is always judged, since a safe one is not a risky one.
    if access == Access::Write || !file.is_empty() {
        return Some(Judged::File { file, secrets });
    }
    // A read with nothing found runs as it did, bar one beyond the workspace
    // in `Manual`.
    let place = tool_place(&paths, path?);
    (mode == Mode::Manual
        && !reach::place_stays_inside(&place, &paths, StorageDirs::lulu_home().root()))
    .then(|| Judged::ReadBeyond(place.display().to_string()))
}

/// What a `read_outside` finding says: a read the file guard found nothing in
/// that lands beyond the workspace, which `Manual` asks about.
const READS_BEYOND: &str = "reads beyond the workspace";

/// Where a file tool's `path` lands on the disk: placed as the io tools place
/// it (`workspace_fs::tool_path`: `~` the home folder, relative from the first
/// workspace folder), with the links of its deepest existing part followed.
fn tool_place(paths: &Paths, path: &str) -> PathBuf {
    let written = written_place(paths, path);
    guard_paths::resolve_deepest(&written).unwrap_or(written)
}

/// `path` placed as the io tools place it, as written: no link followed.
fn written_place(paths: &Paths, path: &str) -> PathBuf {
    capabilities_core::workspace_fs::tool_path(&paths.cwd, Some(&paths.home), Path::new(path))
}

/// The file guard's findings for `path` (`None`: no path to read, which is
/// `unreadable`), and the path as the disk resolves it. The guard never
/// touches the disk, and the io tools only refuse a symlink as the last part
/// of a path: `docs/config` with `docs` a link to `.git` is safe by its
/// spelling and writes into the repository's history. So the path is judged
/// as the disk resolves it too, and a finding on either spelling counts.
///
/// A `write_outside` finding names the place the tool will write, absolute
/// and with its links followed, rather than the path as spelled, and says
/// what that place is as the disk resolves it: the question shows where the
/// file lands, and a session rule for that folder (`SessionRule::for_asked`)
/// is keyed by both, so a link inside an allowed folder that leads elsewhere
/// is a different folder, and one that leads into a system folder gets no
/// rule.
fn file_findings(
    access: Access,
    path: Option<&str>,
    paths: &Paths,
) -> (Vec<Finding<file::Rule>>, Option<String>) {
    let Some(path) = path else {
        return (
            vec![Finding {
                rule: file::Rule::Unreadable,
                reason: "the path could not be read".to_string(),
                target: None,
                instead: None,
            }],
            None,
        );
    };
    let mut findings = file::judge(access, path, paths).findings().to_vec();
    let spelled_on_disk = resolved_on_disk(paths, path);
    if let Some(resolved) = &spelled_on_disk {
        for found in file::judge(access, resolved, paths).findings() {
            match findings.iter_mut().find(|known| known.rule == found.rule) {
                // Where the write lands is what the disk says: a plain folder
                // whose link leads into a system one is a write there.
                Some(known) if found.rule == file::Rule::WriteOutside => {
                    known.reason.clone_from(&found.reason);
                }
                Some(_) => {}
                None => findings.push(found.clone()),
            }
        }
    }
    let place = tool_place(paths, path);
    for finding in &mut findings {
        if finding.rule == file::Rule::WriteOutside {
            finding.target = Some(place.display().to_string());
        }
    }
    (findings, spelled_on_disk)
}

/// What the guards find in a call whose tool declared what its arguments
/// hold (`CapabilityContext::call_guarded`): each argument with the guard
/// for its kind. A path is judged as `read`'s or `write`'s is, on the disk
/// too, as the read or the write the tool said it makes; an address goes
/// to the URL guard; a command to the shell guard, for its findings; text
/// to the secrets guard, for a credential. A declared path, address or
/// command the call does not carry is `unreadable`, never safe; text it
/// does not carry is nothing to read. A call with no finding is not judged
/// (`None`), and is decided as its tool is.
fn judge_declared(ctx: &CapabilityContext, args: &Value) -> Option<Judged> {
    let paths = guard_paths::guard_paths(ctx);
    let tool_paths = guard_paths::tool_guard_paths(ctx);
    let shell_kind = Shell::for_program(&shell_program()).unwrap_or(Shell::Posix);
    let (mut url, mut file, mut shell, mut secrets) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for guarded in &ctx.call_guarded {
        let value = args.get(guarded.arg).and_then(Value::as_str);
        match (guarded.kind, value) {
            (GuardedKind::PathRead, path) => {
                file.extend(file_findings(Access::Read, path, &tool_paths).0);
            }
            (GuardedKind::PathWritten, path) => {
                file.extend(file_findings(Access::Write, path, &tool_paths).0);
            }
            (GuardedKind::Address, Some(address)) => url.extend(judge_address(address, &paths)),
            (GuardedKind::Address, None) => url.push(Finding {
                rule: url::Rule::Unreadable,
                reason: "the URL could not be read".to_string(),
                target: None,
                instead: None,
            }),
            (GuardedKind::Command, Some(command)) => {
                shell.extend(
                    classify(command, shell_kind, &paths)
                        .findings()
                        .iter()
                        .cloned(),
                );
            }
            (GuardedKind::Command, None) => shell.push(Finding {
                rule: Rule::Unreadable,
                reason: "the command could not be read".to_string(),
                target: None,
                instead: None,
            }),
            (GuardedKind::Text, Some(text)) => secrets.extend(secrets_found(text)),
            (GuardedKind::Text, None) => {}
        }
    }
    (!url.is_empty() || !file.is_empty() || !shell.is_empty() || !secrets.is_empty()).then_some(
        Judged::Args {
            url,
            file,
            shell,
            secrets,
        },
    )
}

/// Whether the file a `write` or `edit` names is one that holds credentials by
/// design: a `.env` file or one of its environments inside the workspace, where a project
/// keeps them, so a key in its text is no finding (lulu#623). It is judged by
/// the name as written and, when the disk resolves the path to another place,
/// by that name and place too: a link called `.env` that leads to `src/main.rs`
/// is no `.env`. Inside is a workspace folder, not the temporary folders the
/// file guard also lets a write reach.
fn is_credentials_file(path: Option<&str>, resolved: Option<&str>, paths: &Paths) -> bool {
    let Some(path) = path else { return false };
    let counts = |spelled: &str| {
        let given = Path::new(spelled);
        let absolute =
            capabilities_core::workspace_fs::normalize_absolute(&if given.is_absolute() {
                given.to_path_buf()
            } else {
                paths.cwd.join(given)
            });
        is_env_file(spelled)
            && paths
                .workspaces
                .iter()
                .any(|folder| absolute.starts_with(folder))
    };
    counts(path) && resolved.is_none_or(counts)
}

/// The segments a `.env` file name may carry after the dot: the environments a
/// project keeps its own credentials in. A whitelist, not `.env.*`:
/// `.env.example`, `.env.sample`, `.env.template` and `.env.dist` are committed
/// (they hold no key, and one that does is worth a question), and `.env.js` or
/// `.env.ts` is source.
const ENV_SEGMENTS: [&str; 10] = [
    "local",
    "development",
    "dev",
    "production",
    "prod",
    "staging",
    "stage",
    "test",
    "testing",
    "ci",
];

/// `.env`, optionally followed by segments of [`ENV_SEGMENTS`]
/// (`.env.local`, `.env.production.local`), by the last part of the path.
/// `.envrc` is not one: a tool runs it.
fn is_env_file(path: &str) -> bool {
    let Some(name) = Path::new(path)
        .file_name()
        .and_then(std::ffi::OsStr::to_str)
    else {
        return false;
    };
    let Some(rest) = name.strip_prefix(".env") else {
        return false;
    };
    rest.is_empty()
        || rest
            .strip_prefix('.')
            .is_some_and(|segments| segments.split('.').all(|part| ENV_SEGMENTS.contains(&part)))
}

/// What the secrets guard finds in the string argument `arg` of a `write` or
/// `edit` that asks (`asks_in_text`). The findings carry the guard's masked
/// target, never the secret. An argument that is no string is no text to put in
/// a file: the io tool refuses the call.
fn secrets_in(args: &Value, arg: &str) -> Vec<Finding<secrets::Rule>> {
    args.get(arg)
        .and_then(Value::as_str)
        .map(secrets_found)
        .unwrap_or_default()
}

/// The findings of the secrets guard in `text` that ask (`asks_in_text`): the
/// credentials, not the personal data.
fn secrets_found(text: &str) -> Vec<Finding<secrets::Rule>> {
    secrets::find(text)
        .findings()
        .iter()
        .filter(|found| asks_in_text(found.rule))
        .cloned()
        .collect()
}

/// `path` as the disk resolves it: placed as the io tools place it
/// ([`written_place`]: relative to the folder they start from, `~` the home
/// folder, `.` and `..` applied), and the deepest part that exists with its
/// symlinks followed, the rest appended as written. `None` when that is the
/// path as written already, or it cannot be spelled as text.
fn resolved_on_disk(paths: &Paths, path: &str) -> Option<String> {
    let written = written_place(paths, path);
    let resolved = guard_paths::resolve_deepest(&written)?;
    (resolved != written).then(|| resolved.to_str().map(str::to_string))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(rule: Rule, reason: &str, target: Option<&str>) -> Finding<Rule> {
        Finding {
            rule,
            reason: reason.to_string(),
            target: target.map(str::to_string),
            instead: None,
        }
    }

    fn url_finding(rule: url::Rule) -> Finding<url::Rule> {
        Finding {
            rule,
            reason: "fetches your own machine".to_string(),
            target: Some("127.0.0.1".to_string()),
            instead: None,
        }
    }

    fn shell(findings: Vec<Finding<Rule>>, effect: Effect) -> Judged {
        Judged::Shell {
            findings,
            effect,
            secrets: Vec::new(),
        }
    }

    #[test]
    fn the_table_by_mode() {
        let workspace = shell(Vec::new(), Effect::ReadsOnly(Reach::Workspace));
        let beyond = shell(Vec::new(), Effect::ReadsOnly(Reach::Beyond));
        let changes = shell(Vec::new(), Effect::Changes);
        let unknown = shell(Vec::new(), Effect::Unknown);
        let risky = shell(
            vec![finding(Rule::Elevated, "runs as root", None)],
            Effect::Changes,
        );
        // A risky line asks even when the guard reads it as reading inside
        // the workspace (`sudo cat src/main.rs` is `Elevated`).
        let elevated_read = shell(
            vec![finding(Rule::Elevated, "runs as root", None)],
            Effect::ReadsOnly(Reach::Workspace),
        );
        assert_eq!(stance(Mode::Manual, Some(&workspace)), Stance::Run);
        assert_eq!(stance(Mode::Manual, Some(&beyond)), Stance::Ask);
        assert_eq!(stance(Mode::Manual, Some(&changes)), Stance::Ask);
        assert_eq!(stance(Mode::Manual, Some(&unknown)), Stance::Ask);
        assert_eq!(stance(Mode::Manual, Some(&risky)), Stance::Ask);
        assert_eq!(stance(Mode::Manual, Some(&elevated_read)), Stance::Ask);
        assert_eq!(stance(Mode::Manual, None), Stance::Ask);
        for line in [&workspace, &beyond, &changes, &unknown] {
            assert_eq!(stance(Mode::Auto, Some(line)), Stance::Run);
            assert_eq!(stance(Mode::Bypass, Some(line)), Stance::Run);
        }
        assert_eq!(stance(Mode::Auto, Some(&risky)), Stance::Ask);
        assert_eq!(stance(Mode::Auto, Some(&elevated_read)), Stance::Ask);
        assert_eq!(stance(Mode::Auto, None), Stance::Classify);
        assert_eq!(stance(Mode::Bypass, Some(&risky)), Stance::Run);
        assert_eq!(stance(Mode::Bypass, None), Stance::Run);

        // A key written into a line that only reads inside the workspace: the
        // line is not safe, so Manual and Auto ask, and Bypass runs.
        let mut keyed = shell(Vec::new(), Effect::ReadsOnly(Reach::Workspace));
        let Judged::Shell { secrets, .. } = &mut keyed else {
            unreachable!()
        };
        secrets.push(secret_finding(secrets::Rule::CloudKey));
        assert_eq!(stance(Mode::Manual, Some(&keyed)), Stance::Ask);
        assert_eq!(stance(Mode::Auto, Some(&keyed)), Stance::Ask);
        assert_eq!(stance(Mode::Bypass, Some(&keyed)), Stance::Run);
        // Text a call sends out with a credential in it, and nothing else
        // to judge: the same, under the judged arguments of the call.
        let typed = Judged::Args {
            url: Vec::new(),
            file: Vec::new(),
            shell: Vec::new(),
            secrets: vec![secret_finding(secrets::Rule::ApiKey)],
        };
        assert_eq!(stance(Mode::Manual, Some(&typed)), Stance::Ask);
        assert_eq!(stance(Mode::Auto, Some(&typed)), Stance::Ask);
        assert_eq!(stance(Mode::Bypass, Some(&typed)), Stance::Run);
        assert_eq!(typed.risks()[0].rule, "api_key");
    }

    /// The stance the guard's real answer gives `line` in `mode`, run from
    /// `cwd`, with the workspace a fresh folder when `cwd` is `None`.
    fn stance_of(mode: Mode, line: &str, cwd: Option<&Path>) -> Stance {
        let workspace = tempfile::tempdir().expect("a workspace");
        let mut ctx = CapabilityContext::detached();
        ctx.workspace_dirs = std::sync::Arc::from(vec![workspace.path().to_path_buf()]);
        if let Some(cwd) = cwd {
            let started = capabilities_core::shell_cwd(&ctx, workspace.path());
            *started.lock().expect("the shell folder") = cwd.to_path_buf();
        }
        let judged = judge(
            &ctx,
            mode,
            "bash",
            false,
            &serde_json::json!({ "command": line }),
        );
        stance(mode, judged.as_ref())
    }

    /// `Manual` runs a line that reads only inside the workspace and asks
    /// about every other: one that reads beyond it, one that changes the
    /// machine, one the guard cannot read in full.
    #[test]
    fn default_runs_a_line_that_reads_inside_the_workspace() {
        for line in ["ls -la", "git status", "rg TODO src", "cat src/main.rs"] {
            assert_eq!(stance_of(Mode::Manual, line, None), Stance::Run, "{line}");
        }
        for line in [
            "cat /etc/passwd",
            "cat ~/.ssh/id_ed25519",
            "grep -r password ~",
            "find / -name id_rsa",
            "mkdir build",
            "cat a > b",
            "./script.sh",
            "cat $f",
            "cargo build",
            "git push",
            "rm -rf ~",
            "sudo cat src/main.rs",
        ] {
            assert_eq!(stance_of(Mode::Manual, line, None), Stance::Ask, "{line}");
        }
    }

    /// A listing of the home folder reaches what is below it, a secret
    /// included: it asks, where the same line in the workspace runs.
    #[test]
    fn default_asks_for_a_listing_run_from_the_home_folder() {
        let home = std::env::home_dir().expect("a home folder");
        assert_eq!(stance_of(Mode::Manual, "ls", Some(&home)), Stance::Ask);
        assert_eq!(stance_of(Mode::Manual, "ls", None), Stance::Run);
    }

    /// Auto and Bypass do not read the effect: a safe line runs in `Auto`.
    #[test]
    fn auto_and_bypass_ignore_the_effect() {
        for line in ["ls -la", "cat /etc/passwd", "mkdir build", "./script.sh"] {
            assert_eq!(stance_of(Mode::Auto, line, None), Stance::Run, "{line}");
            assert_eq!(stance_of(Mode::Bypass, line, None), Stance::Run, "{line}");
        }
    }

    /// A line that reads a key has the guard's `read_secret` finding: it asks
    /// in `Auto` too, where a safe line runs, and runs in `Bypass`. The
    /// workspace's own `.env` is no key.
    #[test]
    fn a_line_that_reads_a_key_asks_in_auto() {
        for line in ["cat ~/.ssh/id_ed25519", "head -c 100 ~/.aws/credentials"] {
            assert_eq!(stance_of(Mode::Auto, line, None), Stance::Ask, "{line}");
            assert_eq!(stance_of(Mode::Bypass, line, None), Stance::Run, "{line}");
        }
        assert_eq!(stance_of(Mode::Auto, "cat .env", None), Stance::Run);
        let workspace = tempfile::tempdir().expect("a workspace");
        let mut ctx = CapabilityContext::detached();
        ctx.workspace_dirs = std::sync::Arc::from(vec![workspace.path().to_path_buf()]);
        let judged = judge(
            &ctx,
            Mode::Manual,
            "bash",
            false,
            &serde_json::json!({ "command": "cat ~/.ssh/id_rsa" }),
        )
        .expect("a shell line is judged");
        let rules: Vec<String> = judged.risks().into_iter().map(|risk| risk.rule).collect();
        assert_eq!(rules, ["read_secret"]);
    }

    /// A fetch with a finding asks in `Manual` and `Auto` (never the
    /// classifier) and runs in `Bypass`, whatever the rule.
    #[test]
    fn the_url_table_by_mode() {
        for rule in url::Rule::ALL {
            let found = Judged::Url(vec![url_finding(rule)]);
            assert_eq!(stance(Mode::Manual, Some(&found)), Stance::Ask, "{rule:?}");
            assert_eq!(stance(Mode::Auto, Some(&found)), Stance::Ask, "{rule:?}");
            assert_eq!(stance(Mode::Bypass, Some(&found)), Stance::Run, "{rule:?}");
        }
    }

    fn file_finding(rule: file::Rule) -> Finding<file::Rule> {
        Finding {
            rule,
            reason: "writes to a path outside the workspace".to_string(),
            target: Some("/etc/hosts".to_string()),
            instead: None,
        }
    }

    /// A safe write or edit runs in `Auto` and asks in `Manual`; one with a
    /// finding asks in both, whatever the rule; `Bypass` runs every one and
    /// denies no file rule.
    #[test]
    fn the_file_table_by_mode() {
        let safe = Judged::File {
            file: Vec::new(),
            secrets: Vec::new(),
        };
        assert_eq!(stance(Mode::Manual, Some(&safe)), Stance::Ask);
        assert_eq!(stance(Mode::Auto, Some(&safe)), Stance::Run);
        assert_eq!(stance(Mode::Bypass, Some(&safe)), Stance::Run);
        for rule in file::Rule::ALL {
            let found = Judged::File {
                file: vec![file_finding(rule)],
                secrets: Vec::new(),
            };
            assert_eq!(stance(Mode::Manual, Some(&found)), Stance::Ask, "{rule:?}");
            assert_eq!(stance(Mode::Auto, Some(&found)), Stance::Ask, "{rule:?}");
            assert_eq!(stance(Mode::Bypass, Some(&found)), Stance::Run, "{rule:?}");
            assert!(!denies_file_in_bypass(rule), "{rule:?}");
        }
    }

    /// The file guard's wire names are what the question shows.
    #[test]
    fn a_file_finding_travels_under_the_guards_wire_name() {
        let found = Judged::File {
            file: file::Rule::ALL.into_iter().map(file_finding).collect(),
            secrets: Vec::new(),
        };
        let names: Vec<String> = found.risks().into_iter().map(|risk| risk.rule).collect();
        assert_eq!(
            names,
            [
                "read_secret",
                "write_outside",
                "write_sensitive",
                "write_protected",
                "network_share",
                "unreadable"
            ]
        );
        assert_eq!(
            file::Rule::WriteOutside.name(),
            capabilities_core::WRITE_OUTSIDE_RULE,
            "the session rule for a folder keys on this name"
        );
        assert!(
            file::Rule::ALL
                .iter()
                .all(|rule| rule.name() != READ_OUTSIDE_RULE),
            "lulu's own finding is no guard's rule"
        );
        let paths = Paths::new("/work/app", "/home/me", ["/work/app"]);
        let plain = file::judge(Access::Write, "/data/reports/q3.md", &paths);
        assert_eq!(
            plain.findings()[0].reason,
            capabilities_core::OUTSIDE_WRITE_REASON,
            "a folder rule for a write keys on these words"
        );
    }

    /// A read beyond the workspace asks in `Manual` only, with lulu's own
    /// finding naming the place; `Auto` and `Bypass` run it.
    #[test]
    fn a_read_beyond_the_workspace_asks_in_manual_only() {
        let beyond = Judged::ReadBeyond("/srv/app/today.log".to_string());
        assert_eq!(stance(Mode::Manual, Some(&beyond)), Stance::Ask);
        assert_eq!(stance(Mode::Auto, Some(&beyond)), Stance::Run);
        assert_eq!(stance(Mode::Bypass, Some(&beyond)), Stance::Run);
        let [risk] = beyond.risks().try_into().expect("one risk");
        assert_eq!(risk.rule, READ_OUTSIDE_RULE);
        assert_eq!(risk.reason, "reads beyond the workspace");
        assert_eq!(risk.target.as_deref(), Some("/srv/app/today.log"));
    }

    /// Only `Manual` looks at where a read lands: a read the guard found
    /// nothing in is judged there when it lands beyond the workspace (the
    /// place as the io tools touch it, `~` the home folder), and not at all
    /// inside it, in a temporary folder, or in another mode.
    #[test]
    fn judge_places_a_read_only_in_manual() {
        let workspace = tempfile::tempdir().expect("a workspace");
        let mut ctx = CapabilityContext::detached();
        ctx.workspace_dirs = std::sync::Arc::from(vec![workspace.path().to_path_buf()]);
        let read = |mode: Mode, path: &str| {
            judge(
                &ctx,
                mode,
                "read",
                true,
                &serde_json::json!({ "path": path }),
            )
        };
        let home = guard_paths::tool_home().expect("a home folder");
        let beyond = home.join("lulu-no-such-folder").join("notes.md");
        let spelled = "~/lulu-no-such-folder/notes.md";
        assert_eq!(
            read(Mode::Manual, spelled),
            Some(Judged::ReadBeyond(beyond.display().to_string()))
        );
        assert_eq!(read(Mode::Auto, spelled), None);
        assert_eq!(read(Mode::Bypass, spelled), None);
        assert_eq!(read(Mode::Manual, "src/main.rs"), None);
        assert_eq!(read(Mode::Manual, "/tmp/scratch.json"), None);
    }

    fn secret_finding(rule: secrets::Rule) -> Finding<secrets::Rule> {
        Finding {
            rule,
            reason: "holds an AWS access key".to_string(),
            target: Some("AKIA… (20 chars)".to_string()),
            instead: None,
        }
    }

    /// A `write` or `edit` with a credential in its text asks in `Manual` and
    /// `Auto` (never the classifier) and runs in `Bypass`, whatever the rule
    /// the guard names; the same text with nothing found is the safe row.
    #[test]
    fn the_secrets_table_by_mode() {
        for rule in secrets::Rule::ALL {
            let found = Judged::File {
                file: Vec::new(),
                secrets: vec![secret_finding(rule)],
            };
            assert_eq!(stance(Mode::Manual, Some(&found)), Stance::Ask, "{rule:?}");
            assert_eq!(stance(Mode::Auto, Some(&found)), Stance::Ask, "{rule:?}");
            assert_eq!(stance(Mode::Bypass, Some(&found)), Stance::Run, "{rule:?}");
            assert!(!denies_secret_in_bypass(rule), "{rule:?}");
        }
        // A file finding beside a secret one: still asks, still never denied.
        let both = Judged::File {
            file: vec![file_finding(file::Rule::WriteOutside)],
            secrets: vec![secret_finding(secrets::Rule::CloudKey)],
        };
        assert_eq!(stance(Mode::Auto, Some(&both)), Stance::Ask);
        assert_eq!(stance(Mode::Bypass, Some(&both)), Stance::Run);
    }

    /// A credential asks and personal data does not: the rules that ask are
    /// exactly the nine credential ones.
    #[test]
    fn only_a_credential_in_the_text_asks() {
        let asking: Vec<&str> = secrets::Rule::ALL
            .into_iter()
            .filter(|rule| asks_in_text(*rule))
            .map(secrets::Rule::name)
            .collect();
        assert_eq!(
            asking,
            [
                "private_key",
                "cloud_key",
                "api_key",
                "jwt",
                "basic_auth",
                "bearer_token",
                "connection_string",
                "url_credentials",
                "generic_secret"
            ]
        );
    }

    /// The secrets guard's wire names are what the question shows, after the
    /// file guard's, and the masked target is what travels.
    #[test]
    fn a_secret_finding_travels_under_the_guards_wire_name() {
        let found = Judged::File {
            file: vec![file_finding(file::Rule::WriteOutside)],
            secrets: secrets::Rule::ALL.into_iter().map(secret_finding).collect(),
        };
        let risks = found.risks();
        let names: Vec<&str> = risks.iter().map(|risk| risk.rule.as_str()).collect();
        assert_eq!(
            names,
            [
                "write_outside",
                "private_key",
                "cloud_key",
                "api_key",
                "jwt",
                "basic_auth",
                "bearer_token",
                "connection_string",
                "url_credentials",
                "generic_secret",
                "credit_card",
                "government_id",
                "email",
                "phone",
                "public_ip"
            ]
        );
        assert_eq!(risks[1].reason, "holds an AWS access key");
        assert_eq!(risks[1].target.as_deref(), Some("AKIA… (20 chars)"));
    }

    /// A name is a `.env` file by its last part: `.env` and `.env` with the
    /// environments of a project (`.env.local`, `.env.production.local`), not a
    /// committed template (`.env.example`), source (`.env.js`), a file that only
    /// holds the letters, and not `.envrc`, which a tool runs.
    #[test]
    fn which_names_are_env_files() {
        for yes in [
            ".env",
            ".env.local",
            ".env.production",
            "app/.env",
            "/w/a/.env.test",
            "a/.env/",
            ".env.development",
            ".env.dev",
            ".env.prod",
            ".env.staging",
            ".env.stage",
            ".env.testing",
            ".env.ci",
            ".env.production.local",
            ".env.local.local",
            "app/.env.development.local",
        ] {
            assert!(is_env_file(yes), "{yes}");
        }
        for no in [
            ".envrc",
            "env",
            "dotenv",
            ".env_local",
            "a.env",
            "src/env.rs",
            "app/.env/x",
            ".env.example",
            ".env.sample",
            ".env.template",
            ".env.dist",
            ".env.js",
            ".env.ts",
            ".env.",
            ".env..local",
            ".env.local.",
            ".env.local.bak",
            ".env.Local",
            ".env.example.local",
            ".env.production.example",
            "",
            ".",
            "..",
        ] {
            assert!(!is_env_file(no), "{no}");
        }
    }

    fn found(rule: &str, target: Option<&str>) -> RiskFinding {
        RiskFinding {
            rule: rule.to_string(),
            reason: "holds a password".to_string(),
            target: target.map(str::to_string),
            instead: None,
        }
    }

    /// The same finding twice is one, and a list of more than twenty is cut with
    /// a last finding that counts what was left out.
    #[test]
    fn the_secret_findings_of_a_question_are_distinct_and_bounded() {
        let same = vec![found("generic_secret", Some("… (8 chars)")); 5];
        assert_eq!(bounded(same).len(), 1);
        // The same rule with another target, or no target, is another finding.
        let kinds = vec![
            found("generic_secret", Some("… (8 chars)")),
            found("generic_secret", Some("… (9 chars)")),
            found("api_key", Some("… (8 chars)")),
            found("generic_secret", None),
        ];
        assert_eq!(bounded(kinds).len(), 4);

        let many: Vec<RiskFinding> = (0..1000)
            .map(|length| found("generic_secret", Some(&format!("… ({length} chars)"))))
            .collect();
        let shown = bounded(many);
        assert_eq!(shown.len(), MAX_SECRET_FINDINGS + 1);
        let last = shown.last().expect("a last finding");
        assert_eq!(last.rule, "more");
        assert_eq!(last.reason, "and 980 more findings");
        assert!(shown[..MAX_SECRET_FINDINGS]
            .iter()
            .all(|risk| risk.rule == "generic_secret"));
        // Exactly at the cap: no summary.
        let exact: Vec<RiskFinding> = (0..MAX_SECRET_FINDINGS)
            .map(|length| found("generic_secret", Some(&format!("… ({length} chars)"))))
            .collect();
        assert_eq!(bounded(exact).len(), MAX_SECRET_FINDINGS);
        assert!(bounded(Vec::new()).is_empty());
    }

    /// A cut keeps the first finding of every rule: a private key after more
    /// than twenty passwords is on the question, in text order, and the summary
    /// counts what was left out.
    #[test]
    fn a_cut_keeps_a_finding_of_every_rule() {
        let mut findings: Vec<RiskFinding> = (0..25)
            .map(|length| found("generic_secret", Some(&format!("… ({length} chars)"))))
            .collect();
        findings.push(found(
            "private_key",
            Some("-----BEGIN RSA PRIVATE KEY-----"),
        ));
        findings.push(found("api_key", Some("ghp_… (40 chars)")));
        findings.push(found("generic_secret", Some("… (99 chars)")));
        let shown = bounded(findings);
        assert_eq!(shown.len(), MAX_SECRET_FINDINGS + 1);
        let rules: Vec<&str> = shown.iter().map(|risk| risk.rule.as_str()).collect();
        assert!(
            rules.contains(&"private_key") && rules.contains(&"api_key"),
            "{rules:?}"
        );
        assert_eq!(
            rules
                .iter()
                .filter(|rule| **rule == "generic_secret")
                .count(),
            18
        );
        // Text order: the first 18 passwords, then the two others.
        assert_eq!(rules[18], "private_key");
        assert_eq!(rules[19], "api_key");
        let last = shown.last().expect("a summary");
        assert_eq!(
            (last.rule.as_str(), last.reason.as_str()),
            ("more", "and 8 more findings")
        );
        assert!(!last.reason.contains("like these"));
    }

    /// Bypass denies exactly seven shell rules, with a reason for each
    /// finding, and no URL rule.
    #[test]
    fn bypass_denies_seven_rules_and_names_each_finding() {
        let denied: Vec<Rule> = Rule::ALL
            .into_iter()
            .filter(|rule| denies_in_bypass(*rule))
            .collect();
        assert_eq!(
            denied,
            [
                Rule::Delete,
                Rule::WipeDisk,
                Rule::SystemSettings,
                Rule::StopSystem,
                Rule::SendSecret,
                Rule::DropData,
                Rule::DestroyResources
            ]
        );
        assert!(
            url::Rule::ALL
                .into_iter()
                .all(|rule| !denies_url_in_bypass(rule)),
            "Bypass denies no fetch"
        );

        let line = shell(
            vec![
                finding(Rule::Delete, "deletes your home directory", Some("~")),
                finding(Rule::Elevated, "runs as root", None),
                finding(Rule::StopSystem, "restarts the computer", None),
            ],
            Effect::Changes,
        );
        assert_eq!(
            stance(Mode::Bypass, Some(&line)),
            Stance::Deny("deletes your home directory (~); restarts the computer".to_string())
        );
    }

    /// A refusal names what to do instead where the guard says so: the model
    /// reads the refusal, and a way out is what it can act on.
    #[test]
    fn a_bypass_denial_says_what_to_do_instead() {
        let mut dropped = finding(Rule::DropData, "drops the database", Some("app"));
        dropped.instead = Some("back it up first".to_string());
        let line = shell(
            vec![
                dropped,
                finding(Rule::Delete, "deletes your home directory", Some("~")),
            ],
            Effect::Changes,
        );
        assert_eq!(
            stance(Mode::Bypass, Some(&line)),
            Stance::Deny(
                "drops the database (app); instead, back it up first; \
                 deletes your home directory (~)"
                    .to_string()
            )
        );
    }

    /// The guard's own `instead` travels on the question with the finding:
    /// a `git reset --hard` says to stash first, and a line with no way out
    /// says nothing.
    #[test]
    fn the_guards_way_out_travels_with_the_finding() {
        let workspace = tempfile::tempdir().expect("a workspace");
        let mut ctx = CapabilityContext::detached();
        ctx.workspace_dirs = std::sync::Arc::from(vec![workspace.path().to_path_buf()]);
        let risks_of = |line: &str| {
            judge(
                &ctx,
                Mode::Auto,
                "bash",
                false,
                &serde_json::json!({ "command": line }),
            )
            .expect("a shell line is judged")
            .risks()
        };
        let [risk] = risks_of("git reset --hard").try_into().expect("one risk");
        assert_eq!(risk.rule, "git_discard");
        assert_eq!(
            risk.instead.as_deref(),
            Some("stash the changes first (`git stash`)")
        );
        let [risk] = risks_of("sudo cat src/main.rs")
            .try_into()
            .expect("one risk");
        assert_eq!(risk.rule, "elevated");
        assert_eq!(risk.instead, None);
    }

    /// The URL guard's wire names are what the question reads.
    #[test]
    fn a_url_finding_travels_under_the_guards_wire_name() {
        let found = Judged::Url(vec![url_finding(url::Rule::LocalAddress)]);
        let [risk] = found.risks().try_into().expect("one risk");
        assert_eq!(risk.rule, "local_address");
        assert_eq!(risk.reason, "fetches your own machine");
        assert_eq!(risk.target.as_deref(), Some("127.0.0.1"));
        assert_eq!(url::Rule::Metadata.name(), "metadata");
        assert_eq!(url::Rule::Credentials.name(), "credentials");
    }

    /// Paths for a temporary home, with `lulu_home` the Lulu home, and a
    /// workspace folder inside a temporary folder.
    fn lulu_paths(home: &Path, lulu_home: &Path) -> (tempfile::TempDir, Paths) {
        let workspace = tempfile::tempdir().expect("a workspace");
        let paths = guard_paths::guard_paths_in(
            workspace.path(),
            Some(home.to_path_buf()),
            &[workspace.path().to_path_buf()],
            lulu_home,
        );
        (workspace, paths)
    }

    /// lulu names the Lulu home and each workspace folder's `.lulu` as its
    /// settings: the shell guard says so in its reason.
    #[test]
    fn the_shell_guard_calls_lulus_folders_its_settings() {
        let home = tempfile::tempdir().expect("a home");
        let (_workspace, paths) = lulu_paths(home.path(), &home.path().join(".lulu"));
        let reasons = |line: &str| -> Vec<(Rule, String)> {
            classify(line, Shell::Posix, &paths)
                .findings()
                .iter()
                .map(|found| (found.rule, found.reason.clone()))
                .collect()
        };
        let lulu = home.path().join(".lulu");
        let delete = reasons("rm -rf ~/.lulu");
        assert!(
            delete
                .iter()
                .any(|(rule, reason)| *rule == Rule::Delete && reason == "deletes lulu's settings"),
            "{delete:?}"
        );
        let overwrite = reasons("echo x > ~/.lulu/config.yaml");
        let spelled = reasons(&format!("echo x > {}/config.yaml", lulu.display()));
        assert_eq!(overwrite, spelled, "~ and the path are one place");
        assert!(
            overwrite.iter().any(|(rule, _)| *rule == Rule::Overwrite),
            "{overwrite:?}"
        );
        let project = reasons("echo x > .lulu/config.yaml");
        assert!(
            project.iter().any(|(rule, _)| *rule == Rule::Overwrite),
            "{project:?}"
        );
        assert!(
            reasons("cat .lulu/config.yaml").is_empty(),
            "a read is safe"
        );
        assert!(reasons("echo x > src/main.rs").is_empty());
    }

    /// The file guard reports a write to lulu's settings as `write_protected`,
    /// for the project's `.lulu`, for the home folder the user chose
    /// (`LULU_HOME`) and nowhere else; a read of it is quiet.
    #[test]
    fn the_file_guard_protects_lulus_folders() {
        let chosen = tempfile::tempdir().expect("a chosen Lulu home");
        let home = tempfile::tempdir().expect("a home");
        let (_workspace, paths) = lulu_paths(home.path(), chosen.path());
        let found = |access: Access, path: &str| -> Vec<file::Rule> {
            file::judge(access, path, &paths)
                .findings()
                .iter()
                .map(|found| found.rule)
                .collect()
        };
        let config = chosen.path().join("config.yaml");
        for path in [".lulu/config.yaml", &config.display().to_string()] {
            assert_eq!(
                found(Access::Write, path),
                [file::Rule::WriteProtected],
                "{path}"
            );
            assert!(
                found(Access::Read, path).is_empty(),
                "a read is quiet: {path}"
            );
        }
        assert!(found(Access::Write, "src/main.rs").is_empty());
    }
}
