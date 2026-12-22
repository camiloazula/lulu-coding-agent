//! The `lulu` program is the launcher of the sandbox its `bash` commands run
//! in (`capability_io::sandbox::enter` first in `main`): handed a plan, it
//! applies it and becomes the command, and nothing else of lulu runs.

#![cfg(unix)]
#![expect(
    clippy::expect_used,
    reason = "test setup: a failed step should fail the test loudly"
)]

use std::path::Path;
use std::process::{Command, Output};

/// A plan as the io capability writes it: `source` writable, `/` readable.
fn plan(source: &Path, command: &str) -> String {
    serde_json::json!({
        "version": 3,
        "nonce": "launcher-test",
        "no_lulu_below": [source],
        "program": "/bin/sh",
        "args": ["-c", command],
        "read_dirs": ["/"],
        "write_dirs": [source],
        "write_files": [],
        "write_new": [],
        "read_only": [],
        "read_files": [],
        "hidden": [],
        "readable": [],
        "reopen_read": [],
        "reopen_write": [],
        "unlistable": null,
        "network": false,
        "processes": true,
    })
    .to_string()
}

fn launch(plan: &str, cwd: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_lulu"))
        .env("LULU_SANDBOX_PLAN", plan)
        .env("LULU_KEYRING", "memory")
        .current_dir(cwd)
        .output()
        .expect("lulu starts")
}

#[test]
fn lulu_runs_a_planned_command_under_the_sandbox() {
    let source = tempfile::tempdir().expect("a temp source");
    let source = dunce::canonicalize(source.path()).expect("canonical");
    let home = std::env::home_dir().expect("a home");
    let outside = home.join(format!(".lulu-launcher-test-{}", std::process::id()));

    let inside = launch(&plan(&source, "touch inside && echo wrote"), &source);
    assert_eq!(inside.status.code(), Some(0), "{inside:?}");
    assert_eq!(String::from_utf8_lossy(&inside.stdout).trim(), "wrote");
    assert!(source.join("inside").exists());

    let refused = launch(
        &plan(&source, &format!("touch '{}'", outside.display())),
        &source,
    );
    let wrote = outside.exists();
    let _ = std::fs::remove_file(&outside);
    assert!(!wrote, "the sandboxed command wrote {}", outside.display());
    assert_ne!(refused.status.code(), Some(0), "{refused:?}");
}

#[test]
fn a_plan_of_another_version_runs_nothing() {
    let source = tempfile::tempdir().expect("a temp source");
    let source = dunce::canonicalize(source.path()).expect("canonical");
    let mut newer: serde_json::Value =
        serde_json::from_str(&plan(&source, "echo ran")).expect("json");
    newer["version"] = serde_json::json!(4);
    let refused = launch(&newer.to_string(), &source);
    assert_eq!(refused.status.code(), Some(125), "{refused:?}");
    assert!(refused.stdout.is_empty(), "{refused:?}");
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("launcher-test: the launcher reads plans of version 3"),
        "{stderr}"
    );
}

#[test]
fn a_plan_lulu_cannot_read_runs_nothing_and_says_why() {
    let cwd = tempfile::tempdir().expect("a temp folder");
    let failed = launch("{not a plan", cwd.path());
    assert_eq!(failed.status.code(), Some(125), "{failed:?}");
    let stderr = String::from_utf8_lossy(&failed.stderr);
    assert!(
        stderr.starts_with("\u{1e}lulu-sandbox : the launcher could not read its plan"),
        "{stderr}"
    );
    assert!(failed.stdout.is_empty(), "nothing of lulu ran: {failed:?}");

    // A plan of another lulu (a field this one does not know) still carries
    // its nonce on the failure line, so the parent knows it from a command's.
    let source = dunce::canonicalize(cwd.path()).expect("canonical");
    let mut other: serde_json::Value =
        serde_json::from_str(&plan(&source, "echo ran")).expect("json");
    other["a_newer_restriction"] = serde_json::json!(true);
    let refused = launch(&other.to_string(), &source);
    assert_eq!(refused.status.code(), Some(125), "{refused:?}");
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr
            .starts_with("\u{1e}lulu-sandbox launcher-test: the launcher could not read its plan"),
        "{stderr}"
    );
}
