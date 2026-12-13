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
        let opts = SearchOptions {
            text_budget: 256,
            limit: Some(limit - kept),
            ..SearchOptions::default()
        };
        searched.push((
            ResultPaths::new(workspace, root),
            search(&query, root, &opts),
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
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;
    use serde_json::{json, Value};
    use std::path::{Path, PathBuf};

    /// The result paths of a search of `root`, in a workspace whose primary
    /// root is `primary` (neither has to exist).
    fn paths(primary: &Path, root: &Path) -> ResultPaths {
        ResultPaths::new(&[PathBuf::from(primary)], root)
    }

    fn workspace_dirs() -> Vec<PathBuf> {
        vec![Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crate parent")
            .parent()
            .expect("workspace parent")
            .to_path_buf()]
    }

    #[test]
    fn ast_search_unknown_language_returns_error() {
        let out = run_ast_search(&workspace_dirs(), "fn $X", "klingon", None, None).to_json();
        assert!(out.contains("error"));
        assert!(out.contains("klingon"));
    }

    /// The error names every language the tool takes, so the next call can be
    /// right, and fits the bytes an error keeps.
    #[test]
    fn the_unknown_language_error_lists_the_names_within_the_error_limit() {
        let response = run_ast_search(&workspace_dirs(), "fn $X", "klingon", None, None);
        let error = response.error.expect("an unknown language is an error");
        assert!(error.len() <= capabilities_core::MAX_ERROR_BYTES, "{error}");
        for name in capabilities_core::CODE_LANGUAGES {
            assert!(error.contains(name), "`{name}` missing: {error}");
        }
    }

    /// The schema says the least `limit` is 1, so 0 is read as 1 and not as a
    /// search that may return nothing.
    #[test]
    fn a_limit_of_zero_is_read_as_one() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("fixture.rs"), "fn one() {}\nfn two() {}\n").unwrap();
        let workspace = vec![tmp.path().to_path_buf()];
        let response = run_ast_search(&workspace, "fn $NAME() {}", "rust", None, Some(0));
        let data = response.data.expect("data");
        assert_eq!(data.count, 1, "{}", data.hits);
        assert!(data.truncated);
    }

    /// An alias is not advertised and is not refused: `rs` is Rust.
    #[test]
    fn an_alias_reaches_parse_language_and_searches() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("fixture.rs"), "fn one() {}\n").unwrap();
        let workspace = vec![tmp.path().to_path_buf()];
        for alias in ["rs", "RS", "rust"] {
            let response = run_ast_search(&workspace, "fn $NAME() {}", alias, None, None);
            assert_eq!(response.code, capabilities_core::ToolCode::Ok, "{alias}");
            assert_eq!(response.data.expect("data").count, 1, "{alias}");
        }
    }

    #[test]
    fn ast_search_invalid_pattern_returns_error() {
        // Empty pattern is invalid for ast-grep.
        let out = run_ast_search(&workspace_dirs(), "", "rust", None, None).to_json();
        assert!(out.contains("error"));
    }

    #[test]
    fn bare_keyword_pattern_is_rejected() {
        // A lone keyword compiles to a single Terminal node and can only match
        // that exact token — reject it before searching. The error fires
        // ahead of path resolution, so no filesystem walk happens here.
        for kw in ["unsafe", "return", "foo"] {
            let out = run_ast_search(&workspace_dirs(), kw, "rust", None, None).to_json();
            assert!(
                out.contains("error"),
                "`{kw}` should be rejected; out={out}"
            );
            assert!(
                out.contains("bare keyword"),
                "`{kw}` reject should explain why; out={out}"
            );
        }
    }

    #[test]
    fn structured_patterns_are_not_rejected_as_bare_keywords() {
        // These compile to Internal nodes (block/macro/method-call), NOT a
        // single Terminal, so the bare-keyword gate must let them through.
        // Use one tiny fixture instead of scanning the entire checkout (and a
        // restored Cargo target cache) three times.
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("fixture.rs"),
            r"
fn exercise(value: Option<u8>, ptr: *const u8) {
    unsafe { std::ptr::read(ptr); }
    let _ = value.unwrap();
    todo!();
}
",
        )
        .unwrap();
        let workspace = vec![tmp.path().to_path_buf()];

        for pat in ["unsafe { $$$ }", "todo!()", "$X.unwrap()"] {
            let out = run_ast_search(&workspace, pat, "rust", None, Some(1)).to_json();
            assert!(
                !out.contains("bare keyword"),
                "`{pat}` must not be rejected as a bare keyword; out={out}"
            );
            // Still a structured envelope: a ToolResponse whose data carries a
            // count field.
            let parsed: Value = serde_json::from_str(&out).unwrap();
            // A search that filled its one-hit limit is `truncated`: the code
            // and the data's flag always agree.
            let code = if parsed["data"]["truncated"] == json!(true) {
                "truncated"
            } else {
                "ok"
            };
            assert_eq!(parsed["code"], json!(code), "out={out}");
            assert!(parsed["data"].get("count").is_some(), "out={out}");
        }
    }

    /// A search that stops at its limit says so, so a checker (grounding's
    /// count claim test) never takes the capped count for the total; one that
    /// ends early says it is complete. The field is always serialized.
    #[test]
    fn a_search_stopped_at_its_limit_is_marked_truncated() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("fixture.rs"),
            "fn one() {}\nfn two() {}\nfn three() {}\n",
        )
        .unwrap();
        let workspace = vec![tmp.path().to_path_buf()];
        let data = |limit: Option<usize>| -> Value {
            let out = run_ast_search(&workspace, "fn $NAME() {}", "rust", None, limit).to_json();
            let parsed: Value = serde_json::from_str(&out).unwrap();
            parsed["data"].clone()
        };

        let capped = data(Some(2));
        assert_eq!(capped["count"], json!(2), "{capped}");
        assert_eq!(capped["truncated"], json!(true), "{capped}");
        let capped_out =
            run_ast_search(&workspace, "fn $NAME() {}", "rust", None, Some(2)).to_json();
        let capped_envelope: Value = serde_json::from_str(&capped_out).unwrap();
        assert_eq!(capped_envelope["code"], json!("truncated"), "{capped_out}");
        // Below the ceiling the next call is a larger `limit`; at it, only a
        // narrower search is left.
        let next = capped_envelope["next"].as_str().expect("a remedy");
        assert!(next.contains(&format!("`limit` {MAX_HITS}")), "{next}");
        let at_ceiling = capped_next(MAX_HITS);
        assert!(!at_ceiling.contains("`limit`"), "{at_ceiling}");
        assert!(
            at_ceiling.contains("`path` set to one directory"),
            "{at_ceiling}"
        );

        let whole = data(None);
        assert_eq!(whole["count"], json!(3), "{whole}");
        assert_eq!(whole["truncated"], json!(false), "{whole}");

        let none = run_ast_search(&workspace, "struct $NAME;", "rust", None, None).to_json();
        let none: Value = serde_json::from_str(&none).unwrap();
        assert_eq!(none["data"]["count"], json!(0), "{none}");
        assert_eq!(none["data"]["truncated"], json!(false), "{none}");
    }

    #[test]
    fn hits_are_annotated_with_in_test() {
        // Two hits over this crate's own `src/format.rs` (which has a
        // `#[cfg(test)]` module): one inside the test module is marked
        // `[test]`, one in the production region (lines 1-3, on one line) is
        // not. Plus a `tests/` path hit, test context by rule 1 without a read.
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let rel = "src/format.rs";
        let text = std::fs::read_to_string(root.join(rel)).unwrap();
        let cfg = text
            .lines()
            .position(|l| l.trim_start().starts_with("#[cfg(test)]"))
            .map(|i| i + 1)
            .expect("format.rs has a #[cfg(test)] module");

        let hit = |file: &str, line: usize| crate::search::Hit {
            file: file.to_string(),
            line,
            end_line: line,
            text: "fn x() {}".to_string(),
            captures: HashMap::new(),
        };
        let mut multi_line = hit(rel, 1);
        multi_line.end_line = 3;
        multi_line.text = "fn x() {\n    body();\n}".to_string();
        let outcome = SearchOutcome {
            hits: vec![hit(rel, cfg + 1), multi_line, hit("tests/it.rs", 1)],
            files_scanned: 2,
        };
        let data = format_hits_json(&outcome, &paths(root, root), "rust", DEFAULT_HITS)
            .data
            .expect("data");
        assert_eq!(
            data.hits,
            format!(
                "src/format.rs:{} [test]: fn x() {{}}\nsrc/format.rs:1-3: fn x() {{ body(); }}\n\
                 tests/it.rs:1 [test]: fn x() {{}}",
                cfg + 1
            )
        );
        assert_eq!(data.count, 3);
    }

    #[test]
    fn zero_hits_emits_typed_reason_when_files_scanned() {
        // Scanned some files but matched nothing: the TYPED caveat must be
        // `no_structural_match` (ast_search shape/visibility strictness), and
        // the echoed language/root carry the inputs the model acts on. No prose
        // `note` survives.
        let outcome = SearchOutcome {
            hits: Vec::new(),
            files_scanned: 7,
        };
        let ws = Path::new("/ws");
        let out = format_hits_json(&outcome, &paths(ws, ws), "rust", DEFAULT_HITS).to_json();
        let env: ToolResponse<AstSearchData> = serde_json::from_str(&out).unwrap();
        let data = env.data.expect("ok envelope carries data");
        assert_eq!(data.count, 0);
        assert_eq!(data.files_scanned, 7);
        assert_eq!(data.language, "rust");
        assert!(data.scanned_root.contains("/ws"), "out={out}");
        assert!(
            matches!(
                data.zero_result_reason,
                Some(AstZeroReason::NoStructuralMatch)
            ),
            "out={out}"
        );
        let raw: Value = serde_json::from_str(&out).unwrap();
        assert!(
            raw["data"].get("note").is_none(),
            "no prose note; out={out}"
        );
    }

    #[test]
    fn zero_files_scanned_typed_reason_blames_language_or_path() {
        // 0 files of that language scanned: the TYPED caveat must be
        // `no_files_scanned`, distinct from the shape-strictness variant.
        let outcome = SearchOutcome {
            hits: Vec::new(),
            files_scanned: 0,
        };
        let ws = Path::new("/ws");
        let out = format_hits_json(&outcome, &paths(ws, ws), "python", DEFAULT_HITS).to_json();
        let env: ToolResponse<AstSearchData> = serde_json::from_str(&out).unwrap();
        let data = env.data.expect("ok envelope carries data");
        assert_eq!(data.language, "python");
        assert!(
            matches!(data.zero_result_reason, Some(AstZeroReason::NoFilesScanned)),
            "out={out}"
        );
    }

    /// A project of two folders with a function each: `fn only_here() {}` in
    /// the primary, `fn only_there() {}` in the source.
    fn project() -> (tempfile::TempDir, tempfile::TempDir, Vec<PathBuf>) {
        let (primary, source) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(primary.path().join("main.rs"), "fn only_here() {}\n").unwrap();
        std::fs::write(source.path().join("lib.rs"), "fn only_there() {}\n").unwrap();
        let roots = vec![primary.path().to_path_buf(), source.path().to_path_buf()];
        (primary, source, roots)
    }

    /// With no `path` the structural search goes on into the project's other
    /// folders, the primary first: a function only in the source is found by
    /// its absolute path; a `path` keeps to its one folder; a project of one
    /// folder says nothing of folders.
    #[test]
    fn a_search_with_no_path_goes_on_into_the_projects_other_folders() {
        let (primary, source, roots) = project();
        let data = run_ast_search(&roots, "fn only_there() {}", "rust", None, None)
            .data
            .expect("data");
        assert_eq!(data.count, 1);
        let wanted = source.path().join("lib.rs");
        assert!(
            data.hits.starts_with(&format!("{}:1: ", wanted.display())),
            "{}",
            data.hits
        );
        assert_eq!(
            data.folders,
            [
                format!("{}: 0", primary.path().display()),
                format!("{}: 1", source.path().display()),
            ]
        );
        // The primary's own function reads as it always did.
        let here = run_ast_search(&roots, "fn only_here() {}", "rust", None, None)
            .data
            .expect("data");
        assert!(here.hits.starts_with("main.rs:1: "), "{}", here.hits);

        let narrowed = run_ast_search(&roots, "fn only_there() {}", "rust", Some("."), None)
            .data
            .expect("data");
        assert_eq!(narrowed.count, 0, "a `path` is one folder");
        assert!(narrowed.folders.is_empty());

        let alone = vec![primary.path().to_path_buf()];
        let one = run_ast_search(&alone, "fn only_here() {}", "rust", None, None);
        let json: Value = serde_json::from_str(&one.to_json()).unwrap();
        assert!(json["data"].get("folders").is_none(), "{json}");
    }

    /// The limit is spent primary first; a folder after a full limit is not
    /// searched, and the capped result's `next` names the folders hit.
    #[test]
    fn the_limit_is_spent_primary_first_and_the_next_names_the_folders() {
        let (primary, source, roots) = project();
        std::fs::write(primary.path().join("more.rs"), "fn a() {}\nfn b() {}\n").unwrap();
        std::fs::write(source.path().join("more.rs"), "fn c() {}\n").unwrap();
        let out = run_ast_search(&roots, "fn $NAME() {}", "rust", None, Some(3));
        let data = out.data.expect("data");
        assert_eq!(data.count, 3);
        assert!(data.truncated);
        let next = out.next.expect("next");
        assert!(
            next.contains(&format!("`{}`", primary.path().display())),
            "{next}"
        );
        // The folder the limit was spent before is said, not left out.
        let skipped = source.path().display().to_string();
        assert_eq!(
            data.folders,
            [
                format!("{}: 3", primary.path().display()),
                format!("{skipped}: not searched"),
            ]
        );
        assert!(
            next.contains(&format!(
                "Not searched at all, the limit was spent before them: `{skipped}`"
            )),
            "{next}"
        );
        // A search that reaches the source lists it with its count and
        // says nothing of folders not searched.
        let roomy = run_ast_search(&roots, "fn $NAME() {}", "rust", None, Some(10))
            .data
            .expect("data");
        assert!(roomy
            .folders
            .iter()
            .all(|row| !row.contains("not searched")));
    }

    /// The `[test]` marker of a hit is judged by its own file, not by a file
    /// of the same relative path in another folder of the project.
    #[test]
    fn a_source_files_test_marker_is_its_own_not_the_primarys() {
        let (primary, source) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for (root, text) in [
            (&primary, "fn shared_name() {}\n"),
            (
                &source,
                "fn first() {}\n#[cfg(test)]\nmod tests {\n    fn shared_name() {}\n}\n",
            ),
        ] {
            std::fs::create_dir_all(root.path().join("src")).unwrap();
            std::fs::write(root.path().join("src/lib.rs"), text).unwrap();
        }
        let roots = vec![primary.path().to_path_buf(), source.path().to_path_buf()];
        let data = run_ast_search(&roots, "fn shared_name() {}", "rust", None, None)
            .data
            .expect("data");
        let lines: Vec<&str> = data.hits.lines().collect();
        assert_eq!(lines.len(), 2, "{}", data.hits);
        assert!(lines[0].starts_with("src/lib.rs:1: "), "{}", data.hits);
        assert!(
            lines[1].contains(":4 [test]: "),
            "the source's own test module: {}",
            data.hits
        );
    }

    /// A zero from a search of the whole project says which folder is the
    /// root and that none of the folders had a match.
    #[test]
    fn a_zero_hit_search_of_the_project_lists_its_folders() {
        let (primary, source, roots) = project();
        let data = run_ast_search(&roots, "fn nowhere() {}", "rust", None, None)
            .data
            .expect("data");
        assert_eq!(data.count, 0);
        assert!(matches!(
            data.zero_result_reason,
            Some(AstZeroReason::NoStructuralMatch)
        ));
        assert_eq!(data.scanned_root, primary.path().display().to_string());
        assert_eq!(data.folders.len(), 2, "{:?}", data.folders);
        assert!(data.folders[1].starts_with(&source.path().display().to_string()));
    }
}
