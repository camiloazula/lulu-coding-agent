//! Tests of the policy's tables by mode, its findings on the wire, and lulu's own folders.

use super::file_access::is_env_file;
use super::*;
use capabilities_core::workspace_fs::slash_spelled;
use milo_guards::shell::Shell;
use milo_guards::Paths;
use std::path::{Path, PathBuf};

mod bypass_lines;
mod drive_mounts;
mod git_bash;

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
    ctx.session.workspace_dirs = std::sync::Arc::from(vec![workspace.path().to_path_buf()]);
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

/// This machine's folders say nothing of the other one, so only a delete
/// below `/tmp` there is clear.
#[test]
fn a_delete_on_another_machine_asks_in_auto() {
    for line in ["ssh prod 'rm -rf /srv/app'", "echo 'rm -rf ~' | ssh prod"] {
        assert_eq!(stance_of(Mode::Auto, line, None), Stance::Ask, "{line}");
    }
    for line in ["ssh prod uptime", "ssh prod rm -f /tmp/app.tgz"] {
        assert_eq!(stance_of(Mode::Auto, line, None), Stance::Run, "{line}");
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
    ctx.session.workspace_dirs = std::sync::Arc::from(vec![workspace.path().to_path_buf()]);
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
    ctx.session.workspace_dirs = std::sync::Arc::from(vec![workspace.path().to_path_buf()]);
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
    // Windows' temporary folder is the user's: `/tmp` there is a folder of the
    // drive.
    let scratch = if cfg!(windows) {
        std::env::temp_dir()
            .join("scratch.json")
            .display()
            .to_string()
    } else {
        "/tmp/scratch.json".to_string()
    };
    assert_eq!(read(Mode::Manual, &scratch), None);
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
    ctx.session.workspace_dirs = std::sync::Arc::from(vec![workspace.path().to_path_buf()]);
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
        &[],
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
        judge_line(line, Shell::Posix, &paths)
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
    let spelled = reasons(&format!("echo x > {}/config.yaml", slash_spelled(&lulu)));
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

/// The disk's name of a share is `\\?\UNC\…`: the finding still names the path
/// as written, so nothing asked the file system about it.
#[cfg(windows)]
#[test]
fn a_file_call_on_a_share_is_judged_without_looking_at_it() {
    let workspace = tempfile::tempdir().expect("a workspace");
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = std::sync::Arc::from(vec![workspace.path().to_path_buf()]);
    // The machine's own disk, reached as a share.
    let path = "//localhost/c$/Windows/win.ini";
    for tool in ["read", "write"] {
        let args = serde_json::json!({ "path": path, "content": "x" });
        for mode in [Mode::Manual, Mode::Auto] {
            let judged = judge(&ctx, mode, tool, tool == "read", &args).expect("a finding");
            assert_eq!(stance(mode, Some(&judged)), Stance::Ask, "{tool}");
            for finding in judged.risks() {
                let target = finding.target.unwrap_or_default();
                assert!(!target.starts_with(r"\\?\"), "{target}");
            }
        }
    }
}
