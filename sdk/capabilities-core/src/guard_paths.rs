//! The one place the guards' [`Paths`] are built, and the one way an address
//! is judged.
//!
//! The permission gate judges a call's shell line, path or address before the
//! call runs. A tool that follows an address on its own (`web_fetch` at a
//! redirect, a browser tool at a redirect, a script's `location` or a click)
//! judges what it reaches with the same guard and the same directories, so a
//! `file:` address is placed the same way wherever it is read, and a rule the
//! gate applies is never one a tool applies differently.
//!
//! A [`Paths`] names the working directory, the home folder, the workspace
//! folders and lulu's own folders, each spelled as the file system names them,
//! and on WSL the mount of the Windows drives (`/mnt`), so a key under
//! `/mnt/c/Users/me/.ssh` is judged as the key it is.

use std::path::{Path, PathBuf};

use config::StorageDirs;
use milo_guards::url;
use milo_guards::{Finding, Paths, Protected};

use crate::{shell_cwd_now, CapabilityContext};

mod drive_mounts;

pub use drive_mounts::machine_drive_mounts;

/// What a question calls lulu's own folders: it follows `deletes` or
/// `writes to` in the guard's reason (`deletes lulu's settings`).
pub const LULU_SETTINGS: &str = "lulu's settings";

/// The directories a call's paths are judged against: the one `Paths` every
/// guard reads, from where the shell is now.
#[must_use]
pub fn guard_paths(ctx: &CapabilityContext) -> Paths {
    // Before the shell's first command it runs in the first workspace folder;
    // with no folder at all, every relative path is outside.
    let cwd = shell_cwd_now(ctx)
        .or_else(|| ctx.session.workspace_dirs.first().cloned())
        .unwrap_or_default();
    guard_paths_in(
        &cwd,
        std::env::home_dir(),
        &ctx.session.workspace_dirs,
        StorageDirs::lulu_home().root(),
        machine_drive_mounts(),
    )
}

/// The directories a file tool's path is judged against: the workspace as the
/// shell sees it, from the first workspace folder, where the io tools start.
#[must_use]
pub fn tool_guard_paths(ctx: &CapabilityContext) -> Paths {
    workspace_guard_paths(&ctx.session.workspace_dirs)
}

/// The directories for a tool that holds the workspace folders and no context:
/// [`guard_paths`] with the first folder as the working directory, the place a
/// session's shell starts from.
#[must_use]
pub fn workspace_guard_paths(workspaces: &[PathBuf]) -> Paths {
    let cwd = workspaces.first().cloned().unwrap_or_default();
    guard_paths_in(
        &cwd,
        std::env::home_dir(),
        workspaces,
        StorageDirs::lulu_home().root(),
        machine_drive_mounts(),
    )
}

/// The directories a line's paths are judged against, spelled the way the
/// shell sees them: the working directory and home as the file system names
/// them (`pwd` is physical), the workspace folders both as given and in that
/// form, so an absolute path written either way lands in the workspace. A
/// folder after the first that is not there now (a project's source on a disk
/// not mounted) is left out, as the io capability leaves it out: a path under
/// it is outside. The first is kept as given, since relative paths start there.
/// `drive_mounts` are where this machine mounts another system's drives
/// ([`machine_drive_mounts`]).
#[must_use]
pub fn guard_paths_in(
    cwd: &Path,
    home: Option<PathBuf>,
    workspaces: &[PathBuf],
    lulu_home: &Path,
    drive_mounts: &[PathBuf],
) -> Paths {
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
    .with_drive_mounts(drive_mounts.iter().cloned())
}

/// `path` with the symlinks of its deepest existing part followed and the rest
/// appended as written. `None` when no part of it exists. A path that exists
/// whole comes back as the file system names it, with no `/` added after it.
#[must_use]
pub fn resolve_deepest(path: &Path) -> Option<PathBuf> {
    path.ancestors().find_map(|ancestor| {
        let canonical = std::fs::canonicalize(ancestor).ok()?;
        let rest = path.strip_prefix(ancestor).ok()?;
        Some(if rest.as_os_str().is_empty() {
            canonical
        } else {
            canonical.join(rest)
        })
    })
}

/// The home folder a file tool's `~` stands for, as the file system names it:
/// the one the guards read `~` as, so the gate and the io tools place
/// `~/notes.md` in the same folder. `None` with no home to name.
#[must_use]
pub fn tool_home() -> Option<PathBuf> {
    std::env::home_dir().map(|home| canonical(&home))
}

