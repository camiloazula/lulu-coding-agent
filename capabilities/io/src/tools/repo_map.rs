//! The `repo_map` tool implementation. Produces a quick structural overview of
//! the workspace — public symbols grouped by file — using curated per-language
//! ast-grep patterns over [`crate::search`]. The schema and wiring live with
//! the `#[tool] repo_map` method in `lib.rs`.

use serde::{Deserialize, Serialize};
use tool_macro::ToolResult;

use crate::response::ToolResponse;
use crate::search::{default_languages, search_all, short_name, Language, Query, SearchOptions};

/// A single public symbol `repo_map` surfaced, with where it lives.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(description = "A single public symbol `repo_map` surfaced, with where it lives.")]
pub struct RepoMapSymbol {
    #[field(description = "What kind of symbol this is, for example a function, struct or class.")]
    pub kind: String,
    #[field(description = "The symbol's name.")]
    pub name: String,
    #[field(description = "The line where the symbol is declared.")]
    pub line: usize,
    #[field(description = "The language of the symbol's file.")]
    pub language: String,
}

/// One file's worth of symbols.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(description = "One file's worth of symbols.")]
pub struct RepoMapFile {
    #[field(description = "The file containing these symbols.")]
    pub file: String,
    #[field(description = "The public symbols in this file.")]
    pub symbols: Vec<RepoMapSymbol>,
}

/// Typed diagnostic for a `repo_map` that found zero symbols. A code repo with
/// no symbols is suspicious, so instead of a prose `note` we carry the facts
/// the agent needs to tell a real "no code here" from a misconfiguration: the
/// resolved root, and whether the caller supplied workspace roots.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "Typed diagnostic for a `repo_map` that found zero symbols. A code repo with\n\
                   no symbols is suspicious, so instead of a prose `note` we carry the facts\n\
                   the agent needs to tell a real \"no code here\" from a misconfiguration: the\n\
                   resolved root, and whether the caller supplied workspace roots."
)]
pub struct RepoMapZeroReason {
    #[field(description = "The directory actually scanned, after path resolution.")]
    pub scanned_root: String,
    #[field(
        description = "True when the caller supplied at least one authoritative workspace root."
    )]
    pub workspace_roots_supplied: bool,
}

/// Typed payload for the `repo_map` tool. Replaces the former ad-hoc JSON map
/// and its free-prose `note`; the zero-symbol caveat is now the structured
/// `RepoMapZeroReason`.
#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "Typed payload for the `repo_map` tool. Replaces the former ad-hoc JSON map\n\
                   and its free-prose `note`; the zero-symbol caveat is now the structured\n\
                   `RepoMapZeroReason`."
)]
pub struct RepoMapData {
    #[field(description = "The directory scanned, after path resolution.")]
    pub root: String,
    #[field(description = "Number of files that were scanned.")]
    pub file_count: usize,
    #[field(description = "Number of symbols across all files.")]
    pub symbol_count: usize,
    #[field(description = "The symbols, grouped by file.")]
    pub files: Vec<RepoMapFile>,
    #[field(description = "Present only when `symbol_count == 0` — the structured caveat.")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zero_result_reason: Option<RepoMapZeroReason>,
}

