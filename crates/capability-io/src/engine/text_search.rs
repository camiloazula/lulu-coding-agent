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

use grep_regex::RegexMatcherBuilder;
use grep_searcher::{
    BinaryDetection, Searcher, SearcherBuilder, Sink, SinkContext, SinkContextKind, SinkMatch,
};
use ignore::overrides::OverrideBuilder;
use ignore::{Walk, WalkBuilder};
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
    /// File path relative to the search root.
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
#[derive(Debug, Clone)]
pub(crate) struct TextSearchOutcome {
    pub(crate) hits: Vec<TextSearchHit>,
    pub(crate) files_scanned: usize,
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
pub(crate) fn text_search(
    pattern: &str,
    root: &Path,
    opts: &TextSearchOptions,
) -> Result<TextSearchOutcome, TextSearchError> {
    // A literal is just an escaped regex — one engine, two modes.
    let needle = if opts.regex {
        pattern.to_string()
    } else {
        regex::escape(pattern)
    };
    let matcher = RegexMatcherBuilder::new()
        .case_insensitive(opts.case_insensitive)
        .word(opts.whole_word)
        .build(&needle)
        .map_err(|e| TextSearchError::Regex(e.to_string()))?;

    let mut searcher = SearcherBuilder::new()
        .line_number(true)
        .before_context(opts.context)
        .after_context(opts.context)
        // Treat any NUL byte as "binary, stop" — matches the old behaviour
        // of skipping files that aren't valid UTF-8 text.
        .binary_detection(BinaryDetection::quit(b'\x00'))
        .build();

    let strip_base = super::searcher::strip_base(root);
    let limit = opts.limit.unwrap_or(usize::MAX);
    let mut hits: Vec<TextSearchHit> = Vec::new();
    let mut files_scanned = 0;

    for entry in build_walker(root, opts)? {
        if hits.len() >= limit {
            break;
        }
        // Skip a per-entry walk error rather than aborting the scan.
        let Ok(entry) = entry else { continue };
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let path = entry.path();
        if entry
            .metadata()
            .is_ok_and(|m| m.len() > opts.max_file_bytes)
        {
            continue;
        }
        let mut collector = Collector {
            file: super::searcher::rel_path(path, strip_base),
            hits: Vec::new(),
            pending_before: Vec::new(),
            line_budget: opts.line_budget,
            // Per-file cap so the global limit is respected without
            // searching files we'll only discard.
            limit: limit - hits.len(),
        };
        // Skip a file the searcher can't read rather than aborting the scan.
        if searcher
            .search_path(&matcher, path, &mut collector)
            .is_err()
        {
            continue;
        }
        // Counted only once the searcher accepted the file — past every filter
        // above and the I/O open.
        files_scanned += 1;
        hits.append(&mut collector.hits);
    }
    if hits.len() > limit {
        hits.truncate(limit);
    }
    Ok(TextSearchOutcome {
        hits,
        files_scanned,
    })
}

/// Build the gitignore-respecting walker, applying include/exclude globs as
/// ripgrep-style overrides when present.
fn build_walker(root: &Path, opts: &TextSearchOptions) -> Result<Walk, TextSearchError> {
    let mut builder = WalkBuilder::new(root);
    builder.follow_links(false);

    if !opts.include_globs.is_empty() || !opts.exclude_globs.is_empty() {
        let mut overrides = OverrideBuilder::new(root);
        // A bare glob is a whitelist: once any is present, only matching
        // files are searched. A `!`-prefixed glob is an exclude.
        for glob in &opts.include_globs {
            overrides
                .add(glob)
                .map_err(|e| TextSearchError::Glob(e.to_string()))?;
        }
        for glob in &opts.exclude_globs {
            overrides
                .add(&format!("!{glob}"))
                .map_err(|e| TextSearchError::Glob(e.to_string()))?;
        }
        let overrides = overrides
            .build()
            .map_err(|e| TextSearchError::Glob(e.to_string()))?;
        builder.overrides(overrides);
    }

    Ok(builder.build())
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
    limit: usize,
}

impl Sink for Collector {
    type Error = io::Error;

    fn matched(&mut self, _searcher: &Searcher, mat: &SinkMatch<'_>) -> Result<bool, io::Error> {
        if self.hits.len() >= self.limit {
            return Ok(false);
        }
        let raw = String::from_utf8_lossy(mat.bytes());
        self.hits.push(TextSearchHit {
            file: self.file.clone(),
            line: mat.line_number().map_or(0, |n| n as usize),
            text: truncate(raw.trim_end(), self.line_budget),
            before: std::mem::take(&mut self.pending_before),
            after: Vec::new(),
        });
        // Keep going only while we have budget left in this file.
        Ok(self.hits.len() < self.limit)
    }

    fn context(&mut self, _searcher: &Searcher, ctx: &SinkContext<'_>) -> Result<bool, io::Error> {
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
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::tempdir;

    fn write(dir: &Path, name: &str, body: &str) {
        let path = dir.join(name);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).unwrap();
        }
        std::fs::File::create(&path)
            .unwrap()
            .write_all(body.as_bytes())
            .unwrap();
    }

    #[test]
    fn literal_match_counts_all_occurrences() {
        let tmp = tempdir().unwrap();
        write(
            tmp.path(),
            "src/a.rs",
            "fn parse_window() {}\nlet x = parse_window();\n// parse_window again\n",
        );
        let out = text_search("parse_window", tmp.path(), &TextSearchOptions::default()).unwrap();
        assert_eq!(out.hits.len(), 3, "got {:?}", out.hits);
        assert_eq!(out.hits[0].line, 1);
        assert_eq!(out.files_scanned, 1, "the one text file was scanned");
    }

