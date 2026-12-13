//! The `repo_map` tool implementation. Produces a quick structural overview of
//! the workspace — public symbols grouped by file — using curated per-language
//! ast-grep patterns over [`crate::search`]. The schema and wiring live with
//! the `#[tool] repo_map` method in the `capability-code` crate's
//! `capability.rs`, which reaches this through `CodeIntelligence`.

use capabilities_core::MAX_SUMMARY_BYTES;
use serde::{Deserialize, Serialize};
use tool_macro::ToolResult;

use std::collections::BTreeMap;
use std::path::Path;

use crate::response::ToolResponse;
use crate::search::{default_languages, search_all, Language, Query, SearchOptions};
use crate::tools::result_paths::ResultPaths;
use crate::tools::worktrees::not_searched;

/// One file's public symbols, as the scan collects them: each name with the
/// line it is declared on, in line order. `file` is as the engine finds it,
/// relative to the scanned directory; the rows written from it name it as the
/// path the file tools take ([`ResultPaths`]).
struct FileSymbols {
    file: String,
    symbols: Vec<(String, usize)>,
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
    #[field(
        description = "Present only when the directory scanned holds other checkouts of this \
                       repository (git worktrees), which a scan never goes into: they were not \
                       scanned, so the zero says nothing of them. Names them; set `path` to one \
                       to scan it."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktrees_not_searched: Option<String>,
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
    #[field(
        description = "The public symbols, one row per file: `file: name:line, name:line, …`, in \
                       line order. The file is written as the path `read` takes: relative to the \
                       primary workspace root when the file is under it, absolute otherwise. \
                       Empty when `directories` is present."
    )]
    pub map: String,
    #[field(
        description = "Present when the file-by-file map is larger than the result budget: one row \
                       per directory, `directory: N files, M symbols` (two levels under the \
                       directory scanned, one when that is still too many), and `map` is empty; \
                       `file_count` and `symbol_count` stay the totals. The directory is written as \
                       the path to send as `path`: relative to the primary workspace root when it \
                       is under it, absolute otherwise. Call `repo_map` again with `path` set to \
                       one of these directories to list its symbols."
    )]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub directories: Option<String>,
    #[field(
        description = "Present with `directories` when file names fit beside them: one row per \
                       directory, the paths of its files as `read` takes them, separated by \
                       `, `, without symbols. The list is partial: it starts with the directory \
                       that has the most symbols, then the next, and stops where the budget \
                       ends, so the last row may hold only some of its directory's files and \
                       later directories have none. A file not named here may still exist."
    )]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub files: Option<String>,
    #[field(
        description = "Present only when no `path` was given and the project has folders besides \
                       the workspace root: one row per other folder, `folder: its main languages` \
                       (the folder as an absolute path). `map` is the workspace root's alone; \
                       call `repo_map` again with `path` set to one of these folders to map it."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_folders: Option<String>,
    #[field(description = "Present only when `symbol_count == 0` — the structured caveat.")]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zero_result_reason: Option<RepoMapZeroReason>,
}

/// Curated patterns per language. Each one extracts a class of public
/// symbol the agent typically needs to navigate the codebase. Patterns
/// are kept simple — coverage > precision; if a definition is missed
/// the agent can fall back to `ast_search` with a custom pattern.
///
/// Rust lists no `impl` blocks and no `pub const`s. `impl $T` captured the
/// trait of a trait impl, a row that read as a definition the file does not
/// hold; and constants were a third of the map's tokens (185 of 620 symbols
/// in `sdk/agent/src`) for names a question rarely starts from, which
/// `text_search` finds. A TypeScript or JavaScript `export const` stays: it
/// is how those languages export a function or a component.
fn language_patterns(lang: Language) -> &'static [(&'static str, &'static str)] {
    match lang {
        Language::Rust => &[
            ("fn", "pub fn $NAME"),
            ("struct", "pub struct $NAME"),
            ("enum", "pub enum $NAME"),
            ("trait", "pub trait $NAME"),
            ("type", "pub type $NAME"),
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
        // For a language with no curated patterns, repo_map returns
        // nothing — the agent can use ast_search directly.
        _ => &[],
    }
}

/// The budget the map's text must fit to reach the model whole: the most a
/// `read` shows at once. Like a `read`, a map is never spilled to a file
/// (`ToolIdentity::bounds_its_own_result`): a spill shows the head and tail of
/// a few files out of hundreds, in no useful order, and cannot be paged to the
/// one crate wanted. A map over the budget folds into its directories instead.
const MAP_BUDGET_CHARS: usize = crate::format::MAX_EXCERPT_CHARS;

/// The most chars of file names a folded map adds beside its digest. The
/// names are a hint to read a real path, not the map, and a folded map is
/// what a model asks for again at each step of a large workspace: a quarter
/// of [`MAP_BUDGET_CHARS`] (about 750 tokens) keeps every such call cheap,
/// where the whole room beside a small digest would be most of the budget.
const FILE_NAMES_CHARS: usize = MAP_BUDGET_CHARS / 4;

/// What the model is shown of a scan: the file rows, or the directory rows
/// they fold into (with the names of the files that fit beside them), and
/// whether either was cut at the budget.
struct FittedMap {
    map: String,
    directories: Option<String>,
    files: Option<String>,
    cut: bool,
}

