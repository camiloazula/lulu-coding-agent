//! Plain-text / regex content search across a workspace, powered by
//! ripgrep's own engine used as libraries (not the `rg` binary):
//!
//! - [`grep_searcher`] drives the per-file scan, line numbering, and
//!   before/after context bookkeeping.
//! - [`grep_regex`] compiles the matcher (a literal is just an escaped
//!   regex, so the same engine handles both modes).
//! - the [`ignore`] walker yields the gitignore-respecting file tree.
//!
//! Unlike the structural `search` (the ast-grep path), which matches code
//! *structure* for one language, this answers the "does this string/regex
//! appear anywhere, and where" question across any text file — the reliable
//! way to count references to a symbol. Binary and oversized files are
//! skipped so a single blob can't stall or flood the search.

use std::io;
use std::path::Path;

use capabilities_core::workspace_fs::{walk_nofollow, WalkEntryKind, WalkOptions, WorkspaceWalk};
use grep_regex::RegexMatcherBuilder;
use grep_searcher::{
    BinaryDetection, Searcher, SearcherBuilder, Sink, SinkContext, SinkContextKind, SinkMatch,
};
use thiserror::Error;

#[derive(Debug, Error)]
pub(crate) enum TextSearchError {
    #[error("invalid regex: {0}")]
    Regex(String),
    #[error("invalid glob: {0}")]
    Glob(String),
}

/// A single context line attached to a match (one of the `-A`/`-B`
/// surrounding lines ripgrep can emit when `context > 0`).
#[derive(Debug, Clone)]
pub(crate) struct ContextLine {
    /// 1-based line number in the file.
    pub(crate) line: usize,
    /// The line text, trimmed of trailing whitespace and truncated.
    pub(crate) text: String,
}

#[derive(Debug, Clone)]
pub(crate) struct TextSearchHit {
    /// File path relative to the search root. A result does not show it as it
    /// is: `tools::result_paths` writes it as the path the file tools take.
    pub(crate) file: String,
    /// 1-based line number of the match.
    pub(crate) line: usize,
    /// The matched line, trimmed of trailing whitespace and truncated to
    /// a sane width so one long minified line can't flood the result.
    pub(crate) text: String,
    /// Up to `context` lines immediately before the match. Empty unless
    /// `context > 0`.
    pub(crate) before: Vec<ContextLine>,
    /// Up to `context` lines immediately after the match. Empty unless
    /// `context > 0`.
    pub(crate) after: Vec<ContextLine>,
}

/// Result of a [`text_search`] run: the hits plus how many files were actually
/// handed to the search engine. `files_scanned` counts files that survived the
/// walker's gitignore/glob filters, the file-type check, and the size cap — i.e.
/// files the searcher opened and scanned (a NUL-byte/binary file stops early
/// inside the engine but is still counted as visited). A zero here means the
/// glob/path narrowed the tree down to nothing, which is the distinction the
/// zero-hit diagnostic needs.
///
/// The walk does not stop at the hit limit: past it the search keeps counting
/// and keeps no line, so a capped result knows how many lines matched in all
/// and in which files (`matches`, `by_file`), which is what its remedy names.
/// That costs a capped search the full walk a search with no hit already
/// makes.
#[derive(Debug, Clone, Default)]
pub(crate) struct TextSearchOutcome {
    pub(crate) hits: Vec<TextSearchHit>,
    pub(crate) files_scanned: usize,
    /// Every matching line in the files scanned, kept in `hits` or not.
    pub(crate) matches: usize,
    /// The matching lines of each file that has any, in walk order.
    pub(crate) by_file: Vec<(String, usize)>,
}

#[derive(Debug, Clone)]
pub(crate) struct TextSearchOptions {
    /// Treat the pattern as a regular expression. When false the pattern
    /// is matched literally (the engine searches `regex::escape(pattern)`).
    pub(crate) regex: bool,
    /// Case-insensitive matching.
    pub(crate) case_insensitive: bool,
    /// Match only on word boundaries (`\bpattern\b`) — kills `id` matching
    /// inside `width`.
    pub(crate) whole_word: bool,
    /// Number of lines of context to capture before *and* after each match
    /// (ripgrep's `-C`). `0` = matched line only.
    pub(crate) context: usize,
    /// gitignore-style globs that, when non-empty, restrict the search to
    /// matching files (e.g. `["*.rs"]`).
    pub(crate) include_globs: Vec<String>,
    /// gitignore-style globs whose matching files are excluded from the
    /// search (e.g. `["tests/**"]`).
    pub(crate) exclude_globs: Vec<String>,
    /// Max number of hits to return. `None` = unlimited.
    pub(crate) limit: Option<usize>,
    /// Files larger than this (bytes) are skipped — keeps a huge file from
    /// stalling the search.
    pub(crate) max_file_bytes: u64,
    /// Per-line text budget so a minified line can't flood a hit.
    pub(crate) line_budget: usize,
}

impl Default for TextSearchOptions {
    fn default() -> Self {
        Self {
            regex: false,
            case_insensitive: false,
            whole_word: false,
            context: 0,
            include_globs: Vec::new(),
            exclude_globs: Vec::new(),
            limit: Some(200),
            max_file_bytes: 1024 * 1024,
            line_budget: 300,
        }
    }
}

