//! The sandbox tools, one module per tool. Each module holds that tool's
//! implementation (`run_<tool>`) plus the tests that exercise it; the schema and
//! wiring live with the `#[tool]`-annotated method in `lib.rs` (or, for the
//! code-intel tools, in the sibling `capability-code` crate).
//!
//! The filesystem/shell tools (`read`/`write`/`edit`/`bash`) bridge the
//! model's JSON tool-call schema to [`crate::state::Inner`]'s methods, applying
//! model-facing formatting (line numbers, truncation, error summarization).
//! The code-intel tools (`repo_map`/`ast_search`/`text_search`) are stateless
//! and resolve the workspace via `capabilities_core::workspace_dirs`; the
//! shared confinement helpers they depend on live here.
//!
//! Permission convention (deliberately trivial): a tool's `read_only` marking
//! is the whole spec. Read-only tools (`read` and the code-intel tools) run
//! without confirmation in any mode; writable tools (`write`/`edit`/`bash`) are
//! confirmed in Default and allowed in Bypass. Workspace confinement is a
//! separate impl guard: the un-prompted read-only tools must not read outside
//! the workspace — `read` enforces it via `Inner::ensure_within_workspace`, the
//! search tools via [`resolve_path`].

pub(crate) mod ast_search;
pub(crate) mod bash;
pub(crate) mod detect_languages;
pub(crate) mod edit;
pub(crate) mod read;
pub(crate) mod repo_map;
pub(crate) mod text_search;
pub(crate) mod write;

use std::path::{Path, PathBuf};

use capabilities_core::workspace_dirs;

/// Resolve the tool's path arg against the workspace root and confine the
/// result to that root. An absolute path is taken as-is, a relative path
/// joins to the workspace root; either way the lexically-normalized result
/// must stay under the workspace. A path that escapes — via `..` or an
/// absolute path pointing elsewhere — is rejected.
///
/// These tools (`text_search`/`ast_search`/`repo_map`) are `read_only`, so
/// they run without confirmation in any mode. Without this confinement the
/// model could read arbitrary files (`/etc/passwd`, `~/.ssh/id_rsa`) by
/// passing them as the path arg with no prompt — so confinement is what
/// makes running them un-prompted safe.
pub(crate) fn resolve_path(path_arg: Option<&str>) -> Result<PathBuf, String> {
    let workspace = workspace_dirs()
        .into_iter()
        .next()
        .unwrap_or_else(|| PathBuf::from("."));
    let workspace = crate::state::normalize_path(&make_absolute(&workspace));

    let candidate = match path_arg {
        // No path arg → the whole workspace; trivially confined.
        None => return Ok(workspace),
        Some(p) => {
            let p = Path::new(p);
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                workspace.join(p)
            }
        }
    };
    let candidate = crate::state::normalize_path(&make_absolute(&candidate));
    if !candidate.starts_with(&workspace) {
        return Err(format!(
            "path `{}` is outside the workspace",
            candidate.display()
        ));
    }
    // A non-existent path would otherwise walk an empty tree and return a
    // `file_count:0` / `symbol_count:0` envelope indistinguishable from a real
    // "no code here" — which silently misleads the agent into thinking a
    // populated directory is empty (a typo'd or wrong subpath reads as a dead
    // end). Surface it as an explicit error so the caller retries instead.
    if !candidate.exists() {
        return Err(format!("path `{}` does not exist", candidate.display()));
    }
    // Symlink-safe confinement. The lexical `starts_with` above is fooled by
    // an in-workspace symlink that points outside (e.g. `link.rs ->
    // /etc/passwd`), and these tools run without confirmation — so without
    // this an out-of-workspace file could be read with no prompt. Resolve
    // symlinks and re-check, mirroring `LocalIo::ensure_within_workspace`.
    confine_existing(&workspace, &candidate)?;
    Ok(candidate)
}

/// Confirm an existing `candidate` stays under `workspace_root` after symlink
/// resolution. Both sides are canonicalized so a symlinked path component or
/// target can't smuggle access outside the workspace. Mirrors the confinement
/// `LocalIo::ensure_within_workspace` applies to `read`.
pub(crate) fn confine_existing(workspace_root: &Path, candidate: &Path) -> Result<(), String> {
    let canon = candidate
        .canonicalize()
        .map_err(|e| format!("path `{}` could not be resolved: {e}", candidate.display()))?;
    let ws = workspace_root
        .canonicalize()
        .unwrap_or_else(|_| workspace_root.to_path_buf());
    if canon.starts_with(&ws) {
        Ok(())
    } else {
        Err(format!(
            "path `{}` resolves outside the workspace",
            candidate.display()
        ))
    }
}

/// Make `p` absolute by joining the current directory when relative, so two
/// paths can be compared on equal footing. Does not touch disk.
pub(crate) fn make_absolute(p: &Path) -> PathBuf {
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().map_or_else(|_| p.to_path_buf(), |c| c.join(p))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_path_confines_to_workspace() {
        // An absolute path outside the workspace is rejected.
        assert!(resolve_path(Some("/tmp")).is_err());
        assert!(resolve_path(Some("/etc/passwd")).is_err());
        // `..` traversal that escapes the workspace prefix is rejected.
        assert!(resolve_path(Some("../../../../../../../../etc")).is_err());
        // No path arg → the workspace root, always allowed.
        assert!(resolve_path(None).is_ok());
    }

    #[test]
    fn resolve_path_rejects_nonexistent_inside_workspace() {
        // An in-workspace path that doesn't exist must error, not resolve to a
        // dead tree that repo_map/grep would report as an empty (0-symbol) map.
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        capabilities_core::set_workspace_dirs(vec![workspace]);
        let err = resolve_path(Some("crates/does-not-exist-xyz")).unwrap_err();
        assert!(err.contains("does not exist"), "got: {err}");
        // repo_map surfaces it as an error envelope rather than a 0 map.
        let out = repo_map::run_repo_map(Some("crates/does-not-exist-xyz"), None, None).to_json();
        assert!(
            out.contains("error") && out.contains("does not exist"),
            "out={out}"
        );
    }

    // Regression: an in-workspace symlink pointing outside must NOT let the
    // auto-allowed search tools read out-of-workspace content. The lexical
    // `starts_with` check passes such a symlink; `confine_existing` resolves
    // it and rejects, matching `read`'s confinement.
    #[cfg(unix)]
    #[test]
    fn confine_existing_rejects_symlink_escape() {
        use tempfile::tempdir;
        let ws = tempdir().unwrap();
        let outside = tempdir().unwrap();
        std::fs::write(outside.path().join("secret.txt"), b"top secret").unwrap();
        // A symlinked file and a symlinked dir, both escaping the workspace.
        std::os::unix::fs::symlink(
            outside.path().join("secret.txt"),
            ws.path().join("link.txt"),
        )
        .unwrap();
        std::os::unix::fs::symlink(outside.path(), ws.path().join("escape")).unwrap();
        assert!(confine_existing(ws.path(), &ws.path().join("link.txt")).is_err());
        assert!(confine_existing(ws.path(), &ws.path().join("escape")).is_err());
        // A genuine in-workspace file is allowed.
        std::fs::write(ws.path().join("real.rs"), b"fn x() {}").unwrap();
        assert!(confine_existing(ws.path(), &ws.path().join("real.rs")).is_ok());
    }
}
