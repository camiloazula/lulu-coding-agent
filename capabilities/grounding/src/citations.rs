//! The unshown-citation rule: a citation (`sandbox.rs:95-151`,
//! `policy.rs:280-305`) must point at lines the tools showed, at a file that is
//! there, and at lines that hold what the sentence quotes from them.
//!
//! Session 1ead766d's report cited `sandbox.rs:1-1211` after reading 1-657,
//! 692-760 and 1162-1211 of it, `secure-storage.rs:66-93` for a file named
//! `sdk/secure-storage/src/lib.rs`, and "`unwrap()` … in non-test paths (e.g.
//! `withheld_key.rs:80`)" for a line that holds `.unwrap_or_else(`. Each is a
//! fact of the tool calls and of the file on disk; none needs a judgment of
//! the prose.
//!
//! Abstains where it cannot tell: a path that names no file this session
//! showed and the workspace walk could not finish, a quote with more than one
//! candidate file, a range too wide to say where a call is.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use capabilities_core::workspace_fs::{
    self, is_unasked_share, slash_spelled, WalkEntryKind, WalkOptions,
};

use super::claims::is_test_path;
use super::shown::{ends_with_components, Shown};

/// The extensions of a file a citation names: source, config and prose.
const CITED_EXTENSIONS: &[&str] = &[
    "rs", "py", "pyi", "ts", "tsx", "js", "jsx", "mjs", "cjs", "go", "java", "kt", "kts", "c", "h",
    "cc", "cpp", "hpp", "cs", "rb", "php", "swift", "scala", "zig", "lua", "ex", "exs", "sh",
    "bash", "zsh", "sql", "toml", "yaml", "yml", "json", "md", "txt", "html", "css", "vue",
    "svelte",
];

/// The most workspace entries walked to find a cited file.
const MAX_WALK: usize = 50_000;

/// The folders the walk without ignore rules leaves out: version control and
/// what builds and package managers make, which would fill [`MAX_WALK`] in a
/// built workspace and hold no file a citation means.
const UNWALKED: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "target",
    "node_modules",
    ".venv",
    "venv",
    "__pycache__",
    ".tox",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
    ".gradle",
    ".next",
    ".nuxt",
    ".turbo",
    ".cache",
];

/// The largest file read to see what its cited lines hold.
const MAX_CITED_BYTES: u64 = 2 * 1024 * 1024;

/// How many lines around a cited range a quoted call may be on.
const QUOTE_WINDOW: usize = 2;

/// The widest range a quoted call is looked for in: wider says which part of
/// the file the sentence is about, not where the call is.
const MAX_QUOTED_RANGE: usize = 40;

/// One `path:N`, `path:a-b` or `path:a-b, c-d` of a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Citation {
    /// As the text wrote it: `sandbox.rs:20-21, 1174-1208`.
    pub(super) text: String,
    pub(super) path: String,
    pub(super) ranges: Vec<(usize, usize)>,
}

