//! The `@` file picker, the same in every
//! frontend: which workspace files it lists, which `@…` fragment the caret is
//! in, which rows a query leaves (each with the folder it sits in and the
//! letters the query matched) and what choosing one writes into the text.
//! A frontend keeps how the sheet looks and which key reaches it; when the
//! picker opens, narrows and closes is [`Picker`], one state both of them
//! drive. Every frontend drives it inline, narrowed by the text and the caret:
//! the terminal's list under the input, the window's over the composer.
//!
//! The walk goes through `workspace_fs::walk_nofollow`, the one place the
//! workspace's files are traversed; a frontend keeps the result for as long
//! as it likes and scans again when it wants fresh files.
//!
//! A project with sources is scanned in every
//! folder ([`scan_project`]): the primary's entries are relative to it, as
//! always, and a file in a source is listed under the source's name and
//! written into the text by its absolute path, which the loader and the read
//! tools resolve from anywhere.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use capabilities_core::workspace_fs::{self, WalkEntryKind, WalkOptions};

use crate::commands::fuzzy;

mod picker;

pub use picker::{complete, Completion, Follow, Picker};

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
    /// A file's size in bytes (0 for a folder): the right of its row in a
    /// frontend that shows it.
    pub len: u64,
}

/// The files of a project as [`scan_project`] read them: the primary's, and
/// each source folder's with the folder.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Scan {
    /// The primary's entries, relative to it.
    pub files: Vec<FileEntry>,
    /// Each other folder of the project and its entries, relative to it.
    pub sources: Vec<(PathBuf, Vec<FileEntry>)>,
}

/// Directories sort before files; ties fall through to `tiebreak`. The
/// dir-first rule is shared by every file-picker sort site.
fn dir_then(
    first: &FileEntry,
    second: &FileEntry,
    tiebreak: impl Fn(&FileEntry, &FileEntry) -> Ordering,
) -> Ordering {
    if first.is_dir != second.is_dir {
        return if first.is_dir {
            Ordering::Less
        } else {
            Ordering::Greater
        };
    }
    tiebreak(first, second)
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
                len: entry.len,
            }
        })
        .collect::<Vec<_>>();
    out.sort_by(|first, second| {
        dir_then(first, second, |first, second| {
            first.rel_path.cmp(&second.rel_path)
        })
    });
    out
}

/// [`scan_files`] of the primary, and of each of the project's other folders
/// (`folders` are the folders the session works in, the primary first; one
/// that is the primary again is read once).
#[must_use]
pub fn scan_project(primary: &Path, folders: &[PathBuf]) -> Scan {
    let mut sources: Vec<(PathBuf, Vec<FileEntry>)> = Vec::new();
    for folder in folders {
        let known = folder == primary || sources.iter().any(|(known, _)| known == folder);
        if !known && folder.is_absolute() {
            sources.push((folder.clone(), scan_files(folder)));
        }
    }
    Scan {
        files: scan_files(primary),
        sources,
    }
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
            .filter(|error| {
                let parent = match error.rel_path.rfind('/') {
                    Some(i) => &error.rel_path[..i],
                    None => "",
                };
                parent == dir_part
                    && (filter.is_empty() || error.name.to_lowercase().contains(&filter))
            })
            .cloned()
            .collect();
        out.sort_by(|first, second| {
            if !filter.is_empty() {
                let a_starts = first.name.to_lowercase().starts_with(&filter);
                let b_starts = second.name.to_lowercase().starts_with(&filter);
                if a_starts != b_starts {
                    return if a_starts {
                        Ordering::Less
                    } else {
                        Ordering::Greater
                    };
                }
            }
            dir_then(first, second, |first, second| first.name.cmp(&second.name))
        });
        out.truncate(limit);
        return out;
    }

    if query.is_empty() {
        let mut out: Vec<FileEntry> = all
            .iter()
            .filter(|error| !error.rel_path.contains('/'))
            .cloned()
            .collect();
        out.sort_by(|first, second| {
            dir_then(first, second, |first, second| first.name.cmp(&second.name))
        });
        out.truncate(limit);
        return out;
    }

    let lowered = query.to_lowercase();
    let mut out: Vec<FileEntry> = all
        .iter()
        .filter(|error| error.rel_path.to_lowercase().contains(&lowered))
        .cloned()
        .collect();
    out.sort_by(|first, second| {
        let a_name_start = first.name.to_lowercase().starts_with(&lowered);
        let b_name_start = second.name.to_lowercase().starts_with(&lowered);
        if a_name_start != b_name_start {
            return if a_name_start {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        let a_name_hit = first.name.to_lowercase().contains(&lowered);
        let b_name_hit = second.name.to_lowercase().contains(&lowered);
        if a_name_hit != b_name_hit {
            return if a_name_hit {
                Ordering::Less
            } else {
                Ordering::Greater
            };
        }
        let depth_a = first.rel_path.matches('/').count();
        let depth_b = second.rel_path.matches('/').count();
        depth_a.cmp(&depth_b)
    });
    out.truncate(limit);
    out
}

/// Locate the active `@…` fragment ending at `cursor_pos`. Returns
/// `(at_index, query)` if one is open — the `at_index` is the position of the
/// `@` (in chars), and query is the text between `@` and the cursor, with
/// its escapes undone.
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
    let at_pos = chars[..cursor].iter().rposition(|&letter| letter == '@')?;
    // An `@` starts a mention only at the start of a word: `me@home` is an
    // address.
    if at_pos > 0 && !chars[at_pos - 1].is_whitespace() {
        return None;
    }
    let fragment = &chars[at_pos + 1..cursor];
    // A backslash and the char after it are one escape (`\ ` is a space in
    // the path, as the loader reads it); a bare whitespace ends the fragment.
    let mut raw = String::new();
    let mut at = 0;
    while at < fragment.len() {
        match fragment[at] {
            '\\' if at + 1 < fragment.len() && (!cfg!(windows) || fragment[at + 1] == ' ') => {
                raw.push('\\');
                raw.push(fragment[at + 1]);
                at += 2;
            }
            ch if ch.is_whitespace() => return None,
            ch => {
                raw.push(ch);
                at += 1;
            }
        }
    }
    Some((at_pos, query_of(&raw)))
}

/// What a mention's text asks for, its escapes undone. On Windows `\`
/// separates folders, as `/` does in the listed paths: only `\ ` and a leading
/// `\~` are escapes there.
fn query_of(raw: &str) -> String {
    if !cfg!(windows) {
        return capabilities_core::attach::unescape_name(raw);
    }
    let name = match raw.strip_prefix('\\') {
        Some(rest) if rest.starts_with('~') => rest,
        _ => raw,
    };
    name.replace("\\ ", " ").replace('\\', "/")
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
/// mention unless it is written `\ `, and a leading `~` is the home folder
/// unless it is written `\~` (`capabilities_core::attach::escape`).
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
    /// A file's size in bytes (0 for a folder).
    pub len: u64,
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
        len: entry.len,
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

#[cfg(test)]
mod tests;
