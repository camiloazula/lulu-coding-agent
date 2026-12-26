//! The sandbox tools, one module per tool. Each module holds that tool's
//! implementation (`run_<tool>`) plus the tests that exercise it; the schema and
//! wiring live with the `#[tool]`-annotated method in `capability.rs` (or, for
//! the code-intel tools, in the sibling `capability-code` crate's).
//!
//! The filesystem/shell tools (`read`/`write`/`edit`/`bash`) bridge the
//! model's JSON tool-call schema to [`crate::state::Inner`]'s methods, applying
//! model-facing formatting (line numbers, truncation, error summarization).
//! The code-intel tools (`repo_map`/`ast_search`/`text_search`) receive the
//! active backend's explicit workspace roots; the path helper they share
//! lives here. The files and directories their results name are written as
//! the path the file tools take, in one place ([`result_paths`]).
//!
//! Where a call may reach is the permission gate's to decide, never the
//! tool's: the gate judges each path, in each mode, before the call runs (a
//! `read` of a key or a write beyond the workspace asks in Manual and Auto,
//! a read beyond the workspace asks in Manual), and the tool then touches the
//! place the gate judged. Both place a path with `workspace_fs::tool_path`,
//! and the tool resolves it without following a symlink as its last part.

pub(crate) mod args;
pub(crate) mod ast_search;
pub(crate) mod bash;
pub(crate) mod bash_guard;
pub(crate) mod bash_notes;
pub(crate) mod detect_languages;
pub(crate) mod edit;
pub(crate) mod jobs;
pub(crate) mod near_file;
pub(crate) mod read;
pub(crate) mod redaction_marks;
pub(crate) mod repo_map;
pub(crate) mod result_paths;
pub(crate) mod search_failure;
pub(crate) mod shell_hint;
pub(crate) mod text_search;
pub(crate) mod tool_errors;
pub(crate) mod worktrees;
pub(crate) mod write;

use std::path::{Path, PathBuf};

/// Resolve the tool's path arg: `~` is the home folder, a relative path
/// starts at the first workspace root, and an absolute one is taken as it is
/// (`workspace_fs::tool_path`). The path must exist and its last part must
/// not be a symlink; it may be outside the workspace, where the permission
/// gate decided the call before it ran (`text_search` of `~/other-repo` asks
/// in Manual and runs in Auto, as `rg TODO ~/other-repo` does).
pub(crate) fn resolve_path_in(
    workspace: &[PathBuf],
    path_arg: Option<&str>,
) -> Result<PathBuf, tool_errors::PathError> {
    let fallback;
    let roots = if workspace.is_empty() {
        fallback = vec![std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))];
        &fallback
    } else {
        workspace
    };
    let placed = path_arg.map(|path| {
        capabilities_core::workspace_fs::tool_path(
            &roots[0],
            capabilities_core::guard_paths::tool_home().as_deref(),
            Path::new(path),
        )
    });
    capabilities_core::workspace_fs::resolve_existing_anywhere(roots, placed.as_deref())
        .map(|resolved| resolved.path)
        .map_err(|error| {
            let path = path_arg.unwrap_or(".").to_owned();
            if error.kind() == std::io::ErrorKind::NotFound {
                tool_errors::PathError::Missing { path }
            } else {
                tool_errors::PathError::Unresolved { path, error }
            }
        })
}

/// The folders a search with this `path` runs in: the one `path` names, or,
/// with no `path`, every folder of the project, the workspace root (the
/// first) before the others. A folder of the project that is gone is left
/// out, and one that is the same place as another is searched once.
pub(crate) fn search_roots(
    workspace: &[PathBuf],
    path_arg: Option<&str>,
) -> Result<Vec<PathBuf>, tool_errors::PathError> {
    let first = resolve_path_in(workspace, path_arg)?;
    let mut roots = vec![first];
    if path_arg.is_some() {
        return Ok(roots);
    }
    for folder in workspace.iter().skip(1) {
        let Some(named) = folder.to_str() else {
            continue;
        };
        if let Ok(root) = resolve_path_in(workspace, Some(named)) {
            if !roots.contains(&root) {
                roots.push(root);
            }
        }
    }
    Ok(roots)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace_dirs() -> Vec<PathBuf> {
        vec![Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crate parent")
            .parent()
            .expect("workspace parent")
            .to_path_buf()]
    }

    /// Where a search may reach is the gate's to decide: the tool resolves a
    /// path outside the workspace as one inside it, and refuses only what is
    /// not there.
    #[test]
    fn resolve_path_reaches_beyond_the_workspace() {
        let roots = workspace_dirs();
        let outside = tempfile::tempdir().unwrap();
        let canonical = dunce::canonicalize(outside.path()).unwrap();
        let given = outside.path().to_str().unwrap();
        assert_eq!(resolve_path_in(&roots, Some(given)).unwrap(), canonical);
        // `..` that leaves the workspace lands where it leads.
        let up = "../".repeat(roots[0].components().count());
        let climbed = format!("{up}{}", given.trim_start_matches('/'));
        assert_eq!(resolve_path_in(&roots, Some(&climbed)).unwrap(), canonical);
        // What is not there is still refused, inside or out.
        let gone = outside.path().join("gone");
        let error = resolve_path_in(&roots, gone.to_str()).unwrap_err();
        assert!(error.to_string().contains("does not exist"), "{error}");
        // No path arg → the workspace root.
        assert!(resolve_path_in(&roots, None).is_ok());
    }

    #[test]
    fn resolve_path_rejects_nonexistent_inside_workspace() {
        // An in-workspace path that doesn't exist must error, not resolve to a
        // dead tree that repo_map/grep would report as an empty (0-symbol) map.
        let workspace = workspace_dirs();
        let err = resolve_path_in(&workspace, Some("sdk/does-not-exist-xyz")).unwrap_err();
        assert!(err.to_string().contains("does not exist"), "got: {err}");
        // repo_map surfaces it as an error envelope rather than a 0 map.
        let out = repo_map::run_repo_map(&workspace, Some("sdk/does-not-exist-xyz"), None, None)
            .to_json();
        assert!(
            out.contains("error") && out.contains("does not exist"),
            "out={out}"
        );
    }

    // A symlink as the last part of the path is refused, inside the workspace
    // or leading out of it, as `read` refuses it. A folder reached through a
    // link resolves to where the disk puts it: that is the place the gate
    // judged, on the disk, before the call ran.
    #[cfg(unix)]
    #[test]
    fn a_symlink_as_the_last_part_is_refused() {
        use tempfile::tempdir;
        let workspace = tempdir().unwrap();
        let outside = tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), b"top secret").unwrap();
        // A symlinked file and a symlinked dir, both escaping the workspace.
        std::os::unix::fs::symlink(
            outside.path().join("secret.txt"),
            workspace.path().join("link.txt"),
        )
        .unwrap();
        std::os::unix::fs::symlink(outside.path(), workspace.path().join("escape")).unwrap();
        let roots = [workspace.path().to_path_buf()];
        assert!(resolve_path_in(&roots, Some("link.txt")).is_err());
        assert!(resolve_path_in(&roots, Some("escape")).is_err());
        let through = resolve_path_in(&roots, Some("escape/secret.txt")).unwrap();
        let real = dunce::canonicalize(outside.path()).unwrap();
        assert_eq!(through, real.join("secret.txt"));
        // A genuine in-workspace file is allowed.
        std::fs::write(workspace.path().join("real.rs"), b"fn x() {}").unwrap();
        assert!(resolve_path_in(&roots, Some("real.rs")).is_ok());
    }
}
