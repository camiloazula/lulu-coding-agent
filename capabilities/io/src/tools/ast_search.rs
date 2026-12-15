//! The `ast_search` tool implementation. Structural code search with an
//! ast-grep pattern, over [`crate::search`]. The schema and wiring live with
//! the `#[tool] ast_search` method in the `capability-code` crate's
//! `capability.rs`, which reaches this through `CodeIntelligence`.

use std::collections::HashMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tool_macro::ToolResult;

use crate::response::ToolResponse;
use crate::search::{search, Query, SearchOptions, SearchOutcome};
use crate::tools::result_paths::ResultPaths;
use crate::tools::worktrees::not_searched;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
#[schemars(
    description = "Why an `ast_search` came back with zero hits. An `ast_search` zero is the\n\
                   single most-misread result (the model treats it as \"X does not exist\"), so\n\
                   the caveat is TYPED rather than a sentence: the variant distinguishes the\n\
                   two very different causes, and the model can branch on it."
)]
pub enum AstZeroReason {
    #[schemars(
        description = "No files of the requested language were scanned at all — wrong\n\
                       language, wrong path, or gitignored. NOT absence of the symbol."
    )]
    NoFilesScanned,
    #[schemars(description = "Files were scanned but none matched. `ast_search` is\n\
                       shape/visibility-strict and silently misses pub/async/generic/method\n\
                       forms; this is NOT proof of absence — confirm with `text_search`.")]
    NoStructuralMatch,
}

/// Typed payload for the `ast_search` tool. Replaces the former ad-hoc JSON;
/// the zero-hit caveat is the structured `AstZeroReason` plus the echoed
/// inputs (language, resolved root) the model needs to act on it.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "Typed payload for the `ast_search` tool. Replaces the former ad-hoc JSON;\n\
                   the zero-hit caveat is the structured `AstZeroReason` plus the echoed\n\
                   inputs (language, resolved root) the model needs to act on it."
)]
pub struct AstSearchData {
    #[field(
        description = "The matches, up to the limit, one a line: `file:line: code`, or \
                       `file:line-end: code` for a match over several lines, its code on one line \
                       with runs of whitespace as one space and cut at 256 characters; `[test]` \
                       follows the line when the match sits in test code, as in \
                       `file:line [test]: code`. The file is written as the path `read` takes: \
                       relative to the primary workspace root when the file is under it, \
                       absolute otherwise."
    )]
    pub hits: String,
    #[field(description = "Number of hits in `hits`.")]
    pub count: usize,
    #[field(
        description = "`true` when the search stopped at its hit limit, so `count` is a floor and more matches may exist; the envelope's `code` is `truncated` then, and its `next` says whether to raise `limit` or narrow `path`. Always present, because a completeness check (grounding's count claim) needs to know whether `count` is the total."
    )]
    pub truncated: bool,
    #[field(description = "Number of files searched.")]
    pub files_scanned: usize,
    #[field(
        description = "The language searched and the resolved root — echoed so a zero-hit\n\
                       result carries the inputs that actually decided it."
    )]
    pub language: String,
    #[field(description = "The directory searched, after path resolution.")]
    pub scanned_root: String,
    #[field(
        description = "Present only when the search ran in more than one folder of the project \
                       (no `path`, and the project has folders besides the workspace root): \
                       each folder with the number of hits kept from it, as `folder: N`, the \
                       workspace root first. A folder after a full limit was not searched."
    )]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    #[field(description = "Present only when `count == 0` — the structured zero-hit caveat.")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zero_result_reason: Option<AstZeroReason>,
    #[field(
        description = "Present only when `count == 0` and the folder searched holds other \
                       checkouts of this repository (git worktrees), which a search never goes \
                       into: they were not searched, so the zero says nothing of them. Names \
                       them; set `path` to one to search it."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktrees_not_searched: Option<String>,
}

