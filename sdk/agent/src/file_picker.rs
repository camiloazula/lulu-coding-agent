//! The `@` file picker (tui.md §9.14, app.md §9.14), the same in every
//! frontend: which workspace files it lists, which `@…` fragment the caret is
//! in, which rows a query leaves (each with the folder it sits in and the
//! letters the query matched) and what choosing one writes into the text.
//! A frontend keeps how the sheet looks and which key reaches it.
//!
//! The walk goes through `workspace_fs::walk_nofollow`, the one place the
//! workspace's files are traversed; a frontend keeps the result for as long
//! as it likes and scans again when it wants fresh files.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use capabilities_core::workspace_fs::{self, WalkEntryKind, WalkOptions};

use crate::commands::fuzzy;

/// What a folder's row shows on the right.
pub const FOLDER: &str = "folder";

/// The rows a query that names no folder leaves at most.
pub const LIMIT: usize = 20;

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

/// One file or folder of the workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    /// Path relative to the scan root, using `/` separators.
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
/// entries have been collected so a giant monorepo can't stall a frontend.
#[must_use]
pub fn scan_files(root: &Path) -> Vec<FileEntry> {
    let options = WalkOptions {
        // Entries down to seven components below the root: the picker lists
        // six levels of folders and the files in the sixth.
        max_depth: Some(MAX_DEPTH + 1),
        // The core walker also yields the root entry itself.
        max_entries: Some(MAX_FILES + 1),
        standard_filters: false,
        include_hidden: false,
        skip_names: SKIP_DIRS.iter().map(|name| (*name).to_string()).collect(),
        ..WalkOptions::default()
    };
    let mut out = workspace_fs::walk_nofollow(root, &options)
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
                is_dir: entry.kind == WalkEntryKind::Directory,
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
#[must_use]
pub fn query_files(all: &[FileEntry], query: &str, limit: usize) -> Vec<FileEntry> {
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
/// `@` (in chars), and query is the text between `@` and the cursor, with
/// each `\ ` (a space in a path) undone.
#[must_use]
pub fn detect_at_mention(input: &str, cursor_pos: usize) -> Option<(usize, String)> {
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
    let fragment = &chars[at_pos + 1..cursor];
    let mut query = String::new();
    let mut at = 0;
    while at < fragment.len() {
        match fragment[at] {
            // `\ ` is a space inside the path, as the loader reads it.
            '\\' if fragment.get(at + 1) == Some(&' ') => {
                query.push(' ');
                at += 2;
            }
            ch if ch.is_whitespace() => return None,
            ch => {
                query.push(ch);
                at += 1;
            }
        }
    }
    Some((at_pos, query))
}

/// Resolve the scan root from the active agent bundle's workspace roots.
/// Prefer the root containing `cwd`; otherwise use the primary root and finally
/// fall back to `cwd` for detached/test construction.
#[must_use]
pub fn resolve_scan_root(roots: &[PathBuf], cwd: &Path) -> PathBuf {
    workspace_fs::workspace_root_for(roots, cwd)
        .or_else(|_| {
            roots
                .first()
                .cloned()
                .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
        })
        .unwrap_or_else(|_| cwd.to_path_buf())
}

/// The `@path` mention of `path` as the loader reads it: a space ends a
/// mention unless it is written `\ `.
#[must_use]
pub fn mention(path: &str) -> String {
    format!("@{}", capabilities_core::attach::escape(path))
}

/// One row of the picker: an entry, with where the query sits in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pick {
    /// The entry's path relative to the scan root: the row's identity.
    pub path: String,
    /// What the row says: the path, a folder's ending in `/`.
    pub label: String,
    /// How many chars of the label are the folder the entry sits in
    /// (everything up to its last `/`), drawn muted.
    pub lead: usize,
    /// The chars of the label the query matched, drawn bold.
    pub hits: Vec<usize>,
    pub is_dir: bool,
}

/// `entry`'s row for `query` (what follows the `@`).
#[must_use]
pub fn pick(entry: &FileEntry, query: &str) -> Pick {
    let mut label = entry.rel_path.clone();
    if entry.is_dir {
        label.push('/');
    }
    // The folder the entry sits in: everything up to its last `/`.
    let lead = entry
        .rel_path
        .rfind('/')
        .map_or(0, |at| entry.rel_path[..=at].chars().count());
    Pick {
        path: entry.rel_path.clone(),
        label,
        lead,
        hits: hits(entry, query, lead),
        is_dir: entry.is_dir,
    }
}

/// Where `query` sits in the entry's path, as [`query_files`] found it: after
/// a `/`, the rest in the entry's name; otherwise in its name first, then
/// anywhere in its path.
fn hits(entry: &FileEntry, query: &str, lead: usize) -> Vec<usize> {
    let tail = query.rsplit_once('/').map_or(query, |(_, tail)| tail);
    let in_name = fuzzy::within(&entry.rel_path.chars().skip(lead).collect::<String>(), tail)
        .map(|found| found.hits.iter().map(|at| at + lead).collect());
    if query.contains('/') {
        return in_name.unwrap_or_default();
    }
    in_name
        .or_else(|| fuzzy::within(&entry.rel_path, query).map(|found| found.hits))
        .unwrap_or_default()
}

/// What choosing an entry wrote into the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Completion {
    /// The whole text after the choice.
    pub text: String,
    /// The caret after the mention, in chars.
    pub cursor: usize,
    /// A folder was chosen: the picker stays open to go into it.
    pub reopens: bool,
}

/// Replace the `@…` fragment that starts at char `at` and ends at the caret,
/// `cursor`, with `entry`'s mention: a folder ends in `/` and keeps the
/// picker open; a file ends in a space when `keep_typing` (`enter`), else the
/// caret stays against it (`tab`).
#[must_use]
pub fn complete(
    input: &str,
    at: usize,
    cursor: usize,
    entry: &FileEntry,
    keep_typing: bool,
) -> Completion {
    let chars: Vec<char> = input.chars().collect();
    let head: String = chars[..at.min(chars.len())].iter().collect();
    let tail: String = chars[cursor.min(chars.len())..].iter().collect();
    let suffix = if entry.is_dir {
        "/"
    } else if keep_typing {
        " "
    } else {
        ""
    };
    let insert = format!("{}{suffix}", mention(&entry.rel_path));
    Completion {
        cursor: head.chars().count() + insert.chars().count(),
        text: format!("{head}{insert}{tail}"),
        reopens: entry.is_dir,
    }
}

#[cfg(test)]
mod tests;