/// Keep the file-by-file map when it fits the budget; otherwise fold it into
/// one row per directory, two levels deep, or one level when two is still too
/// many rows. The digest fits whole, and the next call narrows with `path`. A
/// digest of a single row is no map, so the files are kept in that case. What
/// still does not fit is cut at a row boundary, and the call is `truncated`.
/// A digest that fits whole leaves room in the budget, which [`file_names`]
/// fills with file names, so the model does not have to guess a path.
fn fit_to_budget(files: &[FileSymbols], paths: &ResultPaths) -> FittedMap {
    let rows = file_rows(files, paths);
    if rows.chars().count() <= MAP_BUDGET_CHARS {
        return FittedMap {
            map: rows,
            directories: None,
            files: None,
            cut: false,
        };
    }
    for depth in [2, 1] {
        let digest = directory_rows(files, paths, depth);
        if digest.lines().count() >= 2 && digest.chars().count() <= MAP_BUDGET_CHARS {
            let room = (MAP_BUDGET_CHARS - digest.chars().count()).min(FILE_NAMES_CHARS);
            return FittedMap {
                map: String::new(),
                files: file_names(files, paths, depth, room),
                directories: Some(digest),
                cut: false,
            };
        }
    }
    // Nothing fits whole. Directories to narrow to beat a head of files.
    let digest = directory_rows(files, paths, 2);
    if digest.lines().count() >= 2 {
        return FittedMap {
            map: String::new(),
            directories: Some(clamp_rows(&digest)),
            files: None,
            cut: true,
        };
    }
    FittedMap {
        map: clamp_rows(&rows),
        directories: None,
        files: None,
        cut: true,
    }
}

