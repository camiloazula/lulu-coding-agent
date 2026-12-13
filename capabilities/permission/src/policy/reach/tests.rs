//! Real files in temporary folders: the disk check of a workspace read.
//!
//! A tempdir is under a temporary folder, which counts as inside, so a link
//! that leaves the workspace points at `/etc`, which exists on macOS and
//! Linux and is no temporary place.

#![cfg(unix)]
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;
use crate::policy::{judge, stance, Stance};
use crate::Mode;
use capabilities_core::CapabilityContext;
use std::ffi::OsStr;
use std::os::unix::fs::symlink;

mod confirming;
mod placing;

/// A workspace with a plain tree and no link.
fn plain_workspace() -> tempfile::TempDir {
    let workspace = tempfile::tempdir().expect("a workspace");
    let root = workspace.path();
    for folder in ["src", "src/sub", "docs"] {
        fs::create_dir_all(root.join(folder)).expect("a folder");
    }
    for file in [
        "a.rs",
        "b.md",
        "src/main.rs",
        "src/lib.rs",
        "src/sub/x.rs",
        "docs/hosts",
    ] {
        fs::write(root.join(file), "x\n").expect("a file");
    }
    workspace
}

/// The stance of `line` in `mode` for a workspace, run from `cwd` when given.
fn stance_in(mode: Mode, workspace: &Path, line: &str, cwd: Option<&Path>) -> Stance {
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = std::sync::Arc::from(vec![workspace.to_path_buf()]);
    if let Some(cwd) = cwd {
        let started = capabilities_core::shell_cwd(&ctx, workspace);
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

/// Every line must have the stance `want` in `Manual`.
fn default_stance(workspace: &Path, lines: &[&str], want: &Stance) {
    for line in lines {
        assert_eq!(
            &stance_in(Mode::Manual, workspace, line, None),
            want,
            "{line}"
        );
    }
}

fn runs(workspace: &Path, lines: &[&str]) {
    default_stance(workspace, lines, &Stance::Run);
}

fn asks(workspace: &Path, lines: &[&str]) {
    default_stance(workspace, lines, &Stance::Ask);
}

/// A link inside the workspace that leaves it.
fn link_out(workspace: &Path, name: &str) {
    symlink("/etc", workspace.join(name)).expect("a link");
}
