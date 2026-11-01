//! What the guards (`milo-local-guards`) mean for each mode: the tables of
//! the policy, and the glue that reads a call's input for a guard.
//!
//! The shell guard reads a `bash` call's line:
//!
//! | Mode | Safe line | Risky line |
//! |---|---|---|
//! | `Default` | asks, a session rule may cover it | asks with the findings; allow once or deny only |
//! | `Auto` | runs, no question and no classifier request | asks with the findings; allow once or deny only |
//! | `Bypass` | runs | runs, but a [`denies_in_bypass`] rule denies it without asking |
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
//! `Bypass` promises never to interrupt, not to accept anything: the four
//! shell rules that deny there are the ones where a weak local model being
//! wrong once costs a disk, a home directory or a running system. A tool no
//! guard reads is decided as it always was.

use capabilities_core::{
    fetches_url, shell_cwd_now, shell_program, CapabilityContext, ToolIdentity, URL_ARG,
};
use milo_local_guards::shell::{classify, Rule, Shell};
use milo_local_guards::url;
use milo_local_guards::{Finding, Paths, RuleName};
use model::RiskFinding;
use serde_json::Value;
use std::path::{Path, PathBuf};

use crate::Mode;

/// What a guard found in a call.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Judged {
    /// A `bash` call: every finding of the shell guard (none: the line is
    /// safe).
    Shell(Vec<Finding<Rule>>),
    /// A fetch the URL guard found something in. An address with no finding
    /// is not judged at all (`None`): its call is decided as any call of its
    /// tool is.
    Url(Vec<Finding<url::Rule>>),
}

impl Judged {
    /// The findings as the question shows them.
    pub(crate) fn risks(&self) -> Vec<RiskFinding> {
        match self {
            Self::Shell(findings) => risks(findings),
            Self::Url(findings) => risks(findings),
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
        (Mode::Bypass, Some(Judged::Shell(findings))) => {
            bypass_denial(findings, denies_in_bypass).map_or(Stance::Run, Stance::Deny)
        }
        (Mode::Bypass, Some(Judged::Url(findings))) => {
            bypass_denial(findings, denies_url_in_bypass).map_or(Stance::Run, Stance::Deny)
        }
        (Mode::Bypass, None) => Stance::Run,
        (Mode::Default, _) => Stance::Ask,
        (Mode::Auto, Some(Judged::Shell(findings))) if findings.is_empty() => Stance::Run,
        (Mode::Auto, Some(_)) => Stance::Ask,
        (Mode::Auto, None) => Stance::Classify,
    }
}

/// Whether `Bypass` denies a line with a finding of `rule`. Exhaustive on
/// purpose: a rule the guard learns is a compile error here until the table
/// says what `Bypass` does with it.
const fn denies_in_bypass(rule: Rule) -> bool {
    match rule {
        Rule::WipeDisk | Rule::StopSystem | Rule::Delete | Rule::SystemSettings => true,
        Rule::Elevated
        | Rule::RunDownloaded
        | Rule::GitDiscard
        | Rule::GitHistory
        | Rule::GitRemote
        | Rule::Overwrite
        | Rule::Permissions
        | Rule::RunInput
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
pub(crate) fn judge(ctx: &CapabilityContext, tool_name: &str, args: &Value) -> Option<Judged> {
    if fetches_url(tool_name) {
        return judge_url(ctx, args);
    }
    if ToolIdentity::parse(tool_name) != Some(ToolIdentity::Bash) {
        return None;
    }
    let Some(command) = args.get("command").and_then(Value::as_str) else {
        return Some(Judged::Shell(vec![Finding {
            rule: Rule::Unreadable,
            reason: "the command could not be read".to_string(),
            target: None,
        }]));
    };
    let shell = Shell::for_program(&shell_program()).unwrap_or(Shell::Posix);
    Some(Judged::Shell(
        classify(command, shell, &paths_of(ctx)).findings().to_vec(),
    ))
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

/// The directories a call's paths are judged against: the one `Paths` every
/// guard reads, from where the shell is now.
fn paths_of(ctx: &CapabilityContext) -> Paths {
    // Before the shell's first command it runs in the first workspace folder;
    // with no folder at all, every relative path is outside.
    let cwd = shell_cwd_now(ctx)
        .or_else(|| ctx.workspace_dirs.first().cloned())
        .unwrap_or_default();
    paths(&cwd, std::env::home_dir(), &ctx.workspace_dirs)
}

/// The directories a line's paths are judged against, spelled the way the
/// shell sees them: the working directory and home as the file system names
/// them (`pwd` is physical), the workspace folders both as given and in that
/// form, so an absolute path written either way lands in the workspace. A
/// folder after the first that is not there now (a project's source on a disk
/// not mounted) is left out, as the io capability leaves it out: a path under
/// it is outside. The first is kept as given, since relative paths start there.
fn paths(cwd: &Path, home: Option<PathBuf>, workspaces: &[PathBuf]) -> Paths {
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
    Paths::new(
        canonical(cwd),
        // Without a home to name, `~` is the root of the disk: as risky as
        // a place can be.
        home.map_or_else(|| PathBuf::from("/"), |home| canonical(&home)),
        folders,
    )
}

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

    #[test]
    fn the_table_by_mode() {
        let safe = Judged::Shell(Vec::new());
        let risky = Judged::Shell(vec![finding(Rule::Elevated, "runs as root", None)]);
        assert_eq!(stance(Mode::Default, Some(&safe)), Stance::Ask);
        assert_eq!(stance(Mode::Default, Some(&risky)), Stance::Ask);
        assert_eq!(stance(Mode::Default, None), Stance::Ask);
        assert_eq!(stance(Mode::Auto, Some(&safe)), Stance::Run);
        assert_eq!(stance(Mode::Auto, Some(&risky)), Stance::Ask);
        assert_eq!(stance(Mode::Auto, None), Stance::Classify);
        assert_eq!(stance(Mode::Bypass, Some(&safe)), Stance::Run);
        assert_eq!(stance(Mode::Bypass, Some(&risky)), Stance::Run);
        assert_eq!(stance(Mode::Bypass, None), Stance::Run);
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

    /// Bypass denies exactly four shell rules, with a reason for each
    /// finding, and no URL rule.
    #[test]
    fn bypass_denies_four_rules_and_names_each_finding() {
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
                Rule::StopSystem
            ]
        );
        assert!(
            url::Rule::ALL
                .into_iter()
                .all(|rule| !denies_url_in_bypass(rule)),
            "Bypass denies no fetch"
        );

        let line = Judged::Shell(vec![
            finding(Rule::Delete, "deletes your home directory", Some("~")),
            finding(Rule::Elevated, "runs as root", None),
            finding(Rule::StopSystem, "restarts the computer", None),
        ]);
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

    /// The workspace is kept in both spellings and the working directory in
    /// the file system's: a path written either way is inside it.
    #[test]
    fn paths_spell_the_workspace_both_ways() {
        let root = std::env::temp_dir();
        let canonical_root = canonical(&root);
        let paths = paths(&root, None, std::slice::from_ref(&root));
        assert_eq!(paths.cwd, canonical_root);
        assert!(paths.workspaces.contains(&root));
        assert!(paths.workspaces.contains(&canonical_root));
        assert_eq!(paths.home, PathBuf::from("/"), "no home: the disk's root");
    }
}
