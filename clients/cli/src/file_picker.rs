//! `@path` file picker. We walk the filesystem directly and cache the
//! results for the lifetime of the App.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "__pycache__",
    ".venv",
    "target",
    ".mypy_cache",
    ".pytest_cache",
    "dist",
    "build",
    ".next",
    ".nuxt",
    ".cargo",
    ".idea",
    ".vscode",
];

const MAX_DEPTH: usize = 6;
const MAX_FILES: usize = 5000;
pub(crate) const PICKER_PAGE: usize = 8;

#[derive(Debug, Clone)]
pub(crate) struct FileEntry {
    /// Path relative to the scan root, using `/` separators (matches the
    /// original's `relPath`).
    pub rel_path: String,
    pub name: String,
    pub is_dir: bool,
}

/// Directories sort before files; ties fall through to `tiebreak`. The
/// dir-first rule is shared by every file-picker sort site.
fn dir_then(
    a: &FileEntry,
    b: &FileEntry,
    tiebreak: impl Fn(&FileEntry, &FileEntry) -> Ordering,
) -> Ordering {
    if a.is_dir != b.is_dir {
        return if a.is_dir {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    tiebreak(a, b)
}

/// Walk the working directory and collect a flat list of entries. Skips
/// hidden files, common build/cache dirs, and bails out once `MAX_FILES`
/// entries have been collected so a giant monorepo can't stall the CLI.
pub(crate) fn scan_files(root: &Path) -> Vec<FileEntry> {
    let options = agent::capabilities_core::workspace_fs::WalkOptions {
        // The legacy recursive walker included entries seven components below
        // the root because it stopped recursing only after depth six.
        max_depth: Some(MAX_DEPTH + 1),
        // The core walker also yields the root entry itself.
        max_entries: Some(MAX_FILES + 1),
        standard_filters: false,
        include_hidden: false,
        skip_names: SKIP_DIRS.iter().map(|name| (*name).to_string()).collect(),
        ..agent::capabilities_core::workspace_fs::WalkOptions::default()
    };
    let mut out = agent::capabilities_core::workspace_fs::walk_nofollow(root, &options)
        .into_iter()
        .flatten()
        .filter_map(Result::ok)
        .filter(|entry| !entry.relative.as_os_str().is_empty())
        .take(MAX_FILES)
        .map(|entry| {
            let rel_path = entry
                .relative
                .to_string_lossy()
                .replace(std::path::MAIN_SEPARATOR, "/");
            let name = entry
                .path
                .file_name()
                .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
            FileEntry {
                rel_path,
                name,
                is_dir: entry.kind
                    == agent::capabilities_core::workspace_fs::WalkEntryKind::Directory,
            }
        })
        .collect::<Vec<_>>();
    out.sort_by(|a, b| dir_then(a, b, |a, b| a.rel_path.cmp(&b.rel_path)));
    out
}

/// Three query modes:
///   - empty query  → show top-level entries, dirs first
///   - "subdir/…"   → list entries inside `subdir`, optionally filtered by tail
///   - "partial"    → fuzzy-match the whole tree by substring on `rel_path`
pub(crate) fn query_files(all: &[FileEntry], query: &str, limit: usize) -> Vec<FileEntry> {
    if let Some(slash_at) = query.rfind('/') {
        let dir_part = &query[..slash_at];
        let filter = query[slash_at + 1..].to_lowercase();
        let mut out: Vec<FileEntry> = all
            .iter()
            .filter(|e| {
                let parent = match e.rel_path.rfind('/') {
                    Some(i) => &e.rel_path[..i],
                    None => "",
                };
                parent == dir_part && (filter.is_empty() || e.name.to_lowercase().contains(&filter))
            })
            .cloned()
            .collect();
        out.sort_by(|a, b| {
            if !filter.is_empty() {
                let a_starts = a.name.to_lowercase().starts_with(&filter);
                let b_starts = b.name.to_lowercase().starts_with(&filter);
                if a_starts != b_starts {
                    return if a_starts {
                        Ordering::Less
                    } else {
                        Ordering::Greater
                    };
                }
            }
            dir_then(a, b, |a, b| a.name.cmp(&b.name))
        });
        return out;
    }

    if query.is_empty() {
        let mut out: Vec<FileEntry> = all
            .iter()
            .filter(|e| !e.rel_path.contains('/'))
            .cloned()
            .collect();
        out.sort_by(|a, b| dir_then(a, b, |a, b| a.name.cmp(&b.name)));
        return out;
    }

    let q = query.to_lowercase();
    let mut out: Vec<FileEntry> = all
        .iter()
        .filter(|e| e.rel_path.to_lowercase().contains(&q))
        .cloned()
        .collect();
    out.sort_by(|a, b| {
        let a_name_start = a.name.to_lowercase().starts_with(&q);
        let b_name_start = b.name.to_lowercase().starts_with(&q);
        if a_name_start != b_name_start {
            return if a_name_start {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        let a_name_hit = a.name.to_lowercase().contains(&q);
        let b_name_hit = b.name.to_lowercase().contains(&q);
        if a_name_hit != b_name_hit {
            return if a_name_hit {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        let depth_a = a.rel_path.matches('/').count();
        let depth_b = b.rel_path.matches('/').count();
        depth_a.cmp(&depth_b)
    });
    out.truncate(limit);
    out
}

/// Locate the active `@…` fragment ending at `cursor_pos`. Returns
/// `(at_index, query)` if one is open — the `at_index` is the position of the
/// `@` (in chars), and query is the text between `@` and the cursor.
pub(crate) fn detect_at_mention(input: &str, cursor_pos: usize) -> Option<(usize, String)> {
    // Fast path: the overwhelmingly common keystroke has no active mention.
    // A byte scan for `@` short-circuits before collecting the whole input into
    // a `Vec<char>` — that collect otherwise runs on every keystroke (even after
    // a multi-KB paste) just to discover there's no `@` to detect. If `@` only
    // appears past the cursor, the full scan below still correctly returns None.
    if cursor_pos == 0 || !input.contains('@') {
        return None;
    }
    let chars: Vec<char> = input.chars().collect();
    let cursor = cursor_pos.min(chars.len());
    if cursor == 0 {
        return None;
    }
    // Scan backwards from cursor for the most recent '@' that isn't followed
    // by whitespace before the cursor. Work in char-space throughout so
    // multibyte characters before the `@` don't desync the index.
    let at_pos = chars[..cursor].iter().rposition(|&c| c == '@')?;
    let fragment: String = chars[at_pos + 1..cursor].iter().collect();
    if fragment.chars().any(char::is_whitespace) {
        return None;
    }
    Some((at_pos, fragment))
}

/// Resolve the scan root from the active agent bundle's workspace roots.
/// Prefer the root containing `cwd`; otherwise use the primary root and finally
/// fall back to `cwd` for detached/test construction.
pub(crate) fn resolve_scan_root(roots: &[PathBuf], cwd: &Path) -> PathBuf {
    agent::capabilities_core::workspace_fs::workspace_root_for(roots, cwd)
        .or_else(|_| {
            roots
                .first()
                .cloned()
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
        })
        .unwrap_or_else(|_| cwd.to_path_buf())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_root_uses_the_explicit_workspace_containing_cwd() {
        let one = tempfile::tempdir().unwrap();
        let two = tempfile::tempdir().unwrap();
        let cwd = two.path().join("src");
        std::fs::create_dir(&cwd).unwrap();
        let roots = [one.path().to_path_buf(), two.path().to_path_buf()];

        assert_eq!(resolve_scan_root(&roots, &cwd), two.path().to_path_buf());
    }

    #[test]
    fn scan_root_falls_back_to_primary_explicit_workspace_then_cwd() {
        let primary = tempfile::tempdir().unwrap();
        let detached = tempfile::tempdir().unwrap();
        let cwd = detached.path();

        assert_eq!(
            resolve_scan_root(&[primary.path().to_path_buf()], cwd),
            primary.path().to_path_buf()
        );
        assert_eq!(resolve_scan_root(&[], cwd), cwd);
    }
}