/// `path` as the file system names it, or as given when it cannot say.
#[must_use]
pub fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// What the URL guard finds in `address`, judged against `paths`: every
/// finding, none when the address is safe to fetch. Judged by its spelling
/// alone, with no lookup (a public name whose own DNS points at a private
/// address is not seen).
#[must_use]
pub fn judge_address(address: &str, paths: &Paths) -> Vec<Finding<url::Rule>> {
    url::judge(address, paths).findings().to_vec()
}

/// The findings as one line for a refusal: each finding's reason with the
/// part of the address it is about (`fetches your own machine (127.0.0.1)`),
/// joined by `; `. The guard's targets are already masked (a password in the
/// address is never shown); a query or fragment, which may carry a token, is
/// cut from them too.
#[must_use]
pub fn describe_findings(findings: &[Finding<url::Rule>]) -> String {
    findings
        .iter()
        .map(|finding| match &finding.target {
            Some(target) => format!(
                "{} ({})",
                finding.reason,
                target.split(['?', '#']).next().unwrap_or_default()
            ),
            None => finding.reason.clone(),
        })
        .collect::<Vec<_>>()
        .join("; ")
}

/// `address` as a refusal may show it: the user-info and the query and
/// fragment (which may carry a token) left out, so a refusal never echoes a
/// secret. An address that cannot be read is not echoed at all.
#[must_use]
pub fn shown_address(address: &str) -> String {
    let Ok(mut parsed) = ::url::Url::parse(address) else {
        return "an address that could not be read".to_string();
    };
    let _ = parsed.set_username("");
    let _ = parsed.set_password(None);
    parsed.set_query(None);
    parsed.set_fragment(None);
    parsed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The workspace is kept in both spellings and the working directory in
    /// the file system's: a path written either way is inside it.
    #[test]
    fn paths_spell_the_workspace_both_ways() {
        let root = std::env::temp_dir();
        let canonical_root = canonical(&root);
        let paths = guard_paths_in(
            &root,
            None,
            std::slice::from_ref(&root),
            Path::new("/nowhere/.lulu"),
            &[],
        );
        assert_eq!(paths.cwd, canonical_root);
        assert!(paths.workspaces.contains(&root));
        assert!(paths.workspaces.contains(&canonical_root));
        assert_eq!(paths.home, PathBuf::from("/"), "no home: the disk's root");
    }

    /// The mounts the caller names are the ones the paths hold.
    #[test]
    fn paths_hold_the_drive_mounts_named() {
        let mounted = guard_paths_in(
            Path::new("/w"),
            None,
            &[PathBuf::from("/w")],
            Path::new("/l"),
            &[PathBuf::from("/mnt")],
        );
        assert_eq!(mounted.drive_mounts, [PathBuf::from("/mnt")]);
        let bare = guard_paths_in(
            Path::new("/w"),
            None,
            &[PathBuf::from("/w")],
            Path::new("/l"),
            &[],
        );
        assert!(bare.drive_mounts.is_empty());
    }

    #[test]
    fn a_refusal_never_echoes_a_password_or_a_query() {
        assert_eq!(
            shown_address("https://me:hunter2@example.com/a?token=abc#frag"),
            "https://example.com/a"
        );
        assert_eq!(
            shown_address("http://[::1"),
            "an address that could not be read"
        );
    }

    #[test]
    fn findings_read_as_one_line() {
        let paths = guard_paths_in(
            Path::new("/w"),
            None,
            &[PathBuf::from("/w")],
            Path::new("/l"),
            &[],
        );
        let found = judge_address("https://me:hunter2@127.0.0.1/", &paths);
        let line = describe_findings(&found);
        assert!(line.contains("127.0.0.1"), "{line}");
        assert!(!line.contains("hunter2"), "{line}");
        assert!(judge_address("https://example.com/", &paths).is_empty());
        // The guard keeps a query in its target; a refusal leaves it out.
        let found = judge_address("https://me:pw@example.com/a?token=s3cret#frag", &paths);
        let line = describe_findings(&found);
        assert!(line.contains("example.com/a"), "{line}");
        assert!(!line.contains("s3cret") && !line.contains("frag"), "{line}");
    }
}