/// Curated patterns per language. Each one extracts a class of public
/// symbol the agent typically needs to navigate the codebase. Patterns
/// are kept simple — coverage > precision; if a definition is missed
/// the agent can fall back to `ast_search` with a custom pattern.
fn language_patterns(lang: Language) -> &'static [(&'static str, &'static str)] {
    match lang {
        Language::Rust => &[
            ("fn", "pub fn $NAME"),
            ("struct", "pub struct $NAME"),
            ("enum", "pub enum $NAME"),
            ("trait", "pub trait $NAME"),
            ("type", "pub type $NAME"),
            ("const", "pub const $NAME"),
            ("impl", "impl $T"),
        ],
        Language::TypeScript | Language::Tsx => &[
            ("fn", "export function $NAME"),
            ("class", "export class $NAME"),
            ("interface", "export interface $NAME"),
            ("type", "export type $NAME"),
            ("const", "export const $NAME"),
            ("default-fn", "export default function $NAME"),
        ],
        Language::JavaScript => &[
            ("fn", "export function $NAME"),
            ("class", "export class $NAME"),
            ("const", "export const $NAME"),
        ],
        Language::Python => &[
            ("fn", "def $NAME($$$):"),
            ("class", "class $NAME:"),
            ("class-base", "class $NAME($$$):"),
        ],
        Language::Go => &[
            ("fn", "func $NAME($$$) $$$"),
            ("type", "type $NAME struct { $$$ }"),
            ("interface", "type $NAME interface { $$$ }"),
        ],
        Language::Java => &[
            ("class", "public class $NAME"),
            ("interface", "public interface $NAME"),
        ],
        Language::Ruby => &[("class", "class $NAME"), ("module", "module $NAME")],
        Language::C | Language::Cpp => &[
            ("fn", "$RET $NAME($$$) { $$$ }"),
            ("struct", "struct $NAME { $$$ };"),
        ],
        // For languages we don't have curated patterns yet, repo_map
        // returns nothing for them — the agent can use ast_search
        // directly.
        _ => &[],
    }
}

