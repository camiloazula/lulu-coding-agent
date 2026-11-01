//! What the guards (`milo-local-guards`) mean for each mode: the tables of
//! the policy, and the glue that reads a call's input for a guard.
//!
//! The shell guard reads a `bash` call's line:
//!
//! | Mode | Safe line that only reads inside the workspace | Other safe line | Risky line |
//! |---|---|---|---|
//! | `Default` | runs, no question | asks, a session rule may cover it | asks with the findings; allow once or deny only |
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
//! falls to the ask. `Default` promises to ask before anything that changes
//! the machine or reads beyond the workspace.
//!
//! The file guard reads the path a `read`, `write` or `edit` call names,
//! before the read-only shortcut. A `read` with no finding is not judged at
//! all (`None`): it is read-only and runs as it always did. A `write` or an
//! `edit` is always judged, because a safe one is a different row from a
//! risky one:
//!
//! | Mode | `read` | `write` or `edit` with no finding | With a finding |
//! |---|---|---|---|
//! | `Default` | runs; asks only with a finding | asks, a session rule may cover it | asks with the findings; allow once or deny only |
//! | `Auto` | runs; asks only with a finding | runs, no question and no classifier request | asks with the findings; the classifier is not consulted |
//! | `Bypass` | runs | runs | runs ([`denies_file_in_bypass`] denies nothing) |
//!
//! The secrets guard reads the text a `write` puts in a file (its `content`) and
//! the text an `edit` puts in (its `new_str`), and its findings join the file
//! guard's for that call: the question shows every one, by the guard's own rule
//! name. A finding asks like any file finding, and a risky call has no session
//! rule:
//!
//! | Mode | `write` or `edit` of text with no credential | Text with a credential |
//! |---|---|---|
//! | `Default` | asks, a session rule may cover it | asks with the findings; allow once or deny only |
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
//! The URL guard reads the address a `web_fetch` or `browser_navigate` call
//! opens, before the read-only shortcut:
//!
//! | Mode | Address with no finding | Address with a finding |
//! |---|---|---|
//! | `Default` | as any call of the tool | asks with the findings; a local address may be allowed for the session |
//! | `Auto` | as any call of the tool | asks with the findings; the classifier is not consulted |
//! | `Bypass` | as any call of the tool | runs ([`denies_url_in_bypass`] denies nothing) |
//!
//! `Bypass` promises never to interrupt, not to accept anything: the five
//! shell rules that deny there are the ones where a weak local model being
//! wrong once costs a disk, a home directory, a running system or a key sent
//! off the machine, which cannot be taken back. A tool no
//! guard reads is decided as it always was (in `Auto`, by the classifier).

use capabilities_core::{
    fetches_url, shell_cwd_now, shell_program, CapabilityContext, ToolIdentity, CONTENT_ARG,
    PATH_ARG, REPLACEMENT_ARG, URL_ARG,
};
use config::StorageDirs;
use milo_local_guards::file::{self, Access};
use milo_local_guards::secrets;
use milo_local_guards::shell::{classify, effect, Effect, Reach, Rule, Shell};
use milo_local_guards::url;
use milo_local_guards::{Finding, Paths, Protected, RuleName};
use model::RiskFinding;
use serde_json::Value;
use std::path::{Path, PathBuf};

use crate::Mode;

mod reach;

/// What a guard found in a call.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Judged {
    /// A `bash` call: every finding of the shell guard (none: the line is
    /// safe) and what the line does to the machine.
    Shell {
        findings: Vec<Finding<Rule>>,
        effect: Effect,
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
}