/// The citations of `text`.
pub(super) fn citations(text: &str) -> Vec<Citation> {
    let bytes = text.as_bytes();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(offset) = text[at..].find(':') {
        let colon = at + offset;
        at = colon + 1;
        let start = text[..colon]
            .rfind(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/')))
            .map_or(0, |before| before + 1);
        let start = if cfg!(windows) {
            with_drive(text, start)
        } else {
            start
        };
        let path = &text[start..colon];
        let Some((first, mut end)) = range_at(text, colon + 1) else {
            continue;
        };
        if !is_cited_path(path) || bytes.get(end).is_some_and(u8::is_ascii_alphabetic) {
            continue;
        }
        let mut ranges = vec![first];
        // `sandbox.rs:20-21, 1174-1208`: more ranges of the same file.
        while text[end..].starts_with(", ") {
            match range_at(text, end + 2) {
                Some((range, next))
                    if !text[next..].starts_with(|ch: char| ch.is_alphanumeric() || ch == '.') =>
                {
                    ranges.push(range);
                    end = next;
                }
                _ => break,
            }
        }
        found.push(Citation {
            text: text[start..end].to_string(),
            path: path.trim_start_matches("./").to_string(),
            ranges,
        });
        at = end;
    }
    found
}

/// `start`, moved back over a Windows drive (`C:`) when the path there goes
/// on from it (`C:/ws/a.rs`).
fn with_drive(text: &str, start: usize) -> usize {
    match &text.as_bytes()[..start] {
        [before @ .., letter, b':']
            if text[start..].starts_with('/')
                && letter.is_ascii_alphabetic()
                && !before.last().is_some_and(u8::is_ascii_alphanumeric) =>
        {
            start - 2
        }
        _ => start,
    }
}

/// The `N` or `a-b` at `at`, and where it ends.
fn range_at(text: &str, at: usize) -> Option<((usize, usize), usize)> {
    let digits = |from: usize| {
        let length = text[from..].bytes().take_while(u8::is_ascii_digit).count();
        (length > 0)
            .then(|| text[from..from + length].parse::<usize>().ok())
            .flatten()
            .map(|n| (n, from + length))
    };
    let (from, end) = digits(at)?;
    if from == 0 {
        return None;
    }
    let dash = text[end..]
        .chars()
        .next()
        .filter(|ch| matches!(ch, '-' | '–' | '—'));
    if let Some(dash) = dash {
        if let Some((to, after)) = digits(end + dash.len_utf8()) {
            if to >= from {
                return Some(((from, to), after));
            }
        }
    }
    Some(((from, from), end))
}

/// Whether `path` is a file a citation names: a known extension after a
/// name, and no address (`example.com:8080`).
fn is_cited_path(path: &str) -> bool {
    let Some((name, ext)) = path.rsplit_once('.') else {
        return false;
    };
    let file = name.rsplit('/').next().unwrap_or(name);
    !file.is_empty() && file.chars().any(char::is_alphabetic) && CITED_EXTENSIONS.contains(&ext)
}

/// What a cited path is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Resolved {
    /// Files the tools showed whose path ends with it (normalized).
    Shown(Vec<String>),
    /// Files in the workspace the tools never showed.
    Unshown(Vec<String>),
    /// No file in the workspace has that path, ignored, hidden or not; the
    /// nearest name, if any.
    Missing(Option<String>),
    /// It cannot be told: the walk did not finish.
    Unknown,
}

/// Resolves cited paths against what was shown and the workspace, walking
/// the workspace at most once.
pub(super) struct Resolver<'a> {
    shown: &'a Shown,
    roots: &'a [PathBuf],
    /// Every file of the workspace the standard filters keep, relative to
    /// its root and absolute.
    files: Walked,
    /// Every file, ignored and hidden ones too: walked only when a cited
    /// path is not among `files`, before saying it is not there.
    all_files: Walked,
    /// The lines of each file read, read once.
    lines: HashMap<String, Option<Vec<String>>>,
    /// The most entries a walk goes through ([`MAX_WALK`]).
    max_walk: usize,
}

impl<'a> Resolver<'a> {
    pub(super) fn new(shown: &'a Shown, roots: &'a [PathBuf]) -> Self {
        Self {
            shown,
            roots,
            files: Walked::NotYet,
            all_files: Walked::NotYet,
            lines: HashMap::new(),
            max_walk: MAX_WALK,
        }
    }

    #[cfg(test)]
    fn with_max_walk(mut self, max_walk: usize) -> Self {
        self.max_walk = max_walk;
        self
    }

    /// The lines of the file at `path`, read once.
    pub(super) fn lines(&mut self, path: &str) -> Option<&[String]> {
        self.lines
            .entry(path.to_string())
            .or_insert_with(|| file_lines(path))
            .as_deref()
    }