/// One row per file: `file: name:line, name:line, …`.
fn file_rows(files: &[FileSymbols], paths: &ResultPaths) -> String {
    files
        .iter()
        .map(|file| {
            let symbols = file
                .symbols
                .iter()
                .map(|(name, line)| format!("{name}:{line}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{}: {symbols}", paths.name(&file.file))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The whole rows of `text` that fit the budget.
fn clamp_rows(text: &str) -> String {
    let mut kept = String::new();
    for row in text.lines() {
        let extra = row.chars().count() + usize::from(!kept.is_empty());
        if kept.chars().count() + extra > MAP_BUDGET_CHARS {
            break;
        }
        if !kept.is_empty() {
            kept.push('\n');
        }
        kept.push_str(row);
    }
    kept
}

/// The row a file counts under in the digest at `depth`: at most `depth` path
/// components of its parent under the scanned directory, written as the path to
/// send as `path`; a file directly in the scanned directory counts under the
/// directory itself.
fn digest_key(file: &FileSymbols, paths: &ResultPaths, depth: usize) -> String {
    let parent: Vec<String> = Path::new(&file.file)
        .parent()
        .map(|parent| {
            parent
                .components()
                .take(depth)
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    paths.name(&parent.join("/"))
}

/// Fold files into their directories, keeping at most `depth` path components
/// of each file's parent under the scanned directory. One row per directory,
/// written as the path to send as `path`: `directory: N files, M symbols`.
fn directory_rows(files: &[FileSymbols], paths: &ResultPaths, depth: usize) -> String {
    let mut rows: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for file in files {
        let row = rows.entry(digest_key(file, paths, depth)).or_default();
        row.0 += 1;
        row.1 += file.symbols.len();
    }
    rows.into_iter()
        .map(|(directory, (files, symbols))| {
            format!("{directory}: {files} files, {symbols} symbols")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The names of the files the folded map can still show, within `room` chars
/// beside the digest (the budget left, and at most [`FILE_NAMES_CHARS`]): one row per directory of the digest at `depth`, the
/// directory with the most symbols first (the largest crate), then the next;
/// a row is the paths of its files as `read` takes them, in path order and
/// without symbols. Only whole names are written, and the list stops at the
/// first name that does not fit, so a directory never has files while one
/// before it has files missing. `None` when not even one name fits.
fn file_names(
    files: &[FileSymbols],
    paths: &ResultPaths,
    depth: usize,
    room: usize,
) -> Option<String> {
    let mut groups: BTreeMap<String, (usize, Vec<&FileSymbols>)> = BTreeMap::new();
    for file in files {
        let group = groups.entry(digest_key(file, paths, depth)).or_default();
        group.0 += file.symbols.len();
        group.1.push(file);
    }
    let mut groups: Vec<_> = groups.into_values().collect();
    // Stable, so directories with as many symbols stay in path order.
    groups.sort_by_key(|(symbols, _)| std::cmp::Reverse(*symbols));

    let mut rows: Vec<String> = Vec::new();
    let mut used = 0;
    'groups: for (_, members) in groups {
        let mut row = String::new();
        for file in members {
            let name = paths.name(&file.file);
            // A name costs its length, the `, ` before it when it is not
            // the first of its row, and the newline that opens a new row.
            let extra = name.chars().count()
                + match (row.is_empty(), rows.is_empty()) {
                    (false, _) => 2,
                    (true, false) => 1,
                    (true, true) => 0,
                };
            if used + extra > room {
                if !row.is_empty() {
                    rows.push(row);
                }
                break 'groups;
            }
            used += extra;
            if !row.is_empty() {
                row.push_str(", ");
            }
            row.push_str(&name);
        }
        rows.push(row);
    }
    (!rows.is_empty()).then(|| rows.join("\n"))
}

/// The hits one language pattern may add when the call names no limit.
const DEFAULT_LIMIT_PER_PATTERN: usize = 200;

/// The directories a digest lists, as the rows name them, each a `path` the
/// next call can send. The row for the scanned directory itself (`root`, as
/// [`ResultPaths::name`] writes it) is never a narrower `path`.
fn digest_directories<'a>(
    directories: &'a str,
    root: &'a str,
) -> impl Iterator<Item = &'a str> + 'a {
    directories
        .lines()
        .filter_map(|row| row.split_once(": ").map(|(directory, _)| directory))
        .filter(move |directory| *directory != root)
}

/// How a capped map says to narrow: `path` set to a directory, with one row
/// of `directories` written out as the value to send. `root` is the scanned
/// directory, written as a `path`.
fn narrow_to(directories: Option<&str>, root: &str) -> String {
    let Some(row) = directories.and_then(|rows| digest_directories(rows, root).next()) else {
        return if root == "." {
            "Call `repo_map` again with `path` set to one subdirectory".to_string()
        } else {
            format!("Call `repo_map` again with `path` set to one subdirectory of `{root}`")
        };
    };
    format!(
        "Call `repo_map` again with `path` set to one of the directories listed in \
         `directories`, such as `{row}`"
    )
}

/// What a map folded whole (`ok`, with no `next`) tells the model to do: call
/// again with `path` set to one directory, written out as the value to send.
/// The summary is cut at `MAX_SUMMARY_BYTES` after `facts` and its full stop, and
/// a path cut in two is one the model may send, so the example is the first
/// directory whose sentence fits; none does, the sentence names no example.
fn narrow_in_summary(facts: &str, directories: &str, root: &str) -> String {
    let room = MAX_SUMMARY_BYTES.saturating_sub(facts.len() + 2);
    let examples = digest_directories(directories, root).map(|row| {
        format!("Call `repo_map` again with `path` set to one of them, such as `{row}`")
    });
    examples
        .chain(["Call `repo_map` again with `path` set to one of them".to_string()])
        .find(|sentence| sentence.len() <= room)
        .unwrap_or_else(|| "Call `repo_map` again with `path` set to one directory".to_string())
}

/// How much of another folder the rows of [`other_folders`] look at: its top
/// levels, up to a few hundred entries.
const ROWS_WALK: capabilities_core::workspace_fs::WalkOptions =
    capabilities_core::workspace_fs::WalkOptions {
        max_depth: Some(3),
        max_entries: Some(400),
        standard_filters: true,
        include_hidden: false,
        skip_names: Vec::new(),
        include_globs: Vec::new(),
        exclude_globs: Vec::new(),
        enter_worktrees: false,
    };

/// The project's folders besides the workspace root, one row each with its
/// main languages (`folder: Rust 90%, TOML 10%`), or `None` when it has none.
/// The map keeps the root's alone and its full budget; the rows are how the
/// model learns the others are there and what is in them.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn other_folders(workspace: &[std::path::PathBuf]) -> Option<String> {
    let rows: Vec<String> = workspace
        .iter()
        .skip(1)
        .map(|folder| {
            // A bounded walk: the rows are a hint at what is in a folder, on
            // every `repo_map` call, and a source may be a large tree.
            let languages = crate::tools::detect_languages::run_detect_languages_with(
                std::slice::from_ref(folder),
                None,
                &ROWS_WALK,
            )
            .data
            .map(|data| {
                data.languages
                    .iter()
                    .take(3)
                    .map(|l| format!("{} {}%", l.language, l.percent))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|languages| !languages.is_empty())
            .unwrap_or_else(|| "no recognized source languages".to_string());
            format!("{}: {languages}", folder.display())
        })
        .collect();
    (!rows.is_empty()).then(|| rows.join("\n"))
}

#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
    let limit = limit_per_pattern.unwrap_or(DEFAULT_LIMIT_PER_PATTERN);

    // Languages to scan: an explicit, non-empty filter is honoured; an absent
    // OR empty filter scans every supported language. The empty-array case
    // matters — a caller (often a weak model) that passes `languages: []` means
    // "all", not "none". The schema documents the default as all, so treating
    // `[]` as "scan nothing" silently returns file_count:0, which reads as a
    // false "no code here" (observed: a repo review concluded "no src/ tree").
    // A name that is blank (`""`, `"  "`) names nothing, so a list of only
    // those is an empty list.
    let named: Option<Vec<String>> = languages_filter.map(|names| {
        names
            .into_iter()
            .filter(|name| !name.trim().is_empty())
            .collect()
    });
    let langs: Vec<Language> = match named {
        Some(names) if !names.is_empty() => {
            let known: Vec<Language> = names
                .iter()
                .filter_map(|n| crate::search::parse_language(n))
                .collect();
            // An unknown name beside known ones is dropped. Names that are all
            // unknown would map nothing, and `file_count: 0` reads as "no code
            // here" (the same misreading as `languages: []` above), so that is
            // an error that lists the names to use.
            if known.is_empty() {
                return ToolResponse::error(
                    "unknown language",
                    crate::search::unknown_language_message(&names.join(", ")),
                );
            }
            known
        }
        _ => default_languages(),
    };

    // file → its public symbols, each a name and its line
    let mut by_file: BTreeMap<String, Vec<(String, usize)>> = BTreeMap::new();

    // Compile every pattern for all requested languages up front. The kind a
    // pattern names documents it; the map lists names and lines only.
    let all_queries: Vec<Query> = langs
        .iter()
        .flat_map(|lang| {
            language_patterns(*lang)
                .iter()
                .filter_map(|&(_kind, pattern)| Query::new(*lang, pattern).ok())
        })
        .collect();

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

    for outcome in outcomes {
        for hit in outcome.hits {
            let name = hit.captures.get("NAME").cloned().unwrap_or_default();
            by_file
                .entry(hit.file.clone())
                .or_default()
                .push((name, hit.line));
        }
    }

    // Sort symbols within each file by line number for stable output.
    for symbols in by_file.values_mut() {
        symbols.sort_by_key(|(_, line)| *line);
    }

    let files: Vec<FileSymbols> = by_file
        .into_iter()
        .map(|(file, symbols)| FileSymbols { file, symbols })
        .collect();

    let total_symbols: usize = files.iter().map(|f| f.symbols.len()).sum();
    let file_count = files.len();
    let paths = ResultPaths::new(workspace, &root);
    let fitted = fit_to_budget(&files, &paths);
    let root_name = paths.name(".");
    // Self-diagnostic for the recurring "empty repo_map" report: a code repo
    // with zero symbols is suspicious, so surface the resolved root and whether
    // the caller supplied authoritative roots as a typed caveat.
    let zero_result_reason = (total_symbols == 0).then(|| RepoMapZeroReason {
        scanned_root: root.to_string_lossy().into_owned(),
        workspace_roots_supplied: !workspace.is_empty(),
        worktrees_not_searched: not_searched(&root, workspace),
    });

    // The facts. What to do about a cap is the envelope's `next`; the one case
    // that has no `next` is a map folded whole (`ok`), whose summary says it.
    let digest_note = match (&fitted.directories, fitted.cut) {
        (Some(digest), false) => format!(" in {} directories", digest.lines().count()),
        (Some(digest), true) => {
            format!(
                "; the first {} directories are listed",
                digest.lines().count()
            )
        }
        (None, true) => format!(
            "; the first {} files are listed",
            fitted.map.lines().count()
        ),
        (None, false) => String::new(),
    };
    let capped_note = if capped {
        format!("; a pattern stopped at limit_per_pattern ({limit}), so more symbols may exist")
    } else {
        String::new()
    };
    let facts = format!("{total_symbols} symbol(s) across {file_count} file(s){digest_note}");
    let summary = match &fitted.directories {
        Some(digest) if !fitted.cut && !capped => {
            format!("{facts}. {}", narrow_in_summary(&facts, digest, &root_name))
        }
        _ => format!("{facts}{capped_note}"),
    };
    let data = RepoMapData {
        root: root.to_string_lossy().into_owned(),
        file_count,
        symbol_count: total_symbols,
        map: fitted.map,
        directories: fitted.directories,
        files: fitted.files,
        other_folders: path_arg
            .is_none()
            .then(|| other_folders(workspace))
            .flatten(),
        zero_result_reason,
    };
    if capped || fitted.cut {
        // Where to narrow to: the directories the result lists, when it lists
        // any. A narrower `path` is the remedy for both caps, and a pattern
        // that filled its limit can also be given a larger one.
        let narrow = narrow_to(data.directories.as_deref(), &root_name);
        let next = if capped {
            // At least twice the default, so a tiny limit is not doubled to
            // another tiny one.
            format!(
                "Symbols are missing: a pattern stopped at its limit of {limit} per pattern. \
                 {narrow}, or with `limit_per_pattern` {}.",
                limit.saturating_mul(2).max(2 * DEFAULT_LIMIT_PER_PATTERN)
            )
        } else {
            format!("The map is too large to list whole, so rows are missing. {narrow}.")
        };
        ToolResponse::truncated(summary, data, next)
    } else {
        ToolResponse::ok(summary, data)
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
            let short = crate::search::short_name(lang);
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

    /// A list of only blank names names no language, as an empty list does:
    /// the defaults are mapped. A blank beside a real unknown name is not
    /// listed in the error, and beside a known one it is dropped.
    #[test]
    fn blank_language_names_behave_like_an_empty_list() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.rs"), "pub fn one() {}\n").unwrap();
        let workspace = vec![tmp.path().to_path_buf()];
        let names = |v: &[&str]| Some(v.iter().map(|s| (*s).to_string()).collect::<Vec<_>>());

        for blank in [&[""][..], &["  "], &["", " \t"]] {
            let response = run_repo_map(&workspace, None, names(blank), None);
            assert_ne!(
                response.code,
                capabilities_core::ToolCode::Error,
                "{blank:?}"
            );
            assert!(
                response.data.expect("data").map.contains("a.rs"),
                "{blank:?} maps the defaults"
            );
        }

        let response = run_repo_map(&workspace, None, names(&["", "RS"]), None);
        assert!(response.data.expect("data").map.contains("a.rs"));

        let response = run_repo_map(&workspace, None, names(&[" ", "klingon"]), None);
        assert_eq!(response.code, capabilities_core::ToolCode::Error);
        let error = response.error.expect("an error");
        assert!(error.contains("klingon"), "{error}");
    }

    /// Names that are all unknown would map nothing and read as "no code
    /// here": that is an error listing the names to use. An unknown name beside
    /// a known one is still dropped.
    #[test]
    fn only_unknown_languages_are_an_error_that_lists_the_names() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.rs"), "pub fn one() {}\n").unwrap();
        let workspace = vec![tmp.path().to_path_buf()];
        let names = |v: &[&str]| Some(v.iter().map(|s| (*s).to_string()).collect::<Vec<_>>());

        let response = run_repo_map(&workspace, None, names(&["klingon", "elvish"]), None);
        assert_eq!(response.code, capabilities_core::ToolCode::Error);
        let error = response.error.expect("an error");
        assert!(error.contains("klingon, elvish"), "{error}");
        assert!(error.len() <= capabilities_core::MAX_ERROR_BYTES, "{error}");
        for name in capabilities_core::CODE_LANGUAGES {
            assert!(error.contains(name), "`{name}` missing: {error}");
        }

        let response = run_repo_map(&workspace, None, names(&["klingon", "RS"]), None);
        assert_ne!(response.code, capabilities_core::ToolCode::Error);
        assert!(response.data.expect("data").map.contains("a.rs"));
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
                crate::search::short_name(lang)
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
        // The remedy names the argument and a value to send.
        let next = capped["next"].as_str().expect("a remedy");
        assert!(next.contains("`limit_per_pattern` 400"), "{next}");
        assert!(next.contains("`path` set to one subdirectory"), "{next}");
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

    /// Write `files` under `root`, each holding `fns` public functions, so a
    /// fixture can be sized against the map budget.
    fn write_rust_files(root: &Path, files: &[&str], fns: usize) {
        for file in files {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            let body = (0..fns)
                .map(|i| format!("pub fn symbol_{i}() {{}}\n"))
                .collect::<Vec<_>>()
                .concat();
            std::fs::write(path, body).unwrap();
        }
    }

    /// The map of `root` with no per-pattern cap in the way of a fixture.
    fn map_of(root: &Path, path: Option<&str>) -> ToolResponse<RepoMapData> {
        let out = run_repo_map(&[root.to_path_buf()], path, None, Some(100_000)).to_json();
        serde_json::from_str(&out).unwrap()
    }

    /// The result paths of a scan of the workspace root (which need not exist).
    fn at_root() -> ResultPaths {
        ResultPaths::new(&[std::path::PathBuf::from("/ws")], Path::new("/ws"))
    }

    /// `files` files under `dirs` directories, each with `symbols` symbols.
    fn scan(dirs: &[&str], files: usize, symbols: usize) -> Vec<FileSymbols> {
        dirs.iter()
            .flat_map(|dir| {
                (0..files).map(move |f| FileSymbols {
                    file: format!("{dir}/file_{f}.rs"),
                    symbols: (0..symbols)
                        .map(|s| (format!("symbol_{s}"), s + 1))
                        .collect(),
                })
            })
            .collect()
    }

    /// A map that fits the budget lists its files, one row each, symbols in
    /// line order, with no digest and no `impl` rows.
    #[test]
    fn a_map_within_the_budget_lists_a_row_per_file() {
        let tmp = tempfile::tempdir().unwrap();
        write_rust_files(tmp.path(), &["a/x/one.rs", "b/two.rs"], 2);
        std::fs::write(
            tmp.path().join("b/three.rs"),
            "pub struct Thing;\nimpl Thing {}\nimpl Clone for Thing { fn clone(&self) -> Self { Thing } }\n",
        )
        .unwrap();
        let out = map_of(tmp.path(), None);
        assert_eq!(out.code, capabilities_core::ToolCode::Ok);
        let data = out.data.expect("data");
        assert_eq!(
            data.map,
            "a/x/one.rs: symbol_0:1, symbol_1:2\nb/three.rs: Thing:1\nb/two.rs: symbol_0:1, symbol_1:2"
        );
        assert_eq!((data.file_count, data.symbol_count), (3, 5));
        assert!(data.directories.is_none(), "{data:?}");
    }

    /// A map that would overflow the budget comes back as one row per
    /// directory, two levels deep, with the totals kept and `map` empty; a
    /// call narrowed to one of those directories lists its files again.
    #[test]
    fn a_map_over_the_budget_folds_into_directories() {
        let tmp = tempfile::tempdir().unwrap();
        write_rust_files(
            tmp.path(),
            &[
                "a/x/one.rs",
                "a/x/two.rs",
                "a/y/three.rs",
                "b/z/four.rs",
                "top.rs",
            ],
            250,
        );
        let out = map_of(tmp.path(), None);
        assert_eq!(
            out.code,
            capabilities_core::ToolCode::Ok,
            "{}",
            out.to_json()
        );
        // No `next` for an `ok`, so the summary says what to do: one
        // directory written out as the value to send.
        assert!(out.next.is_none());
        assert_eq!(
            out.summary,
            "1250 symbol(s) across 5 file(s) in 4 directories. Call `repo_map` again with \
             `path` set to one of them, such as `a/x`"
        );
        let data = out.data.expect("data");
        assert!(data.map.is_empty(), "{data:?}");
        assert_eq!((data.file_count, data.symbol_count), (5, 1250));
        assert_eq!(
            data.directories.as_deref(),
            Some(
                ".: 1 files, 250 symbols\na/x: 2 files, 500 symbols\na/y: 1 files, 250 symbols\n\
                 b/z: 1 files, 250 symbols"
            )
        );

        let narrowed = map_of(tmp.path(), Some("a/y")).data.expect("data");
        assert!(narrowed.directories.is_none(), "{narrowed:?}");
        assert_eq!(narrowed.map.lines().count(), 1);
        assert_eq!(narrowed.symbol_count, 250);
    }

    /// The summary is cut at `MAX_SUMMARY_BYTES`, and the only place that tells the model
    /// to call again with `path` for a map folded whole is its summary: the
    /// instruction survives long numbers, a sub-path and long directory names,
    /// and an example is never a path cut in two.
    #[test]
    fn the_folded_summary_keeps_its_instruction_within_the_cut() {
        let fits = |sentence: &str, facts: &str| {
            assert!(
                format!("{facts}. {sentence}").len() <= MAX_SUMMARY_BYTES,
                "{facts}. {sentence}"
            );
        };
        let facts = "1234567 symbol(s) across 7654321 file(s) in 1234 directories";
        let rows = "crates/agent/src/runtime: 3 files, 9 symbols";

        // The rows are already the paths to send, whatever the scanned
        // directory is.
        let at_root = narrow_in_summary(facts, rows, ".");
        assert_eq!(
            at_root,
            "Call `repo_map` again with `path` set to one of them, such as \
             `crates/agent/src/runtime`"
        );
        fits(&at_root, facts);

        let rows_below = "sdk/crates/agent/src/runtime: 3 files, 9 symbols";
        let below = narrow_in_summary(facts, rows_below, "sdk");
        assert!(
            below.ends_with("such as `sdk/crates/agent/src/runtime`"),
            "{below}"
        );
        fits(&below, facts);

        // A directory too long for the cut is not written out: the next one
        // that fits is, and with none the sentence names no example.
        let long = "d".repeat(150);
        let rows = format!("{long}: 1 files, 1 symbols\nshort: 1 files, 1 symbols");
        let skipped = narrow_in_summary(facts, &rows, ".");
        assert!(skipped.ends_with("such as `short`"), "{skipped}");
        fits(&skipped, facts);
        let rows = format!("{long}: 1 files, 1 symbols");
        let general = narrow_in_summary(facts, &rows, ".");
        assert_eq!(
            general,
            "Call `repo_map` again with `path` set to one of them"
        );
        fits(&general, facts);
        // Only the scanned directory's own row: nothing to write out, at the
        // workspace root or below it.
        for (rows, root) in [
            (".: 1 files, 1 symbols", "."),
            ("sdk: 1 files, 1 symbols", "sdk"),
        ] {
            assert_eq!(
                narrow_in_summary(facts, rows, root),
                "Call `repo_map` again with `path` set to one of them"
            );
        }

        // End to end: the summary of a real folded map holds the instruction
        // whole whatever the sub-path, and is not cut.
        let tmp = tempfile::tempdir().unwrap();
        write_rust_files(
            tmp.path(),
            &["sub/a/x/one.rs", "sub/a/y/two.rs", "sub/b/z/three.rs"],
            400,
        );
        let out = map_of(tmp.path(), Some("sub"));
        assert_eq!(
            out.code,
            capabilities_core::ToolCode::Ok,
            "{}",
            out.to_json()
        );
        assert!(out.next.is_none());
        assert!(!out.summary.ends_with('…'), "{}", out.summary);
        assert!(
            out.summary.ends_with("such as `sub/a/x`"),
            "{}",
            out.summary
        );
    }

    /// A capped map has a `next` that says what to do, so its summary keeps to
    /// the facts.
    #[test]
    fn a_capped_maps_summary_is_facts_and_its_next_says_what_to_do() {
        let tmp = tempfile::tempdir().unwrap();
        let files: Vec<String> = (0..40).map(|f| format!("only/file_{f}.rs")).collect();
        let refs: Vec<&str> = files.iter().map(String::as_str).collect();
        write_rust_files(tmp.path(), &refs, 40);
        let out = map_of(tmp.path(), None);
        assert_eq!(out.code, capabilities_core::ToolCode::Truncated);
        assert!(out
            .summary
            .starts_with("1600 symbol(s) across 40 file(s); the first "));
        assert!(!out.summary.contains("again"), "{}", out.summary);
        assert!(out
            .next
            .expect("a remedy")
            .contains("Call `repo_map` again"));

        // A pattern at its limit, with the map folded whole: the code is
        // `truncated`, and the directories are the facts.
        let tmp = tempfile::tempdir().unwrap();
        write_rust_files(tmp.path(), &["a/x/one.rs"], 5);
        let out = run_repo_map(&[tmp.path().to_path_buf()], None, None, Some(2));
        assert_eq!(out.code, capabilities_core::ToolCode::Truncated);
        assert!(
            out.summary.contains("limit_per_pattern (2)"),
            "{}",
            out.summary
        );
        assert!(!out.summary.contains("Call"), "{}", out.summary);
        assert!(out
            .next
            .expect("a remedy")
            .starts_with("Symbols are missing"));
    }

    /// When even the two-level digest overflows, one level is used.
    #[test]
    fn a_digest_too_wide_at_two_levels_folds_to_one() {
        let dirs: Vec<String> = (0..10)
            .flat_map(|d| (0..600).map(move |s| format!("d{d}/s{s}")))
            .collect();
        let refs: Vec<&str> = dirs.iter().map(String::as_str).collect();
        let fitted = fit_to_budget(&scan(&refs, 1, 1), &at_root());
        assert!(!fitted.cut);
        assert!(fitted.map.is_empty());
        let digest = fitted.directories.expect("a digest");
        assert_eq!(digest.lines().count(), 10, "{digest}");
        assert!(digest
            .lines()
            .all(|row| row.ends_with(": 600 files, 600 symbols")));
    }

    /// Everything under one directory folds to a single row, which gives the
    /// model nothing to narrow to: the file rows are cut at the budget, whole
    /// rows only, and the call is `truncated`.
    #[test]
    fn a_single_directory_too_large_to_list_is_cut_at_a_row() {
        let fitted = fit_to_budget(&scan(&["only"], 40, 40), &at_root());
        assert!(fitted.cut);
        assert!(fitted.directories.is_none());
        assert!(fitted.map.chars().count() <= MAP_BUDGET_CHARS);
        let rows: Vec<&str> = fitted.map.lines().collect();
        assert!(rows.len() > 1 && rows.len() < 40, "{}", rows.len());
        assert!(rows.iter().all(|row| row.ends_with("symbol_39:40")));

        let tmp = tempfile::tempdir().unwrap();
        let files: Vec<String> = (0..40).map(|f| format!("only/file_{f}.rs")).collect();
        let refs: Vec<&str> = files.iter().map(String::as_str).collect();
        write_rust_files(tmp.path(), &refs, 40);
        let out = map_of(tmp.path(), None);
        assert_eq!(out.code, capabilities_core::ToolCode::Truncated);
        assert!(out.summary.contains("files are listed"), "{}", out.summary);
        let next = out.next.expect("a remedy");
        assert!(next.contains("too large to list whole"), "{next}");
        assert!(next.contains("`path` set to one subdirectory"), "{next}");

        // A row of `directories` is already the `path` to send: the remedy
        // writes one row out as the value.
        let rows = "agent/src: 3 files, 9 symbols\n.: 1 files, 2 symbols";
        let at_root = narrow_to(Some(rows), ".");
        assert!(at_root.ends_with("such as `agent/src`"), "{at_root}");
        let rows = "sdk: 1 files, 2 symbols\nsdk/agent/src: 3 files, 9 symbols";
        let below = narrow_to(Some(rows), "sdk");
        assert!(below.ends_with("such as `sdk/agent/src`"), "{below}");
        // The row of the scanned directory itself is never a narrower `path`.
        for (rows, root, said) in [
            (".: 1 files, 2 symbols", ".", "one subdirectory"),
            (
                "sdk: 1 files, 2 symbols",
                "sdk",
                "one subdirectory of `sdk`",
            ),
        ] {
            let only_root = narrow_to(Some(rows), root);
            assert!(only_root.ends_with(said), "{only_root}");
        }
    }

    /// The files `names` of one directory, each with `symbols` symbols.
    fn dir_scan(dir: &str, names: &[&str], symbols: usize) -> Vec<FileSymbols> {
        names
            .iter()
            .map(|name| FileSymbols {
                file: format!("{dir}/{name}"),
                symbols: (0..symbols)
                    .map(|s| (format!("symbol_{s}"), s + 1))
                    .collect(),
            })
            .collect()
    }

    /// A folded map still names files, the largest directory first, so the
    /// model does not guess a path: the rows are whole paths as `read` takes
    /// them, and the folded text stays within the budget.
    #[test]
    fn a_folded_map_names_the_files_of_the_largest_directory_first() {
        // `small` sorts before `big` and holds fewer symbols; `big` is the
        // largest. The row text is sized to overflow the file map.
        // The scan lists files in path order, as the engine's map does.
        let mut scan = dir_scan("big/src", &["lib.rs"], 900);
        scan.extend(dir_scan("big/src/views", &["list.rs", "mod.rs"], 300));
        scan.extend(dir_scan("small/src", &["a.rs", "b.rs"], 300));
        let fitted = fit_to_budget(&scan, &at_root());
        assert!(!fitted.cut);
        assert!(fitted.map.is_empty());
        let files = fitted.files.expect("file names");
        let rows: Vec<&str> = files.lines().collect();
        // Two levels: `big/src` (its own file and `views`) and `small/src`.
        assert_eq!(
            rows,
            [
                "big/src/lib.rs, big/src/views/list.rs, big/src/views/mod.rs",
                "small/src/a.rs, small/src/b.rs"
            ]
        );
        let digest = fitted.directories.expect("a digest");
        assert!(
            digest.chars().count() + files.chars().count() <= MAP_BUDGET_CHARS,
            "{} + {}",
            digest.chars().count(),
            files.chars().count()
        );
    }

    /// The names stop at the budget, never inside a name, and start with the
    /// largest directory: the row of a directory that does not fit holds the
    /// whole names that did, and no later directory has any.
    #[test]
    fn the_file_names_stop_at_the_budget_with_whole_names() {
        // 300 files of 90-char paths in each of two directories overflow the
        // budget on their own.
        let name = |i: usize| format!("{}_{i:03}.rs", "n".repeat(70));
        let names: Vec<String> = (0..300).map(name).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut scan = dir_scan("aaa/src", &refs, 1);
        scan.extend(dir_scan("zzz/src", &refs, 2));
        let fitted = fit_to_budget(&scan, &at_root());
        assert!(!fitted.cut);
        let digest = fitted.directories.expect("a digest");
        assert_eq!(digest.lines().count(), 2, "{digest}");
        let files = fitted.files.expect("file names");
        assert!(
            digest.chars().count() + files.chars().count() <= MAP_BUDGET_CHARS,
            "{} + {}",
            digest.chars().count(),
            files.chars().count()
        );
        // `zzz` has the most symbols, so it is first and, with its 300
        // names too many for the room, the only row.
        let rows: Vec<&str> = files.lines().collect();
        assert_eq!(rows.len(), 1, "{files}");
        let listed: Vec<&str> = rows[0].split(", ").collect();
        assert!(listed.len() > 1 && listed.len() < 300, "{}", listed.len());
        for (i, listed) in listed.iter().enumerate() {
            assert_eq!(*listed, format!("zzz/src/{}", name(i)), "name {i} is cut");
        }
        // Nothing of the directory with fewer symbols appears, and the names
        // keep to their own room and not the whole budget beside the digest.
        assert!(!files.contains("aaa/"), "{files}");
        assert!(files.chars().count() <= FILE_NAMES_CHARS, "{files}");
        assert!(
            files.chars().count() + 100 > FILE_NAMES_CHARS,
            "the room is used up to a name: {}",
            files.chars().count()
        );
    }

    /// The names of a folded map are those `read` takes, and the field is
    /// serialized only when there are names; a map that fits has none.
    #[test]
    fn a_folded_map_carries_its_file_names_in_the_result() {
        let tmp = tempfile::tempdir().unwrap();
        write_rust_files(
            tmp.path(),
            &[
                "a/x/one.rs",
                "a/x/two.rs",
                "a/y/three.rs",
                "b/z/four.rs",
                "top.rs",
            ],
            250,
        );
        let out = map_of(tmp.path(), None);
        let data = out.data.expect("data");
        assert!(
            data.directories.is_some() && data.map.is_empty(),
            "{data:?}"
        );
        // `a/x` is the largest directory (two files), then the others in
        // path order, the scanned directory's own file under `.`.
        assert_eq!(
            data.files.as_deref(),
            Some("a/x/one.rs, a/x/two.rs\ntop.rs\na/y/three.rs\nb/z/four.rs")
        );

        let fitting = tempfile::tempdir().unwrap();
        write_rust_files(fitting.path(), &["a/x/one.rs", "b/two.rs"], 2);
        let raw: Value = serde_json::from_str(
            &run_repo_map(&[fitting.path().to_path_buf()], None, None, None).to_json(),
        )
        .unwrap();
        assert!(raw["data"].get("files").is_none(), "{raw}");
        assert!(raw["data"].get("directories").is_none(), "{raw}");
    }

    /// A digest too wide even at one level is cut at a row as well.
    #[test]
    fn a_digest_too_wide_at_one_level_is_cut_at_a_row() {
        let dirs: Vec<String> = (0..2000)
            .map(|d| format!("top_level_directory_{d}"))
            .collect();
        let refs: Vec<&str> = dirs.iter().map(String::as_str).collect();
        let fitted = fit_to_budget(&scan(&refs, 1, 1), &at_root());
        assert!(fitted.cut);
        let digest = fitted.directories.expect("a digest");
        assert!(digest.chars().count() <= MAP_BUDGET_CHARS);
        assert!(digest.lines().count() > 2);
        assert!(digest
            .lines()
            .all(|row| row.ends_with(": 1 files, 1 symbols")));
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

    /// An app session's worktree sits at `<repo>/.lulu/worktrees/<name>`,
    /// under the `.lulu/.gitignore` of `*` lulu writes: the map still sees the
    /// worktree's files, whether it is the workspace or a folder in it.
    #[test]
    fn a_worktree_under_the_lulu_folder_is_mapped() {
        let tmp = tempfile::tempdir().unwrap();
        let lulu = tmp.path().join(".lulu");
        std::fs::create_dir_all(&lulu).unwrap();
        std::fs::write(lulu.join(".gitignore"), "*\n").unwrap();
        let worktree = lulu.join("worktrees/x");
        std::fs::create_dir_all(worktree.join("src")).unwrap();
        std::fs::write(worktree.join(".git"), "gitdir: /nonexistent/worktrees/x\n").unwrap();
        std::fs::write(worktree.join("src/a.rs"), "pub fn one() {}\n").unwrap();
        let workspace = vec![worktree];

        for path in [None, Some("src")] {
            let data = run_repo_map(&workspace, path, None, None)
                .data
                .expect("data");
            assert!(data.map.contains("a.rs"), "{path:?}: {}", data.map);
            assert_eq!(data.symbol_count, 1, "{path:?}");
        }
    }

    /// A project of two folders: the primary's map is its own with its whole
    /// budget, and each other folder is one row naming it and its languages;
    /// a `path` maps one folder and adds none; a project of one folder has no
    /// such row.
    #[test]
    fn the_map_is_the_primarys_with_a_row_for_each_other_folder() {
        let (primary, source) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::fs::write(primary.path().join("main.rs"), "pub fn here() {}\n").unwrap();
        std::fs::write(source.path().join("lib.rs"), "pub fn there() {}\n").unwrap();
        let roots = vec![primary.path().to_path_buf(), source.path().to_path_buf()];

        let both = run_repo_map(&roots, None, None, None).data.expect("data");
        assert_eq!(both.symbol_count, 1, "the primary's map alone");
        assert!(both.map.contains("here"), "{}", both.map);
        assert!(!both.map.contains("there"), "{}", both.map);
        let rows = both.other_folders.expect("a row for the other folder");
        assert!(
            rows.starts_with(&format!("{}: ", source.path().display())),
            "{rows}"
        );
        assert!(rows.to_lowercase().contains("rust"), "{rows}");
        assert_eq!(rows.lines().count(), 1);

        // Asked for the source by its path: its own map, and no rows.
        let named = source.path().to_str().unwrap();
        let there = run_repo_map(&roots, Some(named), None, None)
            .data
            .expect("data");
        assert!(there.map.contains("there"), "{}", there.map);
        assert!(there.other_folders.is_none());

        let alone = run_repo_map(&roots[..1], None, None, None);
        let json: Value = serde_json::from_str(&alone.to_json()).unwrap();
        assert!(json["data"].get("other_folders").is_none(), "{json}");
    }
}