pub fn run_repo_map(
    workspace: &[std::path::PathBuf],
    path_arg: Option<&str>,
    languages_filter: Option<Vec<String>>,
    limit_per_pattern: Option<usize>,
) -> ToolResponse<RepoMapData> {
    let root = match crate::tools::resolve_path_in(workspace, path_arg) {
        Ok(r) => r,
        Err(e) => return ToolResponse::error("repo_map path error", e),
    };
    let limit = limit_per_pattern.unwrap_or(200);

    // Languages to scan: an explicit, non-empty filter is honoured; an absent
    // OR empty filter scans every supported language. The empty-array case
    // matters — a caller (often a weak model) that passes `languages: []` means
    // "all", not "none". The schema documents the default as all, so treating
    // `[]` as "scan nothing" silently returns file_count:0, which reads as a
    // false "no code here" (observed: a repo review concluded "no src/ tree").
    let langs: Vec<Language> = match languages_filter {
        Some(names) if !names.is_empty() => names
            .iter()
            .filter_map(|n| crate::search::parse_language(n))
            .collect(),
        _ => default_languages(),
    };

    // file → its public symbols (accumulated directly as the payload type)
    let mut by_file: std::collections::BTreeMap<String, Vec<RepoMapSymbol>> =
        std::collections::BTreeMap::new();

    // Compile every pattern for all requested languages up front
    let mut all_queries: Vec<Query> = Vec::new();
    let mut query_metadata: Vec<(&str, Language)> = Vec::new();

    for lang in &langs {
        let patterns = language_patterns(*lang);
        for &(kind, pattern) in patterns {
            if let Ok(q) = Query::new(*lang, pattern) {
                all_queries.push(q);
                query_metadata.push((kind, *lang));
            }
        }
    }

    let query_refs: Vec<&Query> = all_queries.iter().collect();
    let opts = SearchOptions {
        text_budget: 64,
        limit: Some(limit),
        ..SearchOptions::default()
    };

    let outcomes = search_all(&query_refs, &root, &opts);
    // A pattern that filled its per-pattern limit may have dropped symbols:
    // the map is then partial, and the call says so.
    let capped = outcomes.iter().any(|outcome| outcome.hits.len() >= limit);

    for ((kind, lang), outcome) in query_metadata.into_iter().zip(outcomes) {
        for hit in outcome.hits {
            let name = hit
                .captures
                .get("NAME")
                .cloned()
                .or_else(|| hit.captures.get("T").cloned())
                .unwrap_or_default();
            by_file
                .entry(hit.file.clone())
                .or_default()
                .push(RepoMapSymbol {
                    kind: kind.to_string(),
                    name,
                    line: hit.line,
                    language: short_name(lang).to_string(),
                });
        }
    }

    // Sort symbols within each file by line number for stable output.
    for symbols in by_file.values_mut() {
        symbols.sort_by_key(|s| s.line);
    }

    let files: Vec<RepoMapFile> = by_file
        .into_iter()
        .map(|(file, symbols)| RepoMapFile { file, symbols })
        .collect();

    let total_symbols: usize = files.iter().map(|f| f.symbols.len()).sum();
    // Self-diagnostic for the recurring "empty repo_map" report: a code repo
    // with zero symbols is suspicious, so surface the resolved root and whether
    // the caller supplied authoritative roots as a typed caveat.
    let zero_result_reason = (total_symbols == 0).then(|| RepoMapZeroReason {
        scanned_root: root.to_string_lossy().into_owned(),
        workspace_roots_supplied: !workspace.is_empty(),
    });

    let summary = if capped {
        format!(
            "{total_symbols} symbol(s) across {} file(s); a pattern stopped at limit_per_pattern ({limit}), so more symbols may exist",
            files.len()
        )
    } else {
        format!("{total_symbols} symbol(s) across {} file(s)", files.len())
    };
    let data = RepoMapData {
        root: root.to_string_lossy().into_owned(),
        file_count: files.len(),
        symbol_count: total_symbols,
        files,
        zero_result_reason,
    };
    // The framework pretty-prints this envelope (via `Tool::typed`). Pretty
    // (multi-line) is deliberate: this payload can be tens of KB on a large
    // repo, and a newline-free line is un-paginable — the line-based `read`
    // tool reports "1 line" and can't slice the offloaded spill. Newlines let
    // the model page the spill by line range.
    if capped {
        ToolResponse::truncated(summary, data)
    } else {
        ToolResponse::ok(summary, data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::path::Path;

    fn workspace_dirs() -> Vec<std::path::PathBuf> {
        vec![Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crate parent")
            .parent()
            .expect("workspace parent")
            .to_path_buf()]
    }

    /// Parse a `repo_map` envelope and return its `symbol_count` + `root`,
    /// asserting the envelope is well-formed (a `code` and a `data` object).
    /// Centralizes the new typed-envelope shape so each test reads cleanly.
    fn parse_symbols_and_root(out: &str) -> (u64, String) {
        let parsed: Value = serde_json::from_str(out).unwrap();
        assert!(
            parsed.get("code").is_some(),
            "envelope must carry code; out={out}"
        );
        let data = &parsed["data"];
        let symbol_count = data["symbol_count"].as_u64().unwrap_or(0);
        let root = data["root"].as_str().unwrap_or("").to_string();
        (symbol_count, root)
    }

    #[test]
    fn lang_short_name_round_trip() {
        // Every default language must round-trip through
        // short_name → parse_language back to the same variant. Both sides now
        // derive from the single LANGUAGES table, so this is a near-trivial
        // consistency guard on that table.
        for lang in default_languages() {
            let short = short_name(lang);
            assert_ne!(short, "other", "default languages must all be named");
            let parsed = crate::search::parse_language(short)
                .unwrap_or_else(|| panic!("{short} should re-parse"));
            assert_eq!(parsed, lang);
        }
    }

    #[test]
    fn run_repo_map_with_explicit_workspace_simulates_agent_call() {
        let out = run_repo_map(&workspace_dirs(), None, None, None).to_json();
        let (symbol_count, root) = parse_symbols_and_root(&out);
        assert!(
            symbol_count > 50,
            "expected >50 symbols with explicit roots, got {symbol_count}; root={root}"
        );
    }

    #[test]
    fn run_repo_map_with_no_path_arg_uses_primary_workspace() {
        let out = run_repo_map(&workspace_dirs(), None, None, None).to_json();
        let (symbol_count, root) = parse_symbols_and_root(&out);
        assert!(
            symbol_count > 0,
            "expected >0 symbols, got {symbol_count}; root={root}; out={out}"
        );
    }

    #[test]
    fn run_repo_map_against_workspace_returns_symbols() {
        // Reproduce the in-agent run with an explicit workspace and path.
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let path_str = workspace.to_string_lossy().to_string();
        let out = run_repo_map(&workspace_dirs(), Some(&path_str), None, None).to_json();
        // Should find at least a handful of Rust symbols in this workspace.
        let (symbol_count, _root) = parse_symbols_and_root(&out);
        assert!(
            symbol_count > 50,
            "expected >50 symbols, got {symbol_count}; raw: {out}"
        );
    }

    #[test]
    fn empty_languages_filter_behaves_like_all() {
        // `languages: []` must mean "all languages", not "scan nothing" — a
        // weak model passes the empty array expecting the documented default,
        // and treating it as "none" silently returns file_count:0 (the false
        // "no code here" that a live repo review hit).
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let path_str = workspace.to_string_lossy().to_string();
        let out = run_repo_map(&workspace_dirs(), Some(&path_str), Some(vec![]), None).to_json();
        let (symbol_count, _root) = parse_symbols_and_root(&out);
        assert!(
            symbol_count > 50,
            "empty languages filter should scan all langs; got {symbol_count}; raw: {out}"
        );
    }

    #[test]
    fn run_repo_map_with_dot_path_returns_symbols() {
        // Mimic the running agent's first call with explicit roots and path
        // ".". If this returns 0 while the
        // absolute-path test above returns >50, then `.` resolution is the
        // bug; if it also returns >50, repo_map is fine for `.` and an empty
        // result in the app is a stale binary / environment issue.
        let out = run_repo_map(&workspace_dirs(), Some("."), None, None).to_json();
        let (symbol_count, _root) = parse_symbols_and_root(&out);
        assert!(
            symbol_count > 50,
            "expected >50 symbols for path=\".\", got {symbol_count}; raw: {out}"
        );
    }

    #[test]
    fn language_patterns_cover_default_languages() {
        // Every language we scan by default must have at least one
        // pattern. Otherwise repo_map would silently include them but
        // produce no symbols. (The `default` flag in the LANGUAGES table is
        // meant to mark exactly the languages with curated patterns — this
        // guards that the two stay in sync.)
        for lang in default_languages() {
            let patterns = language_patterns(lang);
            assert!(
                !patterns.is_empty(),
                "language {} has no curated patterns",
                short_name(lang)
            );
        }
    }

    #[test]
    fn a_pattern_that_hits_its_limit_makes_the_map_truncated() {
        // Three public functions, one hit allowed per pattern: the map drops
        // two, so the call is `truncated`, not a whole `ok` map.
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(
            tmp.path().join("lib.rs"),
            "pub fn one() {}\npub fn two() {}\npub fn three() {}\n",
        )
        .unwrap();
        let root = vec![tmp.path().to_path_buf()];
        let capped: Value =
            serde_json::from_str(&run_repo_map(&root, None, None, Some(1)).to_json()).unwrap();
        assert_eq!(capped["code"], serde_json::json!("truncated"), "{capped}");
        assert_eq!(
            capped["data"]["symbol_count"],
            serde_json::json!(1),
            "{capped}"
        );

        let whole: Value =
            serde_json::from_str(&run_repo_map(&root, None, None, None).to_json()).unwrap();
        assert_eq!(whole["code"], serde_json::json!("ok"), "{whole}");
        assert_eq!(
            whole["data"]["symbol_count"],
            serde_json::json!(3),
            "{whole}"
        );
    }

    #[test]
    fn zero_symbols_emits_typed_zero_result_reason() {
        // A directory with no recognized source symbols must carry the TYPED
        // `zero_result_reason` (scanned root + explicit-root signal), not a
        // free-prose `note`. Scan this crate's `src/prompts` dir — it holds only
        // a markdown file, so repo_map finds zero symbols.
        let prompts = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/prompts");
        let path_str = prompts.to_string_lossy().to_string();
        let out = run_repo_map(&workspace_dirs(), Some(&path_str), None, None).to_json();

        // Deserialize back into the typed envelope to prove the shape, not a
        // stringly-typed JSON probe.
        let env: ToolResponse<RepoMapData> = serde_json::from_str(&out).unwrap();
        let data = env.data.expect("ok envelope carries data");
        assert_eq!(data.symbol_count, 0, "raw: {out}");
        let reason = data
            .zero_result_reason
            .expect("zero symbols must carry the typed caveat");
        assert!(reason.scanned_root.contains("prompts"), "out={out}");
        assert!(
            reason.workspace_roots_supplied,
            "workspace roots were supplied in this test"
        );
        // And the legacy free-prose `note` key is gone.
        let raw: Value = serde_json::from_str(&out).unwrap();
        assert!(
            raw["data"].get("note").is_none(),
            "no prose note; out={out}"
        );
    }
}