impl Judged {
    /// The findings as the question shows them.
    pub(crate) fn risks(&self) -> Vec<RiskFinding> {
        match self {
            Self::Shell { findings, .. } => risks(findings),
            Self::Url(findings) => risks(findings),
            Self::File { file, secrets } => risks(file)
                .into_iter()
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
        (Mode::Bypass, None) => Stance::Run,
        // A safe line that only reads, and reads only what is the project's,
        // changes nothing and shows nothing the project does not hold: it
        // runs. Everything else asks, a line that reads beyond the workspace,
        // one that changes, one the guard cannot read in full, and an answer
        // the guard gives later.
        (
            Mode::Default,
            Some(Judged::Shell {
                findings,
                effect: Effect::ReadsOnly(Reach::Workspace),
            }),
        ) if findings.is_empty() => Stance::Run,
        (Mode::Default, _) => Stance::Ask,
        (Mode::Auto, Some(Judged::Shell { findings, .. })) if findings.is_empty() => Stance::Run,
        // A safe write or edit is the guard's to clear, with no classifier
        // request; a risky one, like a risky line, asks.
        (Mode::Auto, Some(Judged::File { file, secrets }))
            if file.is_empty() && secrets.is_empty() =>
        {
            Stance::Run
        }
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
        | Rule::SendSecret => true,
        Rule::Elevated
        | Rule::RunDownloaded
        | Rule::GitDiscard
        | Rule::GitHistory
        | Rule::GitRemote
        | Rule::Overwrite
        | Rule::Permissions
        | Rule::RunInput
        | Rule::ReadSecret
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
/// of a rule `denies` says it denies. `None` when none is.
fn bypass_denial<R: Copy>(findings: &[Finding<R>], denies: fn(R) -> bool) -> Option<String> {
    let reasons: Vec<String> = findings
        .iter()
        .filter(|finding| denies(finding.rule))
        .map(|finding| match &finding.target {
            Some(target) => format!("{} ({target})", finding.reason),
            None => finding.reason.clone(),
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
        })
        .collect()
}

/// What the guard that reads `tool_name(args)` found in it: `None` when no
/// guard reads the call, or the URL guard found nothing in a fetch; else
/// every finding. A shell call with no command to read is risky, never safe,
/// and so is a fetch with no URL to read.
/// `mode` is the session's: only `Default` reads a line's effect, so only there
/// is the disk looked at for a read the guard calls inside the workspace.
pub(crate) fn judge(
    ctx: &CapabilityContext,
    mode: Mode,
    tool_name: &str,
    args: &Value,
) -> Option<Judged> {
    if fetches_url(tool_name) {
        return judge_url(ctx, args);
    }
    match ToolIdentity::parse(tool_name)? {
        ToolIdentity::Read => return judge_file(ctx, Access::Read, None, args),
        ToolIdentity::Write => return judge_file(ctx, Access::Write, Some(CONTENT_ARG), args),
        ToolIdentity::Edit => return judge_file(ctx, Access::Write, Some(REPLACEMENT_ARG), args),
        ToolIdentity::Bash => {}
        ToolIdentity::TextSearch
        | ToolIdentity::AstSearch
        | ToolIdentity::RepoMap
        | ToolIdentity::DetectLanguages
        | ToolIdentity::WebSearch
        | ToolIdentity::WebFetch
        | ToolIdentity::UseSkill => return None,
    }
    let Some(command) = args.get("command").and_then(Value::as_str) else {
        return Some(Judged::Shell {
            findings: vec![Finding {
                rule: Rule::Unreadable,
                reason: "the command could not be read".to_string(),
                target: None,
            }],
            effect: Effect::Unknown,
        });
    };
    let shell = Shell::for_program(&shell_program()).unwrap_or(Shell::Posix);
    let paths = paths_of(ctx);
    let findings = classify(command, shell, &paths).findings().to_vec();
    let mut effect = effect(command, shell, &paths);
    // The guard places each read by its spelling, so a read it calls inside
    // the workspace is looked at on the disk (lulu#631): a link that leads
    // out, or anything that cannot be confirmed, is a read beyond it. Only a
    // line that would run unasked is looked at: Default is the one mode that
    // reads the effect, and the others ask anyway.
    if mode == Mode::Default
        && findings.is_empty()
        && effect == Effect::ReadsOnly(Reach::Workspace)
        && !reach::stays_inside(command, shell, &paths, StorageDirs::lulu_home().root())
    {
        effect = Effect::ReadsOnly(Reach::Beyond);
    }
    Some(Judged::Shell { findings, effect })
}

/// The URL guard's findings for a fetch of the address in `args`.
fn judge_url(ctx: &CapabilityContext, args: &Value) -> Option<Judged> {
    let findings = match args.get(URL_ARG).and_then(Value::as_str) {
        Some(address) => url::judge(address, &paths_of(ctx)).findings().to_vec(),
        None => vec![Finding {
            rule: url::Rule::Unreadable,
            reason: "the URL could not be read".to_string(),
            target: None,
        }],
    };
    (!findings.is_empty()).then_some(Judged::Url(findings))
}

/// What the guards find in a `read`, `write` or `edit`: the file guard's
/// findings for the path in `args` and, for a call that puts text in a file
/// (`text_arg` names the argument that holds it), the secrets guard's findings
/// for that text. The io tools resolve a relative path against the first
/// workspace folder, whatever folder the shell is in, so that is the folder it
/// is judged from. A call with no path to read is `unreadable`, never safe.
fn judge_file(
    ctx: &CapabilityContext,
    access: Access,
    text_arg: Option<&str>,
    args: &Value,
) -> Option<Judged> {
    let path = args.get(PATH_ARG).and_then(Value::as_str);
    let paths = tool_paths_of(ctx);
    let mut spelled_on_disk = None;
    let file = match path {
        Some(path) => {
            let mut findings = file::judge(access, path, &paths).findings().to_vec();
            // The guard never touches the disk, and the io tools only refuse a
            // symlink as the last part of a path: `docs/config` with `docs`
            // a link to `.git` is safe by its spelling and writes into the
            // repository's history. So the path is judged as the disk
            // resolves it too, and a finding on either spelling counts.
            let first = paths.cwd.clone();
            spelled_on_disk = resolved_on_disk(&first, path);
            if let Some(resolved) = &spelled_on_disk {
                for found in file::judge(access, resolved, &paths).findings() {
                    if !findings.iter().any(|known| known.rule == found.rule) {
                        findings.push(found.clone());
                    }
                }
            }
            findings
        }
        None => vec![Finding {
            rule: file::Rule::Unreadable,
            reason: "the path could not be read".to_string(),
            target: None,
        }],
    };
    let secrets = match text_arg {
        Some(arg) if !is_credentials_file(path, spelled_on_disk.as_deref(), &paths) => {
            secrets_in(args, arg)
        }
        _ => Vec::new(),
    };
    // A read with nothing found is read-only and runs as it did; a write
    // is always judged, since a safe one is not a risky one.
    (access == Access::Write || !file.is_empty()).then_some(Judged::File { file, secrets })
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
    let Some(text) = args.get(arg).and_then(Value::as_str) else {
        return Vec::new();
    };
    secrets::find(text)
        .findings()
        .iter()
        .filter(|found| asks_in_text(found.rule))
        .cloned()
        .collect()
}

/// `path` as the disk resolves it: relative to `root` (the folder the io tools
/// start from), `.` and `..` applied, and the deepest part that exists with
/// its symlinks followed, the rest appended as written. `None` when that is
/// the path as written already, or it cannot be spelled as text.
fn resolved_on_disk(root: &Path, path: &str) -> Option<String> {
    let given = Path::new(path);
    let written = capabilities_core::workspace_fs::normalize_absolute(&if given.is_absolute() {
        given.to_path_buf()
    } else {
        root.join(given)
    });
    let resolved = resolve_deepest(&written)?;
    (resolved != written).then(|| resolved.to_str().map(str::to_string))?
}

/// `path` with the symlinks of its deepest existing part followed and the rest
/// appended as written. `None` when no part of it exists.
fn resolve_deepest(path: &Path) -> Option<PathBuf> {
    path.ancestors().find_map(|ancestor| {
        let canonical = std::fs::canonicalize(ancestor).ok()?;
        let rest = path.strip_prefix(ancestor).ok()?;
        Some(canonical.join(rest))
    })
}

/// The directories a file tool's path is judged against: the workspace as the
/// shell sees it, from the first workspace folder, where the io tools start.
fn tool_paths_of(ctx: &CapabilityContext) -> Paths {
    let cwd = ctx.workspace_dirs.first().cloned().unwrap_or_default();
    paths(
        &cwd,
        std::env::home_dir(),
        &ctx.workspace_dirs,
        StorageDirs::lulu_home().root(),
    )
}

/// The directories a call's paths are judged against: the one `Paths` every
/// guard reads, from where the shell is now.
fn paths_of(ctx: &CapabilityContext) -> Paths {
    // Before the shell's first command it runs in the first workspace folder;
    // with no folder at all, every relative path is outside.
    let cwd = shell_cwd_now(ctx)
        .or_else(|| ctx.workspace_dirs.first().cloned())
        .unwrap_or_default();
    paths(
        &cwd,
        std::env::home_dir(),
        &ctx.workspace_dirs,
        StorageDirs::lulu_home().root(),
    )
}

/// The directories a line's paths are judged against, spelled the way the
/// shell sees them: the working directory and home as the file system names
/// them (`pwd` is physical), the workspace folders both as given and in that
/// form, so an absolute path written either way lands in the workspace. A
/// folder after the first that is not there now (a project's source on a disk
/// not mounted) is left out, as the io capability leaves it out: a path under
/// it is outside. The first is kept as given, since relative paths start there.
fn paths(cwd: &Path, home: Option<PathBuf>, workspaces: &[PathBuf], lulu_home: &Path) -> Paths {
    let mut folders = Vec::new();
    for (at, folder) in workspaces.iter().enumerate() {
        let canonical = match std::fs::canonicalize(folder) {
            Ok(canonical) => canonical,
            Err(_) if at == 0 => folder.clone(),
            Err(_) => continue,
        };
        for spelling in [folder.clone(), canonical] {
            if !folders.contains(&spelling) {
                folders.push(spelling);
            }
        }
    }
    // lulu's own folders, which the gate runs on: the Lulu home (`~/.lulu`, or
    // what `--home` and `LULU_HOME` chose, from the place `config` reads it)
    // and each workspace folder's `.lulu`, in both spellings like the
    // workspace folders.
    let mut protected = Vec::new();
    let named = std::iter::once(lulu_home.to_path_buf())
        .chain(folders.iter().map(|folder| folder.join(".lulu")));
    for folder in named {
        let resolved = resolve_deepest(&folder);
        for spelling in std::iter::once(folder).chain(resolved) {
            if !protected
                .iter()
                .any(|known: &Protected| known.path == spelling)
            {
                protected.push(Protected::folder(spelling, LULU_SETTINGS));
            }
        }
    }
    Paths::new(
        canonical(cwd),
        // Without a home to name, `~` is the root of the disk: as risky as
        // a place can be.
        home.map_or_else(|| PathBuf::from("/"), |home| canonical(&home)),
        folders,
    )
    .with_protected(protected)
}

/// What a question calls lulu's own folders: it follows `deletes` or
/// `writes to` in the guard's reason (`deletes lulu's settings`).
const LULU_SETTINGS: &str = "lulu's settings";

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finding(rule: Rule, reason: &str, target: Option<&str>) -> Finding<Rule> {
        Finding {
            rule,
            reason: reason.to_string(),
            target: target.map(str::to_string),
        }
    }

    fn url_finding(rule: url::Rule) -> Finding<url::Rule> {
        Finding {
            rule,
            reason: "fetches your own machine".to_string(),
            target: Some("127.0.0.1".to_string()),
        }
    }

    fn shell(findings: Vec<Finding<Rule>>, effect: Effect) -> Judged {
        Judged::Shell { findings, effect }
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
        assert_eq!(stance(Mode::Default, Some(&workspace)), Stance::Run);
        assert_eq!(stance(Mode::Default, Some(&beyond)), Stance::Ask);
        assert_eq!(stance(Mode::Default, Some(&changes)), Stance::Ask);
        assert_eq!(stance(Mode::Default, Some(&unknown)), Stance::Ask);
        assert_eq!(stance(Mode::Default, Some(&risky)), Stance::Ask);
        assert_eq!(stance(Mode::Default, Some(&elevated_read)), Stance::Ask);
        assert_eq!(stance(Mode::Default, None), Stance::Ask);
        for line in [&workspace, &beyond, &changes, &unknown] {
            assert_eq!(stance(Mode::Auto, Some(line)), Stance::Run);
            assert_eq!(stance(Mode::Bypass, Some(line)), Stance::Run);
        }
        assert_eq!(stance(Mode::Auto, Some(&risky)), Stance::Ask);
        assert_eq!(stance(Mode::Auto, Some(&elevated_read)), Stance::Ask);
        assert_eq!(stance(Mode::Auto, None), Stance::Classify);
        assert_eq!(stance(Mode::Bypass, Some(&risky)), Stance::Run);
        assert_eq!(stance(Mode::Bypass, None), Stance::Run);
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
        let judged = judge(&ctx, mode, "bash", &serde_json::json!({ "command": line }));
        stance(mode, judged.as_ref())
    }

    /// `Default` runs a line that reads only inside the workspace and asks
    /// about every other: one that reads beyond it, one that changes the
    /// machine, one the guard cannot read in full.
    #[test]
    fn default_runs_a_line_that_reads_inside_the_workspace() {
        for line in ["ls -la", "git status", "rg TODO src", "cat src/main.rs"] {
            assert_eq!(stance_of(Mode::Default, line, None), Stance::Run, "{line}");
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
            assert_eq!(stance_of(Mode::Default, line, None), Stance::Ask, "{line}");
        }
    }

    /// A listing of the home folder reaches what is below it, a secret
    /// included: it asks, where the same line in the workspace runs.
    #[test]
    fn default_asks_for_a_listing_run_from_the_home_folder() {
        let home = std::env::home_dir().expect("a home folder");
        assert_eq!(stance_of(Mode::Default, "ls", Some(&home)), Stance::Ask);
        assert_eq!(stance_of(Mode::Default, "ls", None), Stance::Run);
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
            Mode::Default,
            "bash",
            &serde_json::json!({ "command": "cat ~/.ssh/id_rsa" }),
        )
        .expect("a shell line is judged");
        let rules: Vec<String> = judged.risks().into_iter().map(|risk| risk.rule).collect();
        assert_eq!(rules, ["read_secret"]);
    }

    /// A fetch with a finding asks in `Default` and `Auto` (never the
    /// classifier) and runs in `Bypass`, whatever the rule.
    #[test]
    fn the_url_table_by_mode() {
        for rule in url::Rule::ALL {
            let found = Judged::Url(vec![url_finding(rule)]);
            assert_eq!(stance(Mode::Default, Some(&found)), Stance::Ask, "{rule:?}");
            assert_eq!(stance(Mode::Auto, Some(&found)), Stance::Ask, "{rule:?}");
            assert_eq!(stance(Mode::Bypass, Some(&found)), Stance::Run, "{rule:?}");
        }
    }

    fn file_finding(rule: file::Rule) -> Finding<file::Rule> {
        Finding {
            rule,
            reason: "writes to a path outside the workspace".to_string(),
            target: Some("/etc/hosts".to_string()),
        }
    }

    /// A safe write or edit runs in `Auto` and asks in `Default`; one with a
    /// finding asks in both, whatever the rule; `Bypass` runs every one and
    /// denies no file rule.
    #[test]
    fn the_file_table_by_mode() {
        let safe = Judged::File {
            file: Vec::new(),
            secrets: Vec::new(),
        };
        assert_eq!(stance(Mode::Default, Some(&safe)), Stance::Ask);
        assert_eq!(stance(Mode::Auto, Some(&safe)), Stance::Run);
        assert_eq!(stance(Mode::Bypass, Some(&safe)), Stance::Run);
        for rule in file::Rule::ALL {
            let found = Judged::File {
                file: vec![file_finding(rule)],
                secrets: Vec::new(),
            };
            assert_eq!(stance(Mode::Default, Some(&found)), Stance::Ask, "{rule:?}");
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
    }

    fn secret_finding(rule: secrets::Rule) -> Finding<secrets::Rule> {
        Finding {
            rule,
            reason: "holds an AWS access key".to_string(),
            target: Some("AKIA… (20 chars)".to_string()),
        }
    }

    /// A `write` or `edit` with a credential in its text asks in `Default` and
    /// `Auto` (never the classifier) and runs in `Bypass`, whatever the rule
    /// the guard names; the same text with nothing found is the safe row.
    #[test]
    fn the_secrets_table_by_mode() {
        for rule in secrets::Rule::ALL {
            let found = Judged::File {
                file: Vec::new(),
                secrets: vec![secret_finding(rule)],
            };
            assert_eq!(stance(Mode::Default, Some(&found)), Stance::Ask, "{rule:?}");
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

    /// Bypass denies exactly five shell rules, with a reason for each
    /// finding, and no URL rule.
    #[test]
    fn bypass_denies_five_rules_and_names_each_finding() {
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
                Rule::SendSecret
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

    /// The URL guard's wire names are what the question and the session rule
    /// read.
    #[test]
    fn a_url_finding_travels_under_the_guards_wire_name() {
        let found = Judged::Url(vec![url_finding(url::Rule::LocalAddress)]);
        let [risk] = found.risks().try_into().expect("one risk");
        assert_eq!(risk.rule, "local_address");
        assert_eq!(
            risk.rule,
            capabilities_core::LOCAL_ADDRESS_RULE,
            "the session rule keys on this name"
        );
        assert_eq!(risk.reason, "fetches your own machine");
        assert_eq!(risk.target.as_deref(), Some("127.0.0.1"));
        assert_eq!(url::Rule::Metadata.name(), "metadata");
        assert_eq!(url::Rule::Credentials.name(), "credentials");
    }

    /// Paths for a temporary home, with `lulu_home` the Lulu home, and a
    /// workspace folder inside a temporary folder.
    fn lulu_paths(home: &Path, lulu_home: &Path) -> (tempfile::TempDir, Paths) {
        let workspace = tempfile::tempdir().expect("a workspace");
        let paths = paths(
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

    /// The workspace is kept in both spellings and the working directory in
    /// the file system's: a path written either way is inside it.
    #[test]
    fn paths_spell_the_workspace_both_ways() {
        let root = std::env::temp_dir();
        let canonical_root = canonical(&root);
        let paths = paths(
            &root,
            None,
            std::slice::from_ref(&root),
            Path::new("/nowhere/.lulu"),
        );
        assert_eq!(paths.cwd, canonical_root);
        assert!(paths.workspaces.contains(&root));
        assert!(paths.workspaces.contains(&canonical_root));
        assert_eq!(paths.home, PathBuf::from("/"), "no home: the disk's root");
    }
}
