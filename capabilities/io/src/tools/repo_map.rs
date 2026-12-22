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

use capabilities_core::workspace_fs::slash_spelled;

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
                    .map(|stat| format!("{} {}%", stat.language, stat.percent))
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .filter(|languages| !languages.is_empty())
            .unwrap_or_else(|| "no recognized source languages".to_string());
            format!("{}: {languages}", slash_spelled(folder))
        })
        .collect();
    (!rows.is_empty()).then(|| rows.join("\n"))
}

pub fn run_repo_map(
    workspace: &[std::path::PathBuf],
    path_arg: Option<&str>,
    languages_filter: Option<Vec<String>>,
    limit_per_pattern: Option<usize>,
) -> ToolResponse<RepoMapData> {
    let root = match crate::tools::resolve_path_in(workspace, path_arg) {
        Ok(root) => root,
        Err(error) => return ToolResponse::error("repo_map path error", error.to_string()),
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

    let scanned = symbols_by_file(&langs, &root, limit);
    map_answer(scanned, limit, &root, workspace, path_arg)
}

/// What [`symbols_by_file`] found: each file's public symbols, and whether a
/// pattern filled its limit, so that symbols may be missing.
struct ScannedSymbols {
    files: Vec<FileSymbols>,
    capped: bool,
}

/// The public symbols of the files under `root` in `langs`, by file, each
/// file's in line order, at most `limit` hits a pattern.
fn symbols_by_file(langs: &[Language], root: &Path, limit: usize) -> ScannedSymbols {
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
    let options = SearchOptions {
        text_budget: 64,
        limit: Some(limit),
        ..SearchOptions::default()
    };

    let outcomes = search_all(&query_refs, root, &options);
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
    ScannedSymbols { files, capped }
}

/// The map of what was scanned, with its notes: the summary, the data, and
/// what to do when a cap left something out.
fn map_answer(
    scanned: ScannedSymbols,
    limit: usize,
    root: &Path,
    workspace: &[std::path::PathBuf],
    path_arg: Option<&str>,
) -> ToolResponse<RepoMapData> {
    let ScannedSymbols { files, capped } = scanned;
    let total_symbols: usize = files.iter().map(|file| file.symbols.len()).sum();
    let file_count = files.len();
    let paths = ResultPaths::new(workspace, root);
    let fitted = fit_to_budget(&files, &paths);
    let root_name = paths.name(".");
    // Self-diagnostic for the recurring "empty repo_map" report: a code repo
    // with zero symbols is suspicious, so surface the resolved root and whether
    // the caller supplied authoritative roots as a typed caveat.
    let zero_result_reason = (total_symbols == 0).then(|| RepoMapZeroReason {
        scanned_root: slash_spelled(root),
        workspace_roots_supplied: !workspace.is_empty(),
        worktrees_not_searched: not_searched(root, workspace),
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
        root: slash_spelled(root),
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
mod tests;