    pub(super) fn resolve(&mut self, path: &str) -> Resolved {
        let shown = self.shown.candidates(path);
        if !shown.is_empty() {
            let mut shown: Vec<String> = shown.into_iter().map(str::to_string).collect();
            shown.sort();
            return Resolved::Shown(shown);
        }
        // An answer that names a share is not followed there: nobody was asked.
        if is_unasked_share(Path::new(path), self.roots) {
            return Resolved::Unknown;
        }
        if Path::new(path).is_absolute() {
            return if Path::new(path).is_file() {
                Resolved::Unshown(vec![path.to_string()])
            } else {
                Resolved::Missing(None)
            };
        }
        let direct: Vec<String> = self
            .roots
            .iter()
            .map(|root| root.join(path))
            .filter(|joined| joined.is_file())
            .map(|joined| slash_spelled(&joined))
            .collect();
        if !direct.is_empty() {
            return Resolved::Unshown(direct);
        }
        let Some(files) = self.files() else {
            return Resolved::Unknown;
        };
        let found: Vec<String> = files
            .iter()
            .filter(|(relative, _)| ends_with_components(relative, path))
            .map(|(_, absolute)| absolute.clone())
            .collect();
        if !found.is_empty() {
            return Resolved::Unshown(found);
        }
        // `.github/workflows/ci.yml`, a vendored or generated file: there,
        // though the filtered walk skips it.
        if matches!(self.all_files, Walked::NotYet) {
            self.all_files = walk(self.roots, false, self.max_walk);
        }
        let Walked::Files(all, complete) = &self.all_files else {
            return Resolved::Unknown;
        };
        let complete = *complete;
        let found: Vec<String> = all
            .iter()
            .filter(|(relative, _)| ends_with_components(relative, path))
            .map(|(_, absolute)| absolute.clone())
            .collect();
        if !found.is_empty() {
            return Resolved::Unshown(found);
        }
        // An entry the walk could not read, or a path into a folder it
        // leaves out (`node_modules/x/index.js`), may hold it.
        let unwalked = path.split('/').any(|part| UNWALKED.contains(&part));
        if !complete || unwalked {
            return Resolved::Unknown;
        }
        Resolved::Missing(self.nearest(path))
    }

    /// The workspace's files, walked once.
    fn files(&mut self) -> Option<&Vec<(String, String)>> {
        if matches!(self.files, Walked::NotYet) {
            self.files = walk(self.roots, true, self.max_walk);
        }
        match &self.files {
            Walked::Files(files, _) => Some(files),
            Walked::NotYet | Walked::Unfinished => None,
        }
    }

    /// A file whose path has a folder or name that is the cited file's stem:
    /// `secure-storage.rs` is `sdk/secure-storage/src/lib.rs`. A file the
    /// tools showed is preferred.
    fn nearest(&mut self, path: &str) -> Option<String> {
        let file = path.rsplit('/').next().unwrap_or(path);
        let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
        let has_stem = |candidate: &str| {
            candidate.split('/').any(|part| {
                part == stem || part.rsplit_once('.').is_some_and(|(base, _)| base == stem)
            })
        };
        let mut shown: Vec<String> = self
            .shown
            .paths()
            .map(|shown_path| self.relative(shown_path))
            .filter(|relative| has_stem(relative))
            .collect();
        shown.sort_unstable();
        if let Some(best) = shown.into_iter().next() {
            return Some(best);
        }
        let mut walked: Vec<String> = self
            .files()?
            .iter()
            .filter(|(relative, _)| has_stem(relative))
            .map(|(relative, _)| relative.clone())
            .collect();
        walked.sort();
        walked.into_iter().next()
    }

    /// `path` relative to the root it is under.
    pub(super) fn relative(&self, path: &str) -> String {
        self.roots
            .iter()
            .find_map(|root| Path::new(path).strip_prefix(root).ok())
            .map_or_else(|| path.to_string(), slash_spelled)
    }
}

/// What the walk of the workspace found.
enum Walked {
    NotYet,
    /// It failed, or stopped at its cap ([`MAX_WALK`]).
    Unfinished,
    /// The files found, and whether every entry could be read.
    Files(Vec<(String, String)>, bool),
}

/// Every file under `roots`, relative and absolute, going through at most
/// `max` entries: [`Walked::Unfinished`] when a root could not be walked or
/// the cap was reached. An entry that cannot be read is passed over, and the
/// walk then says it is not complete. `filtered` keeps the standard filters
/// (ignore files, hidden names); without them the [`UNWALKED`] folders are
/// still left out.
fn walk(roots: &[PathBuf], filtered: bool, max: usize) -> Walked {
    let options = if filtered {
        WalkOptions {
            max_entries: Some(max),
            ..WalkOptions::default()
        }
    } else {
        WalkOptions {
            max_entries: Some(max),
            standard_filters: false,
            include_hidden: true,
            skip_names: UNWALKED.iter().map(ToString::to_string).collect(),
            ..WalkOptions::default()
        }
    };
    let mut files = Vec::new();
    let mut entries = 0;
    let mut complete = true;
    for root in roots {
        let Ok(walker) = workspace_fs::walk_nofollow(root, &options) else {
            return Walked::Unfinished;
        };
        for entry in walker {
            entries += 1;
            let Ok(entry) = entry else {
                complete = false;
                continue;
            };
            if entry.kind == WalkEntryKind::File {
                files.push((slash_spelled(&entry.relative), slash_spelled(&entry.path)));
            }
        }
        if entries >= max {
            return Walked::Unfinished;
        }
    }
    Walked::Files(files, complete)
}