/// Search every text file under `root` for `pattern`, using ripgrep's
/// engine. `root` may be a directory (walked) or a single file.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn text_search(
    pattern: &str,
    root: &Path,
    options: &TextSearchOptions,
) -> Result<TextSearchOutcome, TextSearchError> {
    // A literal is just an escaped regex — one engine, two modes.
    let needle = if options.regex {
        pattern.to_string()
    } else {
        regex::escape(pattern)
    };
    let matcher = RegexMatcherBuilder::new()
        .case_insensitive(options.case_insensitive)
        .word(options.whole_word)
        .build(&needle)
        .map_err(|e| TextSearchError::Regex(e.to_string()))?;

    let mut searcher = SearcherBuilder::new()
        .line_number(true)
        .before_context(options.context)
        .after_context(options.context)
        // Treat any NUL byte as "binary, stop" — matches the old behaviour
        // of skipping files that aren't valid UTF-8 text.
        .binary_detection(BinaryDetection::quit(b'\x00'))
        .build();

    let strip_base = super::searcher::strip_base(root);
    let limit = options.limit.unwrap_or(usize::MAX);
    let mut hits: Vec<TextSearchHit> = Vec::new();
    let mut files_scanned = 0;
    let mut matches = 0;
    let mut by_file: Vec<(String, usize)> = Vec::new();

    for entry in build_walker(root, options)? {
        // Skip a per-entry walk error rather than aborting the scan.
        let Ok(entry) = entry else { continue };
        if entry.kind != WalkEntryKind::File {
            continue;
        }
        let path = &entry.path;
        if entry.len > options.max_file_bytes {
            continue;
        }
        let mut collector = Collector {
            file: super::searcher::rel_path(path, strip_base),
            hits: Vec::new(),
            pending_before: Vec::new(),
            line_budget: options.line_budget,
            // What is left of the global limit: past it the file's matching
            // lines are counted and not kept.
            limit: limit.saturating_sub(hits.len()),
            matched: 0,
        };
        // Skip a file the searcher can't read rather than aborting the scan.
        let Ok(file) =
            capabilities_core::workspace_fs::open_nofollow(path, true, false, false, false)
        else {
            continue;
        };
        if searcher
            .search_reader(&matcher, file, &mut collector)
            .is_err()
        {
            continue;
        }
        // Counted only once the searcher accepted the file — past every filter
        // above and the I/O open.
        files_scanned += 1;
        if collector.matched > 0 {
            matches += collector.matched;
            by_file.push((collector.file.clone(), collector.matched));
        }
        hits.append(&mut collector.hits);
    }
    Ok(TextSearchOutcome {
        hits,
        files_scanned,
        matches,
        by_file,
    })
}

/// Build the gitignore-respecting walker, applying include/exclude globs as
/// ripgrep-style overrides when present.
fn build_walker(
    root: &Path,
    options: &TextSearchOptions,
) -> Result<WorkspaceWalk, TextSearchError> {
    walk_nofollow(
        root,
        &WalkOptions {
            include_globs: options.include_globs.clone(),
            exclude_globs: options.exclude_globs.clone(),
            ..WalkOptions::default()
        },
    )
    .map_err(|error| TextSearchError::Glob(error.to_string()))
}

/// Accumulates ripgrep's per-file `Sink` callbacks into [`TextSearchHit`]s.
/// `grep-searcher` tells us, per context line, whether it is Before or After
/// a match via [`SinkContextKind`], so reconstructing each hit's context is
/// just routing: buffer Before lines until the next match claims them, and
/// hang After lines off the most recent match.
struct Collector {
    file: String,
    hits: Vec<TextSearchHit>,
    pending_before: Vec<ContextLine>,
    line_budget: usize,
    /// The most hits this file may add.
    limit: usize,
    /// Every matching line of the file, kept or not.
    matched: usize,
}

impl Sink for Collector {
    type Error = io::Error;

    fn matched(&mut self, _searcher: &Searcher, mat: &SinkMatch<'_>) -> Result<bool, io::Error> {
        self.matched += 1;
        if self.hits.len() >= self.limit {
            // Past the limit a match is counted and nothing of it is kept.
            self.pending_before.clear();
            return Ok(true);
        }
        let raw = String::from_utf8_lossy(mat.bytes());
        self.hits.push(TextSearchHit {
            file: self.file.clone(),
            line: mat.line_number().map_or(0, |n| n as usize),
            text: truncate(raw.trim_end(), self.line_budget),
            before: std::mem::take(&mut self.pending_before),
            after: Vec::new(),
        });
        Ok(true)
    }

    fn context(&mut self, _searcher: &Searcher, ctx: &SinkContext<'_>) -> Result<bool, io::Error> {
        // After a match that was only counted, the lines around it belong to
        // no kept hit.
        if self.matched > self.hits.len() {
            return Ok(true);
        }
        let raw = String::from_utf8_lossy(ctx.bytes());
        let line = ContextLine {
            line: ctx.line_number().map_or(0, |n| n as usize),
            text: truncate(raw.trim_end(), self.line_budget),
        };
        match ctx.kind() {
            SinkContextKind::Before => self.pending_before.push(line),
            SinkContextKind::After => {
                if let Some(hit) = self.hits.last_mut() {
                    hit.after.push(line);
                }
            }
            _ => {}
        }
        Ok(true)
    }

    fn context_break(&mut self, _searcher: &Searcher) -> Result<bool, io::Error> {
        // A gap between context windows — drop any unclaimed Before lines.
        self.pending_before.clear();
        Ok(true)
    }
}

fn truncate(line: &str, budget: usize) -> String {
    if line.chars().count() <= budget {
        line.to_string()
    } else {
        let kept: String = line.chars().take(budget).collect();
        format!("{kept}…")
    }
}

#[cfg(test)]
mod tests;