/// Ceiling on the model-chosen `limit`; see `text_search::MAX_HITS`. The
/// constant is `capabilities-core`'s, since the tool's schema states it too.
pub(crate) const MAX_HITS: usize = capabilities_core::AST_SEARCH_MAX_LIMIT;
const DEFAULT_HITS: usize = capabilities_core::AST_SEARCH_DEFAULT_LIMIT;

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn run_ast_search(
    workspace: &[std::path::PathBuf],
    pattern: &str,
    language_str: &str,
    path_arg: Option<&str>,
    limit: Option<usize>,
) -> ToolResponse<AstSearchData> {
    let Some(language) = crate::search::parse_language(language_str) else {
        return ToolResponse::error(
            "unknown language",
            crate::search::unknown_language_message(language_str),
        );
    };
    let query = match Query::new(language, pattern) {
        Ok(q) => q,
        Err(e) => return ToolResponse::error("invalid pattern", format!("invalid pattern: {e}")),
    };
    // Reject a pattern that compiles to a single bare terminal — a lone
    // keyword/identifier like `unsafe`, `return`, or `foo`. ast-grep happily
    // compiles it, but it can only match that exact leaf token, never the
    // statement/block the model meant (`unsafe { $$$ }`). Gate on the leaf
    // *shape*, not on metavar count: `unsafe { $$$ }`, `todo!()`, and
    // `.unwrap()` all compile to Internal nodes and must pass through.
    if let ast_grep_core::matcher::PatternNode::Terminal { .. } = query.inner.node {
        return ToolResponse::error(
            "bare keyword pattern",
            "pattern is a bare keyword/identifier and can only match that exact token, not the \
             statement or block you mean. Add structure, e.g. `unsafe { $$$ }` instead of \
             `unsafe`, or use text_search for the literal symbol.",
        );
    }
    // With no `path`, every folder of the project, the workspace root first.
    let roots = match crate::tools::search_roots(workspace, path_arg) {
        Ok(r) => r,
        Err(e) => return ToolResponse::error("ast_search path error", e),
    };
    // The schema's range is 1 to `MAX_HITS`; a `limit` of 0 would return
    // nothing from a search that has matches.
    let limit = limit.unwrap_or(DEFAULT_HITS).clamp(1, MAX_HITS);
    // A folder after the first searches with what is left of the limit, and
    // none is searched once it is spent.
    let mut searched: Vec<(ResultPaths, SearchOutcome)> = Vec::new();
    for root in &roots {
        let kept: usize = searched.iter().map(|(_, found)| found.hits.len()).sum();
        if kept >= limit {
            break;
        }
        let options = SearchOptions {
            text_budget: 256,
            limit: Some(limit - kept),
            ..SearchOptions::default()
        };
        searched.push((
            ResultPaths::new(workspace, root),
            search(&query, root, &options),
        ));
    }
    // The folders the limit was spent before: they are said, not left out.
    let unsearched: Vec<String> = roots[searched.len()..]
        .iter()
        .map(|root| root.to_string_lossy().into_owned())
        .collect();
    let mut response =
        format_hits_folders(&searched, &unsearched, language_str, limit, roots.len());
    if let Some(data) = response.data.as_mut().filter(|data| data.count == 0) {
        let named: Vec<String> = roots
            .iter()
            .filter_map(|root| not_searched(root, workspace))
            .collect();
        data.worktrees_not_searched = (!named.is_empty()).then(|| named.join(" "));
    }
    response
}

/// [`format_hits_json`] of one folder's search, or of the project's: the hits
/// of each folder in turn, the folders listed with their hits when there are
/// several, and a capped result's `next` naming them. `asked` is how many
/// folders the call meant to search; `searched` holds those it got to.
fn format_hits_folders(
    searched: &[(ResultPaths, SearchOutcome)],
    unsearched: &[String],
    language: &str,
    limit: usize,
    asked: usize,
) -> ToolResponse<AstSearchData> {
    let [(paths, outcome)] = searched else {
        return format_hits_across(searched, unsearched, language, limit);
    };
    if asked == 1 {
        return format_hits_json(outcome, paths, language, limit);
    }
    // A project of several folders whose first filled the limit: say so as
    // for several.
    format_hits_across(searched, unsearched, language, limit)
}

fn format_hits_across(
    searched: &[(ResultPaths, SearchOutcome)],
    unsearched: &[String],
    language: &str,
    limit: usize,
) -> ToolResponse<AstSearchData> {
    let mut cfg_test_cache: HashMap<String, Option<usize>> = HashMap::new();
    let mut hits: Vec<String> = Vec::new();
    let mut folders: Vec<String> = Vec::new();
    for (paths, outcome) in searched {
        let found = hit_lines(outcome, paths, &mut cfg_test_cache);
        folders.push(format!(
            "{}: {}",
            paths.root().to_string_lossy(),
            found.len()
        ));
        hits.extend(found);
    }
    // A folder the limit was spent before is listed as such: a zero or a
    // short count in it would otherwise read as a search that found nothing.
    folders.extend(
        unsearched
            .iter()
            .map(|folder| format!("{folder}: not searched")),
    );
    let files_scanned: usize = searched
        .iter()
        .map(|(_, outcome)| outcome.files_scanned)
        .sum();
    let zero_result_reason = hits.is_empty().then_some(if files_scanned == 0 {
        AstZeroReason::NoFilesScanned
    } else {
        AstZeroReason::NoStructuralMatch
    });
    let count = hits.len();
    let truncated = count >= limit;
    let summary = if truncated {
        format!(
            "{count} hit(s) across {files_scanned} file(s) in {} folders, stopped at the hit limit",
            searched.len()
        )
    } else {
        format!(
            "{count} hit(s) across {files_scanned} file(s) in {} folders",
            searched.len()
        )
    };
    let data = AstSearchData {
        hits: hits.join("\n"),
        count,
        truncated,
        files_scanned,
        language: language.to_string(),
        scanned_root: searched[0].0.root().to_string_lossy().into_owned(),
        folders,
        zero_result_reason,
        worktrees_not_searched: None,
    };
    if truncated {
        let places: Vec<String> = searched
            .iter()
            .filter(|(_, outcome)| !outcome.hits.is_empty())
            .map(|(paths, _)| format!("`{}`", paths.root().to_string_lossy()))
            .collect();
        let mut next = format!(
            "{} The hits are in these folders, each a `path` to search by itself: {}.",
            capped_next(limit),
            places.join(", ")
        );
        if !unsearched.is_empty() {
            let skipped: Vec<String> = unsearched
                .iter()
                .map(|folder| format!("`{folder}`"))
                .collect();
            next.push_str(" Not searched at all, the limit was spent before them: ");
            next.push_str(&skipped.join(", "));
            next.push('.');
        }
        ToolResponse::truncated(summary, data, next)
    } else {
        ToolResponse::ok(summary, data)
    }
}

