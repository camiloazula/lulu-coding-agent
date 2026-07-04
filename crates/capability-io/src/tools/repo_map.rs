//! The `repo_map` tool implementation. Produces a quick structural overview of
//! the workspace — public symbols grouped by file — using curated per-language
//! ast-grep patterns over [`crate::engine`]. The schema and wiring live with
//! the `#[tool] repo_map` method in `lib.rs`.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::engine::{default_languages, search_all, short_name, Language, Query, SearchOptions};
use crate::response::ToolResponse;
use crate::tools::resolve_path;

/// A single public symbol `repo_map` surfaced, with where it lives.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RepoMapSymbol {
    pub kind: String,
    pub name: String,
    pub line: usize,
    pub language: String,
}

/// One file's worth of symbols.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RepoMapFile {
    pub file: String,
    pub symbols: Vec<RepoMapSymbol>,
}

/// Typed diagnostic for a `repo_map` that found zero symbols. A code repo with
/// no symbols is suspicious, so instead of a prose `note` we carry the facts
/// the agent needs to tell a real "no code here" from a misconfiguration: the
/// resolved root, and whether the global workspace store was populated
/// (`repo_map` reads that store; an empty store means we silently fell back to
/// cwd, which is the usual cause of a surprising empty map).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RepoMapZeroReason {
    /// The directory actually scanned, after path resolution.
    pub scanned_root: String,
    /// True when the shared workspace store was populated; false means we fell
    /// back to the process cwd (the common cause of an unexpected empty map).
    pub workspace_store_installed: bool,
}

/// Typed payload for the `repo_map` tool. Replaces the former ad-hoc JSON map
/// and its free-prose `note`; the zero-symbol caveat is now the structured
/// [`RepoMapZeroReason`].
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RepoMapData {
    pub root: String,
    pub file_count: usize,
    pub symbol_count: usize,
    pub files: Vec<RepoMapFile>,
    /// Present only when `symbol_count == 0` — the structured caveat.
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
    path_arg: Option<&str>,
    languages_filter: Option<Vec<String>>,
    limit_per_pattern: Option<usize>,
) -> ToolResponse<RepoMapData> {
    let root = match resolve_path(path_arg) {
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
            .filter_map(|n| crate::engine::parse_language(n))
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
    // the global workspace store was populated as a TYPED caveat (not prose).
    // (`repo_map` reads that store; `read` uses the sandbox's own per-instance
    // state, which is why `read` can list the dir while this comes back empty.)
    let zero_result_reason = (total_symbols == 0).then(|| RepoMapZeroReason {
        scanned_root: root.to_string_lossy().into_owned(),
        workspace_store_installed: !capabilities_core::workspace_dirs().is_empty(),
    });

    let summary = format!("{total_symbols} symbol(s) across {} file(s)", files.len());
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
    ToolResponse::ok(summary, data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::path::Path;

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
            let parsed = crate::engine::parse_language(short)
                .unwrap_or_else(|| panic!("{short} should re-parse"));
            assert_eq!(parsed, lang);
        }
    }

    #[test]
    fn run_repo_map_with_workspace_dirs_set_simulates_agent_call() {
        // Mimic the agent's invocation exactly: workspace_dirs is set
        // (sandbox capability would have done this at startup) and
        // path_arg is None.
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        // OnceLock semantics: first set wins. If another test set it
        // already, ours is a no-op but the value should already be the
        // workspace (because cargo test runs all tests in this crate
        // under the same process).
        capabilities_core::set_workspace_dirs(vec![workspace]);

        let out = run_repo_map(None, None, None).to_json();
        let (symbol_count, root) = parse_symbols_and_root(&out);
        assert!(
            symbol_count > 50,
            "expected >50 symbols with workspace_dirs set, got {symbol_count}; root={root}"
        );
    }

    #[test]
    fn run_repo_map_with_no_path_arg_uses_workspace_or_cwd() {
        // This is the codepath the agent actually hits — no path arg,
        // so resolve_path returns workspace_dirs().first() OR cwd.
        // In a test we don't set workspace_dirs, so we should fall
        // back to "." which is the cargo test working dir (some
        // subdirectory of the workspace). Either way we should find
        // SOMETHING in this repo's tree.
        let out = run_repo_map(None, None, None).to_json();
        let (symbol_count, root) = parse_symbols_and_root(&out);
        assert!(
            symbol_count > 0,
            "expected >0 symbols, got {symbol_count}; root={root}; out={out}"
        );
    }

    #[test]
    fn run_repo_map_against_workspace_returns_symbols() {
        // Reproduce the in-agent run: pass the workspace root via the
        // explicit path arg (sidestepping the workspace_dirs OnceLock
        // which may or may not be set in the test process). If this
        // returns 0 symbols, repo_map is broken end-to-end.
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        // Pin the confinement root to the workspace so passing it as the
        // explicit path arg is inside the workspace (first-write-wins, and
        // every test in this crate uses the same root value).
        capabilities_core::set_workspace_dirs(vec![workspace.to_path_buf()]);
        let path_str = workspace.to_string_lossy().to_string();
        let out = run_repo_map(Some(&path_str), None, None).to_json();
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
        capabilities_core::set_workspace_dirs(vec![workspace.to_path_buf()]);
        let path_str = workspace.to_string_lossy().to_string();
        let out = run_repo_map(Some(&path_str), Some(vec![]), None).to_json();
        let (symbol_count, _root) = parse_symbols_and_root(&out);
        assert!(
            symbol_count > 50,
            "empty languages filter should scan all langs; got {symbol_count}; raw: {out}"
        );
    }

    #[test]
    fn run_repo_map_with_dot_path_returns_symbols() {
        // Mimic the running agent's FIRST call EXACTLY: workspace_dirs set to
        // the repo root, path arg = ".". If this returns 0 while the
        // absolute-path test above returns >50, then `.` resolution is the
        // bug; if it also returns >50, repo_map is fine for `.` and an empty
        // result in the app is a stale binary / environment issue.
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        capabilities_core::set_workspace_dirs(vec![workspace]);
        let out = run_repo_map(Some("."), None, None).to_json();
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
    fn zero_symbols_emits_typed_zero_result_reason() {
        // A directory with no recognized source symbols must carry the TYPED
        // `zero_result_reason` (scanned_root + workspace_store_installed), not a
        // free-prose `note`. Scan this crate's `src/prompts` dir — it holds only
        // a markdown file, so repo_map finds zero symbols. Pin the workspace to
        // the repo root (the same value every other test in this crate uses, so
        // the shared last-write-wins store stays consistent across the suite).
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf();
        capabilities_core::set_workspace_dirs(vec![workspace]);
        let prompts = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/prompts");
        let path_str = prompts.to_string_lossy().to_string();
        let out = run_repo_map(Some(&path_str), None, None).to_json();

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
            reason.workspace_store_installed,
            "workspace store was set in this test"
        );
        // And the legacy free-prose `note` key is gone.
        let raw: Value = serde_json::from_str(&out).unwrap();
        assert!(
            raw["data"].get("note").is_none(),
            "no prose note; out={out}"
        );
    }
}
