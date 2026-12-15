//! The `@` file picker (tui.md §9.14, app.md §9.14), the same in every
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
//! A project with sources (`docs/design/projects.md`) is scanned in every
//! folder ([`scan_project`]): the primary's entries are relative to it, as
//! always, and a file in a source is listed under the source's name and
//! written into the text by its absolute path, which the loader and the read
//! tools resolve from anywhere.

use std::cmp::Ordering;
use std::path::{Path, PathBuf};
use std::sync::Arc;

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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
    out.sort_by(|a, b| dir_then(a, b, |a, b| a.rel_path.cmp(&b.rel_path)));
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
        out.truncate(limit);
        return out;
    }

    if query.is_empty() {
        let mut out: Vec<FileEntry> = all
            .iter()
            .filter(|e| !e.rel_path.contains('/'))
            .cloned()
            .collect();
        out.sort_by(|a, b| dir_then(a, b, |a, b| a.name.cmp(&b.name)));
        out.truncate(limit);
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
/// its escapes undone.
#[must_use]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
            '\\' if at + 1 < fragment.len() => {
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
    let query = capabilities_core::attach::unescape_name(&raw);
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

/// How a row in one of the project's other folders is shown: under the
/// folder's name, the entry's own path after it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Shown {
    /// The folder's name and the entry's path in it.
    path: String,
    /// What the row's matched letters are looked for with (after the folder's
    /// path, when the query named it).
    query: String,
}

impl Shown {
    fn of(root: &Path, entry: &FileEntry, query: &str) -> Self {
        Self {
            path: format!("{}/{}", folder_name(root), entry.rel_path),
            query: query.to_string(),
        }
    }

    /// The row of `entry`, whose path is the absolute one the text takes.
    fn pick(&self, entry: &FileEntry) -> Pick {
        let shown = FileEntry {
            rel_path: self.path.clone(),
            name: entry.name.clone(),
            is_dir: entry.is_dir,
            len: entry.len,
        };
        Pick {
            path: entry.rel_path.clone(),
            ..pick(&shown, &self.query)
        }
    }
}

/// The folder's own name: what a row of it is listed under.
fn folder_name(folder: &Path) -> String {
    folder.file_name().map_or_else(
        || folder.to_string_lossy().into_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// `entry`, a file of the folder `root`, by its absolute path: what a mention
/// of it carries.
fn absolute(root: &Path, entry: &FileEntry) -> FileEntry {
    FileEntry {
        rel_path: root.join(&entry.rel_path).to_string_lossy().into_owned(),
        ..entry.clone()
    }
}

/// The `@…` a picker is narrowing on.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Mention {
    /// The `@`'s place in the text, in chars.
    at: usize,
    /// What follows it up to the caret, with its escapes undone.
    query: String,
}

/// What [`Picker::follow`] found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Follow {
    /// The picker is as it was, closed or open.
    Same,
    /// A mention was started: a frontend that wants fresh files reads the
    /// workspace again now; the files already read are used until then.
    Opened,
}

/// The picker's state, the one both frontends drive: the files read, the
/// mention the caret is in, the rows it leaves (made once per change, not per
/// frame) and which has the focus. A frontend tells it the text and the caret
/// after every key ([`Self::follow`]) and carries out what a choice writes
/// ([`Self::choose`]); it draws [`Self::rows`].
///
/// A file chosen leaves the text as `@path` against the caret, so the picker
/// goes on listing it until the text moves on (a space after it, as `enter`
/// writes); a folder is written with its `/` and the picker lists inside it.
#[derive(Default)]
pub struct Picker {
    index: Option<Arc<Vec<FileEntry>>>,
    /// The project's other folders, with their entries.
    sources: Arc<Vec<(PathBuf, Vec<FileEntry>)>>,
    /// For each of `entries`, what it is shown as when it is in a source.
    shown: Vec<Option<Shown>>,
    /// The text and caret the rows were made for, so a call that changed
    /// neither does no work.
    seen: Option<(String, usize)>,
    mention: Option<Mention>,
    entries: Vec<FileEntry>,
    picks: Vec<Pick>,
    focus: usize,
    /// `esc` closed the picker at this text; it opens again when the text
    /// changes.
    closed_for: Option<String>,
}

impl Picker {
    /// A picker already listing `entries` for what follows an `@`: what a
    /// frontend's drawing tests show without a workspace.
    #[must_use]
    pub fn listing(query: &str, entries: Vec<FileEntry>) -> Self {
        let mut picker = Self {
            mention: Some(Mention {
                at: 0,
                query: query.to_string(),
            }),
            ..Self::default()
        };
        picker.entries = entries;
        picker.make_picks();
        picker
    }

    /// Hand over the files a scan found; the rows are made again.
    pub fn set_index(&mut self, files: Vec<FileEntry>) {
        self.set_scan(Scan {
            files,
            sources: Vec::new(),
        });
    }

    /// Hand over the files of a project's folders ([`scan_project`]); the
    /// rows are made again.
    pub fn set_scan(&mut self, scan: Scan) {
        self.index = Some(Arc::new(scan.files));
        self.sources = Arc::new(scan.sources);
        self.seen = None;
    }

    /// Whether the workspace's files have been read.
    #[must_use]
    pub fn has_index(&self) -> bool {
        self.index.is_some()
    }

    /// Follow the text and the caret (in chars): open on a mention, narrow
    /// it, close when the caret leaves it.
    pub fn follow(&mut self, text: &str, cursor: usize) -> Follow {
        if self
            .seen
            .as_ref()
            .is_some_and(|(seen, at)| seen == text && *at == cursor)
        {
            return Follow::Same;
        }
        self.seen = Some((text.to_string(), cursor));
        if self.closed_for.as_deref() != Some(text) {
            self.closed_for = None;
        }
        let found = if self.closed_for.is_some() {
            None
        } else {
            detect_at_mention(text, cursor)
        };
        let was_open = self.mention.is_some();
        let Some((at, query)) = found else {
            self.mention = None;
            self.entries.clear();
            self.shown.clear();
            self.picks.clear();
            self.focus = 0;
            return Follow::Same;
        };
        let mention = Mention { at, query };
        let (entries, shown) = self.find(&mention.query);
        self.entries = entries;
        self.shown = shown;
        // Moving through the list is not a new query; typing is.
        if self.mention.as_ref() == Some(&mention) {
            self.focus = self.focus.min(self.entries.len().saturating_sub(1));
        } else {
            self.focus = 0;
        }
        self.mention = Some(mention);
        self.make_picks();
        if was_open {
            Follow::Same
        } else {
            Follow::Opened
        }
    }

    /// The rows `query` leaves: the primary's, then the other folders'. A
    /// query that starts with one of their paths is inside that folder
    /// alone, and the rest of it is the query there. Otherwise, with no
    /// folder named in the query, the empty query adds a row for each other
    /// folder, and a query that names no folder (no `/`) is looked for in
    /// each of them too, in what the primary's rows leave of [`LIMIT`].
    fn find(&self, query: &str) -> (Vec<FileEntry>, Vec<Option<Shown>>) {
        let empty = Vec::new();
        let index = self.index.as_deref().unwrap_or(&empty);
        if let Some((root, files, rest)) = self.inside(query) {
            let found = query_files(files, rest, LIMIT);
            let shown = found
                .iter()
                .map(|entry| Some(Shown::of(root, entry, rest)))
                .collect();
            return (
                found.iter().map(|entry| absolute(root, entry)).collect(),
                shown,
            );
        }
        let mut found = query_files(index, query, LIMIT);
        let mut shown: Vec<Option<Shown>> = vec![None; found.len()];
        if query.is_empty() {
            for (root, _) in self.sources.iter() {
                if found.len() >= LIMIT {
                    break;
                }
                found.push(FileEntry {
                    rel_path: root.to_string_lossy().into_owned(),
                    name: folder_name(root),
                    is_dir: true,
                    len: 0,
                });
                shown.push(Some(Shown {
                    path: folder_name(root),
                    query: String::new(),
                }));
            }
        } else if !query.contains('/') {
            for (root, files) in self.sources.iter() {
                let room = LIMIT.saturating_sub(found.len());
                if room == 0 {
                    break;
                }
                for entry in query_files(files, query, room) {
                    shown.push(Some(Shown::of(root, &entry, query)));
                    found.push(absolute(root, &entry));
                }
            }
        }
        (found, shown)
    }

    /// The other folder `query` is inside, with its entries and the rest of
    /// the query there: it names the folder's path, whole or followed by a
    /// `/` and more.
    fn inside<'a>(&'a self, query: &'a str) -> Option<(&'a Path, &'a [FileEntry], &'a str)> {
        self.sources.iter().find_map(|(root, files)| {
            let root_text = root.to_str()?;
            let rest = query.strip_prefix(root_text)?;
            let rest = match rest.strip_prefix('/') {
                Some(rest) => rest,
                None if rest.is_empty() => rest,
                None => return None,
            };
            Some((root.as_path(), files.as_slice(), rest))
        })
    }

    fn make_picks(&mut self) {
        let query = self.query();
        self.picks = self
            .entries
            .iter()
            .enumerate()
            .map(
                |(at, entry)| match self.shown.get(at).and_then(Option::as_ref) {
                    Some(shown) => shown.pick(entry),
                    None => pick(entry, query),
                },
            )
            .collect();
    }

    /// Whether the picker shows: a mention with files to list.
    #[must_use]
    pub fn is_open(&self) -> bool {
        self.mention.is_some() && !self.entries.is_empty()
    }

    /// What follows the `@`, escapes undone; empty when closed.
    #[must_use]
    pub fn query(&self) -> &str {
        self.mention.as_ref().map_or("", |mention| &mention.query)
    }

    /// The rows, each with where the query sits in it.
    #[must_use]
    pub fn rows(&self) -> &[Pick] {
        &self.picks
    }

    /// The focused row's place in [`Self::rows`].
    #[must_use]
    pub fn focus(&self) -> usize {
        self.focus
    }

    /// The focused row's path.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn focused(&self) -> Option<&str> {
        self.entries.get(self.focus).map(|e| e.rel_path.as_str())
    }

    /// `↑` (negative) or `↓` (positive), stopping at the ends.
    pub fn move_focus(&mut self, by: isize) {
        let last = self.entries.len().saturating_sub(1);
        self.focus = self.focus.saturating_add_signed(by).min(last);
    }

    /// Put the focus on the row at `at`.
    pub fn focus_row(&mut self, at: usize) {
        if at < self.entries.len() {
            self.focus = at;
        }
    }

    /// What choosing the focused row writes into `text` (the caret `cursor`
    /// in chars): `tab` leaves the caret against a file, `enter`
    /// (`keep_typing`) adds a space after it; a folder ends in `/` either
    /// way. The frontend sets the text and the caret, then follows them.
    #[must_use]
    pub fn choose(&self, text: &str, cursor: usize, keep_typing: bool) -> Option<Completion> {
        let mention = self.mention.as_ref()?;
        let entry = self.entries.get(self.focus)?;
        Some(complete(text, mention.at, cursor, entry, keep_typing))
    }

    /// `esc`: close at this text; typing opens it again.
    pub fn close(&mut self, text: &str) {
        self.closed_for = Some(text.to_string());
        self.mention = None;
        self.entries.clear();
        self.shown.clear();
        self.picks.clear();
        self.focus = 0;
        self.seen = None;
    }
}

#[cfg(test)]
mod tests;