/// The lines of the file at `path`, if it can be read.
pub(super) fn file_lines(path: &str) -> Option<Vec<String>> {
    let path = Path::new(path);
    let metadata = workspace_fs::metadata_nofollow(path, "read cited file").ok()?;
    if !metadata.is_file() || metadata.len() > MAX_CITED_BYTES {
        return None;
    }
    let text = workspace_fs::read_to_string_nofollow(path, "read cited file").ok()?;
    Some(text.lines().map(str::to_string).collect())
}

/// The calls a sentence quotes in backticks: `unwrap()`, `Foo::bar(`,
/// `pattern.is_match(tool)`. Each is the name called last in it (`unwrap`
/// for `ProviderName::new(...).unwrap()`).
pub(super) fn quoted_calls(sentence: &str) -> Vec<(String, String)> {
    sentence
        .split('`')
        .skip(1)
        .step_by(2)
        .filter(|span| span.len() <= 80 && citations(span).is_empty())
        .filter_map(|span| {
            let name = span
                .match_indices('(')
                .filter_map(|(at, _)| {
                    let before = &span[..at];
                    let start = before
                        .rfind(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
                        .map_or(0, |boundary| boundary + 1);
                    let name = &before[start..];
                    (name.chars().count() >= 3 && name.starts_with(|ch: char| !ch.is_ascii_digit()))
                        .then_some(name)
                })
                .next_back()?;
            Some((span.to_string(), name.to_string()))
        })
        .collect()
}

/// Whether `line` calls `name`: `name(` with no letter, digit or `_` before
/// it.
pub(super) fn calls(line: &str, name: &str) -> bool {
    line.match_indices(name).any(|(at, _)| {
        line[at + name.len()..].starts_with('(')
            && !line[..at]
                .chars()
                .next_back()
                .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
    })
}

/// The lines a quote is looked for on: each range no wider than
/// [`MAX_QUOTED_RANGE`], widened by [`QUOTE_WINDOW`], within `1..=total`.
pub(super) fn quote_windows(ranges: &[(usize, usize)], total: usize) -> Vec<(usize, usize)> {
    ranges
        .iter()
        .filter(|(from, to)| to - from <= MAX_QUOTED_RANGE)
        .map(|&(from, to)| {
            (
                from.saturating_sub(QUOTE_WINDOW).max(1),
                (to + QUOTE_WINDOW).min(total),
            )
        })
        .filter(|(from, to)| from <= to)
        .collect()
}

/// The line numbers a sentence names in words: "at line 87", "lines 12-14".
pub(super) fn named_lines(sentence: &str) -> Vec<(usize, usize)> {
    let mut found = Vec::new();
    for marker in ["line ", "lines "] {
        let mut at = 0;
        while let Some(offset) = sentence[at..].find(marker) {
            let start = at + offset + marker.len();
            at = start;
            let boundary = sentence[..at - marker.len()]
                .chars()
                .next_back()
                .is_none_or(|ch| !ch.is_alphanumeric());
            if let (true, Some((range, _))) = (boundary, range_at(sentence, start)) {
                found.push(range);
            }
        }
    }
    found
}

/// Whether line `line` (from 1) of the file at `path`, whose lines are
/// `lines`, is test code: a test file by its path, or, in Rust, a line at or
/// after the file's first `#[cfg(test)]`.
pub(super) fn is_test_line(path: &str, lines: &[String], line: usize) -> bool {
    if is_test_path(path) {
        return true;
    }
    Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("rs"))
        && lines
            .iter()
            .position(|text| text.trim_start().starts_with("#[cfg(test)]"))
            .is_some_and(|first| line > first)
}

/// Whether `sentence` (lowercase) calls what it cites code outside tests.
pub(super) fn claims_non_test(sentence: &str) -> bool {
    ["non-test", "non test", "nontest", "production code"]
        .iter()
        .any(|phrase| sentence.contains(phrase))
}

#[cfg(test)]
mod tests;
