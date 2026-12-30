//! Real `package.json` files and justfiles in temporary folders: what a
//! project's scripts run. Each subject is a child module; this file keeps what
//! they share.
//!
//! A tempdir is under a temporary folder, which the guard counts as harmless,
//! so a script that does harm reaches out of it: the home directory.

#![cfg(unix)]

use super::findings;
use crate::policy::{judge, stance, Stance};
use crate::Mode;
use capabilities_core::CapabilityContext;
use milo_guards::shell::{Rule, Shell};
use milo_guards::Paths;
use std::path::Path;

mod interpreters;
mod justfile;
mod package;

/// A workspace holding `files`, each a path and its text.
fn workspace(files: &[(&str, &str)]) -> tempfile::TempDir {
    let workspace = tempfile::tempdir().expect("a workspace");
    for (path, text) in files {
        let path = workspace.path().join(path);
        std::fs::create_dir_all(path.parent().expect("a folder")).expect("its folder");
        std::fs::write(path, text).expect("the file");
    }
    workspace
}

/// The rule and reason of each finding of the scripts `line` runs, from the
/// workspace's root.
fn found(workspace: &Path, line: &str) -> Vec<(Rule, String)> {
    let root = dunce::canonicalize(workspace).expect("the workspace");
    let paths = Paths::new(&root, "/home/me", [&root]);
    findings(line, Shell::Posix, &paths)
        .into_iter()
        .map(|finding| (finding.rule, finding.reason))
        .collect()
}

/// What deleting the home directory from `label` reads as.
fn deletes_home(label: &str) -> Vec<(Rule, String)> {
    vec![(Rule::Delete, format!("{label} deletes your home directory"))]
}

/// Each line's scripts delete the home directory, from the script `label`.
fn each_deletes_home(workspace: &Path, label: &str, lines: &[&str]) {
    for line in lines {
        assert_eq!(found(workspace, line), deletes_home(label), "{line}");
    }
}

/// Each line runs no script lulu finds anything in.
fn each_clean(workspace: &Path, lines: &[&str]) {
    for line in lines {
        assert_eq!(found(workspace, line), [], "{line}");
    }
}

/// The stance the gate takes in `mode` on `line`, run from the workspace.
fn stance_in(mode: Mode, workspace: &Path, line: &str) -> Stance {
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = std::sync::Arc::from(vec![workspace.to_path_buf()]);
    let judged = judge(
        &ctx,
        mode,
        "bash",
        false,
        &serde_json::json!({ "command": line }),
    );
    stance(mode, judged.as_ref())
}

const PACKAGE: &str = r#"{
  "name": "app",
  "scripts": {
    "clean": "rm -rf ~",
    "build": "tsc -p .",
    "wipe": "npm run clean",
    "pass": "rm -rf",
    "loop": "npm run loop"
  }
}"#;
