//! The picker's state ([`Picker`]): when it opens, narrows and closes, which
//! rows it shows, and what choosing one writes into the text ([`complete`]).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::{detect_at_mention, mention, pick, query_files, FileEntry, Pick, Scan, LIMIT};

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
        rel_path: written(&root.join(&entry.rel_path)),
        ..entry.clone()
    }
}

/// An absolute path as a mention writes it: with `/` on Windows too, where a
/// `\` in a mention would be escaped, and as the listed paths are written.
fn written(path: &Path) -> String {
    let text = path.to_string_lossy();
    if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.into_owned()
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

    /// Hand over the files of a project's folders
    /// ([`scan_project`](super::scan_project)); the rows are made again.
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
                    rel_path: written(root),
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
            let rest = query.strip_prefix(&written(root))?;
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
    pub fn focused(&self) -> Option<&str> {
        self.entries
            .get(self.focus)
            .map(|error| error.rel_path.as_str())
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
