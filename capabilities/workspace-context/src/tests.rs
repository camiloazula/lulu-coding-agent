#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use capabilities_core::{Capability, CapabilityContext, RequestHooks, TurnHooks};

use std::path::{Path, PathBuf};

use capabilities_core::budget::WindowPlan;

use crate::context::{discover_project_context, parse_head, render_context, truncate_guide};
use crate::guides::Rules;
use crate::state::ProjectContext;
use crate::WorkspaceContextCapability;

mod block;
mod framing;
mod guide_guard;
mod nested_guides;
mod off_profile;
mod source_folders;
mod worktrees;

const TEST_GUIDE_FILE: &str = "AGENTS.md";

/// The guide cap for an unknown window.
fn unknown_window_bytes() -> usize {
    WindowPlan::new(0).guide_bytes
}

/// Render the block `configure` would produce for `root` under `profile`.
async fn rendered_block(root: &Path, profile: config::Profile, window: usize) -> String {
    let dirs = [root.to_path_buf()];
    let project = discover_project_context(
        &dirs,
        config::GuideScope::Primary,
        Rules {
            profile,
            fallback: false,
        },
        None,
    );
    render_context(
        &dirs,
        &project,
        WindowPlan::new(window).guide_bytes,
        "",
        None,
    )
    .await
}

/// The block `before_request` adds to the system prompt for a session whose
/// context is `ctx`.
pub(super) async fn injected_block(
    capability: &WorkspaceContextCapability,
    ctx: &CapabilityContext,
) -> String {
    let mut messages = Vec::new();
    let mut suffix = String::new();
    let mut tool_defs = Vec::new();
    let mut edit = capabilities_core::RequestEdit {
        messages: &mut messages,
        system_suffix: &mut suffix,
        tool_defs: &mut tool_defs,
    };
    capability.before_request(ctx, &mut edit).await;
    assert!(messages.is_empty(), "nothing is added to the conversation");
    suffix
}

/// The span of the `kind` (`begin` or `end`) marker line of `file` in `text`:
/// from its `---` to just past its closing `---`. The marker names the file and
/// carries the nonce of its body (`[<16 hex digits>]`).
fn marker(text: &str, kind: &str, file: &str) -> (usize, usize) {
    let head = format!("\n--- {kind} {file} [");
    let start = text
        .find(&head)
        .unwrap_or_else(|| panic!("no {kind} marker for {file}: {text}"))
        + 1;
    let nonce = &text[start + head.len() - 1..];
    assert!(
        nonce[..16].chars().all(|ch| ch.is_ascii_hexdigit()) && nonce[16..].starts_with("] ---"),
        "the marker carries a 16-digit nonce: {nonce}"
    );
    (start, start + head.len() - 1 + 16 + "] ---".len())
}

/// A repository, with `HEAD` as given.
fn repo_on(head: &str) -> tempfile::TempDir {
    let repo = tempfile::tempdir().unwrap();
    std::fs::create_dir(repo.path().join(".git")).unwrap();
    std::fs::write(repo.path().join(".git/HEAD"), head).unwrap();
    repo
}

/// A linked worktree of `repo` at `dir`, laid out as `git worktree add` does:
/// the worktree's `.git` is a file naming its folder under `repo/.git/worktrees`,
/// which has the `commondir` and a `gitdir` naming that file back, and its own
/// `HEAD`. Returns that folder.
fn linked_worktree(repo: &Path, dir: &Path, head: &str, pointer: &str) -> PathBuf {
    let admin = repo.join(".git/worktrees/one");
    std::fs::create_dir_all(&admin).unwrap();
    std::fs::write(admin.join("HEAD"), head).unwrap();
    std::fs::write(admin.join("commondir"), "../..\n").unwrap();
    std::fs::write(
        admin.join("gitdir"),
        format!("{}\n", dir.join(".git").display()),
    )
    .unwrap();
    std::fs::write(
        dir.join(".git"),
        pointer.replace("{admin}", &admin.display().to_string()),
    )
    .unwrap();
    admin
}
