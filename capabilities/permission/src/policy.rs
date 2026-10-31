//! What the shell guard (`milo-local-guards`) means for each mode: the
//! one table of the policy, and the glue that reads a `bash` call's line.
//!
//! | Mode | Safe line | Risky line |
//! |---|---|---|
//! | `Default` | asks, a session rule may cover it | asks with the findings; allow once or deny only |
//! | `Auto` | runs, no question and no classifier request | asks with the findings; allow once or deny only |
//! | `Bypass` | runs | runs, but a [`denies_in_bypass`] rule denies it without asking |
//!
//! `Bypass` promises never to interrupt, not to accept anything: the four
//! rules that deny there are the ones where a weak local model being wrong
//! once costs a disk, a home directory or a running system. A tool other than
//! `bash` has no line to judge and is decided as it always was.

use capabilities_core::{shell_cwd_now, shell_program, CapabilityContext, ToolIdentity};
use milo_local_guards::shell::{classify, Finding, Paths, Rule, Shell};
use model::RiskFinding;
use serde_json::Value;
use std::path::{Path, PathBuf};

use crate::Mode;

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
    /// a call the guard has no opinion on (not a shell line) in `Auto`.
    Classify,
}

/// The stance for a call in `mode`. `judged` is the guard's findings for a
/// `bash` call (empty: the line is safe) and `None` for any other tool.
pub(crate) fn stance(mode: Mode, judged: Option<&[Finding]>) -> Stance {
    match (mode, judged) {
        (Mode::Bypass, Some(findings)) => bypass_denial(findings).map_or(Stance::Run, Stance::Deny),
        (Mode::Bypass, None) => Stance::Run,
        (Mode::Default, _) => Stance::Ask,
        (Mode::Auto, Some([])) => Stance::Run,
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

/// The refusal `Bypass` gives a line: `<reason> (<target>)` for each finding
/// of a rule it denies. `None` when none is.
fn bypass_denial(findings: &[Finding]) -> Option<String> {
    let reasons: Vec<String> = findings
        .iter()
        .filter(|finding| denies_in_bypass(finding.rule))
        .map(|finding| match &finding.target {
            Some(target) => format!("{} ({target})", finding.reason),
            None => finding.reason.clone(),
        })
        .collect();
    (!reasons.is_empty()).then(|| reasons.join("; "))
}

/// The findings as the question shows them.
pub(crate) fn risks(findings: &[Finding]) -> Vec<RiskFinding> {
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

/// The guard's findings for `tool_name(args)`: `None` when it is not a
/// `bash` call, else every finding (none: the line is safe). A call with no
/// command to read is risky, never safe.
pub(crate) fn judge(
    ctx: &CapabilityContext,
    tool_name: &str,
    args: &Value,
) -> Option<Vec<Finding>> {
    if ToolIdentity::parse(tool_name) != Some(ToolIdentity::Bash) {
        return None;
    }
    let Some(command) = args.get("command").and_then(Value::as_str) else {
        return Some(vec![Finding {
            rule: Rule::Unreadable,
            reason: "the command could not be read".to_string(),
            target: None,
        }]);
    };
    let shell = Shell::for_program(&shell_program()).unwrap_or(Shell::Posix);
    // Before the shell's first command it runs in the first workspace folder;
    // with no folder at all, every relative path is outside.
    let cwd = shell_cwd_now(ctx)
        .or_else(|| ctx.workspace_dirs.first().cloned())
        .unwrap_or_default();
    let paths = paths(&cwd, std::env::home_dir(), &ctx.workspace_dirs);
    Some(classify(command, shell, &paths).findings().to_vec())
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

    fn finding(rule: Rule, reason: &str, target: Option<&str>) -> Finding {
        Finding {
            rule,
            reason: reason.to_string(),
            target: target.map(str::to_string),
        }
    }

    #[test]
    fn the_table_by_mode() {
        let risky = [finding(Rule::Elevated, "runs as root", None)];
        assert_eq!(stance(Mode::Default, Some(&[])), Stance::Ask);
        assert_eq!(stance(Mode::Default, Some(&risky)), Stance::Ask);
        assert_eq!(stance(Mode::Default, None), Stance::Ask);
        assert_eq!(stance(Mode::Auto, Some(&[])), Stance::Run);
        assert_eq!(stance(Mode::Auto, Some(&risky)), Stance::Ask);
        assert_eq!(stance(Mode::Auto, None), Stance::Classify);
        assert_eq!(stance(Mode::Bypass, Some(&[])), Stance::Run);
        assert_eq!(stance(Mode::Bypass, Some(&risky)), Stance::Run);
        assert_eq!(stance(Mode::Bypass, None), Stance::Run);
    }

    /// Bypass denies exactly four rules, with a reason for each finding.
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

        let line = [
            finding(Rule::Delete, "deletes your home directory", Some("~")),
            finding(Rule::Elevated, "runs as root", None),
            finding(Rule::StopSystem, "restarts the computer", None),
        ];
        assert_eq!(
            stance(Mode::Bypass, Some(&line)),
            Stance::Deny("deletes your home directory (~); restarts the computer".to_string())
        );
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