/// What a search that stopped at `limit` hits says to do next: a larger
/// `limit` while there is one to ask for, and at the ceiling a narrower
/// search, the only thing left.
fn capped_next(limit: usize) -> String {
    if limit < MAX_HITS {
        format!(
            "The search stopped at its limit of {limit} hits, so more may exist. Call \
             `ast_search` again with `limit` {MAX_HITS}, or with `path` set to one directory."
        )
    } else {
        format!(
            "The search stopped at {MAX_HITS} hits, the most it returns, so more may exist. Call \
             `ast_search` again with `path` set to one directory, or with a `pattern` that \
             matches less."
        )
    }
}

/// The lines of `outcome`'s hits, each as the result writes it.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn hit_lines(
    outcome: &SearchOutcome,
    paths: &ResultPaths,
    cfg_test_cache: &mut HashMap<String, Option<usize>>,
) -> Vec<String> {
    outcome
        .hits
        .iter()
        .map(|h| {
            let lines = if h.end_line > h.line {
                format!("{}-{}", h.line, h.end_line)
            } else {
                h.line.to_string()
            };
            // Inline the test/production fact so the model needn't infer it.
            // The file is opened from where the engine found it.
            let marker = if paths.is_test_context(&h.file, h.line, cfg_test_cache) {
                " [test]"
            } else {
                ""
            };
            let code = h.text.split_whitespace().collect::<Vec<_>>().join(" ");
            format!("{}:{lines}{marker}: {code}", paths.name(&h.file))
        })
        .collect()
}

/// Every file the result names is written as the path the file tools take
/// ([`ResultPaths`]).
fn format_hits_json(
    outcome: &SearchOutcome,
    paths: &ResultPaths,
    language: &str,
    limit: usize,
) -> ToolResponse<AstSearchData> {
    // Cache the first-`#[cfg(test)]` line per file so a file is read at most
    // once across all its hits (rule 3 of the shared test-context check).
    let mut cfg_test_cache: HashMap<String, Option<usize>> = HashMap::new();
    let hits = hit_lines(outcome, paths, &mut cfg_test_cache);

    // Zero structural hits is the single most-misread ast_search result: the
    // model treats it as "X does not exist". Carry the cause as a TYPED variant
    // (not prose) so the model can branch on it; the echoed language/root below
    // give it the inputs that actually decided the outcome.
    let zero_result_reason = hits.is_empty().then_some(if outcome.files_scanned == 0 {
        AstZeroReason::NoFilesScanned
    } else {
        AstZeroReason::NoStructuralMatch
    });

    let count = hits.len();
    // The same rule as `text_search`: a search that filled its limit may have
    // stopped early, so its count is only a floor.
    let truncated = count >= limit;
    let summary = if truncated {
        format!(
            "{count} hit(s) across {} file(s), stopped at the hit limit",
            outcome.files_scanned
        )
    } else {
        format!("{count} hit(s) across {} file(s)", outcome.files_scanned)
    };
    let data = AstSearchData {
        hits: hits.join("\n"),
        count,
        truncated,
        files_scanned: outcome.files_scanned,
        language: language.to_string(),
        scanned_root: paths.root().to_string_lossy().into_owned(),
        folders: Vec::new(),
        zero_result_reason,
        worktrees_not_searched: None,
    };
    if truncated {
        ToolResponse::truncated(summary, data, capped_next(limit))
    } else {
        ToolResponse::ok(summary, data)
    }
}

#[cfg(test)]
mod tests;