    #[test]
    fn literal_does_not_treat_pattern_as_regex() {
        let tmp = tempdir().unwrap();
        write(tmp.path(), "a.txt", "a.b\naxb\n");
        // In literal mode `a.b` matches only the literal "a.b", not "axb".
        let hits = text_search("a.b", tmp.path(), &TextSearchOptions::default())
            .unwrap()
            .hits;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line, 1);
    }

    #[test]
    fn single_file_root_reports_filename() {
        let tmp = tempdir().unwrap();
        write(tmp.path(), "only.rs", "needle here\n");
        let file = tmp.path().join("only.rs");
        let hits = text_search("needle", &file, &TextSearchOptions::default())
            .unwrap()
            .hits;
        assert_eq!(hits.len(), 1);
        assert_eq!(
            hits[0].file, "only.rs",
            "single-file root must keep the name"
        );
    }

    #[test]
    fn case_insensitive_literal() {
        let tmp = tempdir().unwrap();
        write(tmp.path(), "a.txt", "Hello World\n");
        let opts = TextSearchOptions {
            case_insensitive: true,
            ..TextSearchOptions::default()
        };
        assert_eq!(
            text_search("hello", tmp.path(), &opts).unwrap().hits.len(),
            1
        );
        assert_eq!(
            text_search("hello", tmp.path(), &TextSearchOptions::default())
                .unwrap()
                .hits
                .len(),
            0
        );
    }

    #[test]
    fn regex_mode() {
        let tmp = tempdir().unwrap();
        write(tmp.path(), "a.rs", "fn foo() {}\nfn bar() {}\n");
        let opts = TextSearchOptions {
            regex: true,
            ..TextSearchOptions::default()
        };
        assert_eq!(
            text_search(r"fn \w+\(\)", tmp.path(), &opts)
                .unwrap()
                .hits
                .len(),
            2
        );
    }

    #[test]
    fn invalid_regex_errors() {
        let tmp = tempdir().unwrap();
        let opts = TextSearchOptions {
            regex: true,
            ..TextSearchOptions::default()
        };
        assert!(text_search("(unclosed", tmp.path(), &opts).is_err());
    }

    #[test]
    fn whole_word_excludes_substring_matches() {
        let tmp = tempdir().unwrap();
        write(tmp.path(), "a.rs", "let id = 1;\nlet width = 2;\n");
        let opts = TextSearchOptions {
            whole_word: true,
            ..TextSearchOptions::default()
        };
        // `id` as a whole word hits line 1 only, not `width`.
        let hits = text_search("id", tmp.path(), &opts).unwrap().hits;
        assert_eq!(hits.len(), 1, "got {hits:?}");
        assert_eq!(hits[0].line, 1);
        // Without whole_word the substring inside `width` matches too.
        assert_eq!(
            text_search("id", tmp.path(), &TextSearchOptions::default())
                .unwrap()
                .hits
                .len(),
            2
        );
    }

    #[test]
    fn context_captures_before_and_after() {
        let tmp = tempdir().unwrap();
        write(tmp.path(), "a.rs", "one\ntwo\nTARGET\nfour\nfive\n");
        let opts = TextSearchOptions {
            context: 1,
            ..TextSearchOptions::default()
        };
        let hits = text_search("TARGET", tmp.path(), &opts).unwrap().hits;
        assert_eq!(hits.len(), 1);
        let hit = &hits[0];
        assert_eq!(hit.line, 3);
        assert_eq!(hit.before.len(), 1);
        assert_eq!(hit.before[0].text, "two");
        assert_eq!(hit.before[0].line, 2);
        assert_eq!(hit.after.len(), 1);
        assert_eq!(hit.after[0].text, "four");
        assert_eq!(hit.after[0].line, 4);
    }

    #[test]
    fn include_glob_restricts_to_matching_files() {
        let tmp = tempdir().unwrap();
        write(tmp.path(), "a.rs", "needle\n");
        write(tmp.path(), "b.txt", "needle\n");
        let opts = TextSearchOptions {
            include_globs: vec!["*.rs".to_string()],
            ..TextSearchOptions::default()
        };
        let out = text_search("needle", tmp.path(), &opts).unwrap();
        assert_eq!(out.hits.len(), 1);
        assert_eq!(out.hits[0].file, "a.rs");
        // The glob narrowed the walk to the single .rs file.
        assert_eq!(out.files_scanned, 1, "only a.rs survived the include glob");
    }

    #[test]
    fn exclude_glob_drops_matching_files() {
        let tmp = tempdir().unwrap();
        write(tmp.path(), "a.rs", "needle\n");
        write(tmp.path(), "b.txt", "needle\n");
        let opts = TextSearchOptions {
            exclude_globs: vec!["*.txt".to_string()],
            ..TextSearchOptions::default()
        };
        let hits = text_search("needle", tmp.path(), &opts).unwrap().hits;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].file, "a.rs");
    }

    #[test]
    fn limit_caps_total_hits() {
        let tmp = tempdir().unwrap();
        write(tmp.path(), "a.rs", "x\nx\nx\nx\nx\n");
        let opts = TextSearchOptions {
            limit: Some(2),
            ..TextSearchOptions::default()
        };
        assert_eq!(text_search("x", tmp.path(), &opts).unwrap().hits.len(), 2);
    }

    #[test]
    fn skips_binary_files() {
        let tmp = tempdir().unwrap();
        // A NUL byte marks the file as binary; ripgrep stops searching it.
        write(tmp.path(), "blob.bin", "needle\0needle\n");
        write(tmp.path(), "text.txt", "needle\n");
        let hits = text_search("needle", tmp.path(), &TextSearchOptions::default())
            .unwrap()
            .hits;
        assert_eq!(hits.len(), 1, "got {hits:?}");
        assert_eq!(hits[0].file, "text.txt");
    }
}
