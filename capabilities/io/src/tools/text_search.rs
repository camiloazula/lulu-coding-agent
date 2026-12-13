//! The `text_search` tool implementation. Plain text/regex content search
//! powered by ripgrep's engine (`grep-searcher` + `grep-regex`) over
//! [`crate::search`], respecting .gitignore. The schema and wiring live with
//! the `#[tool] text_search` method in `capability.rs`.

use serde::{Deserialize, Serialize};
use tool_macro::ToolResult;

use std::path::Path;

use crate::response::ToolResponse;
use crate::search::{text_search, TextSearchOptions, TextSearchOutcome};
use crate::tools::result_paths::ResultPaths;
use crate::tools::worktrees::not_searched;

#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "The scope a `text_search` actually ran under — the inputs that decided a\n\
                   zero-hit outcome. Replaces the free-prose `note`: a zero from this engine\n\
                   is routinely misread as \"the symbol isn't here\" when the real cause is a\n\
                   glob, a sub-path, or .gitignore, so we surface those facts as typed fields."
)]
pub(crate) struct TextSearchScope {
    #[field(description = "The directory/file actually searched, after path resolution.")]
    pub scanned_root: String,
    #[field(
        description = "Every folder the search ran in, the workspace root first, when the \
                       project has folders besides it and no `path` narrowed the search. A zero \
                       says nothing of a folder not listed here."
    )]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    #[field(description = "Effective include globs. Absent when there are none (all files).")]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub globs: Vec<String>,
    #[field(description = "Effective exclude globs. Absent when there are none.")]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    #[field(
        description = "True when the search was narrowed (a `path`, or a glob the engine was\n\
                       given) — the model should search again without `path` before concluding\n\
                       absence."
    )]
    pub narrowed: bool,
    #[field(
        description = "Always true for this engine: it respects .gitignore, so\n\
                       gitignored/generated files are invisible here. A standing caveat, made\n\
                       explicit rather than implied."
    )]
    pub gitignore_respected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
#[schemars(
    description = "Typed payload for the `text_search` tool. Replaces the former ad-hoc JSON;\n\
                   the zero-hit caveat is the structured [`TextSearchScope`]."
)]
pub(crate) struct TextSearchData {
    #[field(
        description = "The matching lines, up to the hit limit, one a line: `file:line: text`, \
                       the text without its indentation; `file:line [test]: text` when the line \
                       sits in test code. The file is written as the path `read` takes: relative \
                       to the primary workspace root when the file is under it, absolute \
                       otherwise. Read the file at that line with `read` when a hit needs more."
    )]
    pub hits: String,
    #[field(
        description = "Number of hits in `hits`. It is every matching line only when \
                       `truncated` is false; otherwise `total` is."
    )]
    pub count: usize,
    #[field(
        description = "Every matching line in the files searched. Present only when `truncated` \
                       is true: the search counts past its hit limit and keeps no line there."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total: Option<usize>,
    #[field(
        description = "`true` when more lines matched than `hits` holds; the envelope's `code` \
                       is `truncated` then, and its `next` names the directories or files the \
                       matches are in, to narrow `path` to. Always present, because a \
                       completeness check (grounding's count claim) needs to know whether \
                       `count` is every match."
    )]
    pub truncated: bool,
    #[field(description = "Number of files searched.")]
    pub files_scanned: usize,
    #[field(
        description = "Present only when the search ran in more than one folder of the project \
                       (no `path`, and the project has folders besides the workspace root): \
                       each folder with the number of lines that matched in it, as \
                       `folder: N`, the workspace root first. The folders after it are written \
                       as absolute paths, as are the files in them in `hits`."
    )]
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folders: Vec<String>,
    #[field(
        description = "Present only when `count == 0`: the directory and the .gitignore rule \
                       that decided the empty result. A zero is not proof the text is absent: \
                       when `narrowed` is true, search again without `path` before concluding."
    )]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub zero_result_scope: Option<TextSearchScope>,
    #[field(
        description = "Set when `pattern` looks like a shell command (e.g. `ls -R`, `find .`) —\n\
                       a weak model reaching for the shell and mis-using content-search. The\n\
                       hint redirects it to the right tool. The search still runs regardless."
    )]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shell_command_hint: Option<String>,
    #[field(
        description = "Present only when `count == 0`, `regex` is false and `pattern` carries regex\n\
                       syntax (`|` alternation, `.*`, `\\b`, a leading `^` or a trailing `$`): those\n\
                       characters were looked for literally, so the zero says nothing about the\n\
                       terms between them. Resend with `regex` true, writing alternation as a bare\n\
                       `a|b` (the regex syntax is Rust's, where grep's `\\|` is a literal pipe), or\n\
                       search one plain term at a time."
    )]
    #[serde(skip_serializing_if = "Option::is_none")]
    pub literal_pattern_hint: Option<String>,
    #[field(
        description = "Present only when `count == 0` and the folder searched holds other \
                       checkouts of this repository (git worktrees), which a search never goes \
                       into: they were not searched, so the zero says nothing of them. Names \
                       them; set `path` to one to search it."
    )]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktrees_not_searched: Option<String>,
}

/// A redirect hint when `pattern`'s first token is a shell command, else `None`.
/// `text_search` searches file *contents*, so a pattern that starts with one
/// of the shared inspection commands (plus the two stream editors a model
/// types when it means "search and transform") is almost always a tool mix-up.
fn shell_command_hint(pattern: &str) -> Option<String> {
    let first = pattern.split_whitespace().next()?;
    let looks_like_shell = capabilities_core::SHELL_INSPECTION_COMMANDS.contains(&first)
        || matches!(first, "sed" | "awk");
    looks_like_shell.then(|| {
        "this pattern looks like a shell command, but text_search searches file CONTENTS, not \
         the shell. To list a directory's files, call the `read` tool with a directory path; \
         to find text, pass only the search term."
            .to_string()
    })
}

/// A hint when a literal search found nothing and `pattern` carries syntax that
/// only means something as a regular expression: `grep`'s `\|` alternation, `|`,
/// a `.*`/`.+` wildcard, a `\b`/`\w`/`\d`/`\s` class, a leading `^` or a trailing
/// `$`. Matched literally those characters can only hit text that contains
/// them, so the zero is a syntax mix-up (a model typing `grep` into a tool whose
/// pattern is literal by default), not absence. Only a zero earns the hint: a
/// literal that did match (`||`, `|x|`) was what the caller meant.
fn literal_pattern_hint(pattern: &str) -> Option<String> {
    // `|` covers grep's `\|` too.
    let has_regex_syntax = pattern.contains('|')
        || pattern.contains(".*")
        || pattern.contains(".+")
        || ["\\b", "\\w", "\\d", "\\s"]
            .iter()
            .any(|class| pattern.contains(class))
        || pattern.starts_with('^')
        || pattern.ends_with('$');
    has_regex_syntax.then(|| {
        "the pattern was matched as literal text, so `|`, `.*`, `\\b`, `^` and `$` in it were \
         looked for as those exact characters. For alternation, wildcards or anchors set `regex` \
         true and write alternation as a bare `a|b` (Rust regex syntax: grep's `\\|` is a literal \
         pipe there too); or search one plain term at a time."
            .to_string()
    })
}

/// Ceilings on the model-chosen `limit` and `context`: a huge hit list or a
/// hundred context lines per hit just bloats the result the model then
/// reads back (and the memory it took to build).
pub(crate) const MAX_HITS: usize = 500;
pub(crate) const MAX_CONTEXT_LINES: usize = 20;
const DEFAULT_HITS: usize = 200;

/// Resolved arguments for [`run_text_search_in`] — the schema-shaped `TextSearchArgs`
/// in `capability.rs` is decoded and defaulted into this borrowed form. Grouped into a
/// struct to keep the call under the argument-count lint.
pub(crate) struct TextSearchArgsRef<'a> {
    pub(crate) pattern: &'a str,
    pub(crate) regex: bool,
    pub(crate) case_insensitive: bool,
    pub(crate) whole_word: bool,
    pub(crate) context: Option<usize>,
    pub(crate) include_globs: Vec<String>,
    pub(crate) exclude_globs: Vec<String>,
    pub(crate) path_arg: Option<&'a str>,
    pub(crate) limit: Option<usize>,
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn run_text_search_in(
    workspace: &[std::path::PathBuf],
    args: TextSearchArgsRef<'_>,
) -> ToolResponse<TextSearchData> {
    if args.pattern.is_empty() {
        return ToolResponse::error("empty pattern", "empty pattern");
    }
    // With no `path`, every folder of the project: the workspace root first.
    let roots = match crate::tools::search_roots(workspace, args.path_arg) {
        Ok(r) => r,
        Err(e) => return ToolResponse::error("text_search path error", e),
    };
    let limit = args.limit.unwrap_or(DEFAULT_HITS).min(MAX_HITS);
    let mut opts = TextSearchOptions {
        regex: args.regex,
        case_insensitive: args.case_insensitive,
        whole_word: args.whole_word,
        context: args.context.unwrap_or(0).min(MAX_CONTEXT_LINES),
        include_globs: args.include_globs,
        exclude_globs: args.exclude_globs,
        limit: Some(limit),
        ..TextSearchOptions::default()
    };
    // A shell-command-shaped pattern is almost always a tool mix-up (the model
    // wanting `ls`/`find`); attach a redirect hint but still run the search.
    let hint = shell_command_hint(args.pattern);
    // A folder after the first searches with what is left of the limit; past
    // it the folder's matches are counted and not kept.
    let mut searched: Vec<Searched> = Vec::new();
    for root in &roots {
        let kept: usize = searched.iter().map(|done| done.outcome.hits.len()).sum();
        opts.limit = Some(limit.saturating_sub(kept));
        match text_search(args.pattern, root, &opts) {
            Ok(outcome) => searched.push(Searched {
                paths: ResultPaths::new(workspace, root),
                outcome,
            }),
            Err(e) => {
                return ToolResponse::error(
                    "text_search failed",
                    format!("text_search failed: {e}"),
                )
            }
        }
    }
    // A path arg means we searched a sub-path, not the workspace root — one
    // of the kinds of narrowing the zero-hit scope warns about.
    let sub_path = args.path_arg.is_some();
    let mut out = format_text_search_folders(&searched, &opts, sub_path, hint);
    // A literal search that found nothing while the pattern reads as a regex:
    // say so, beside the scope, so the next call fixes the syntax instead of
    // concluding the text is absent.
    if let Some(data) = out.data.as_mut() {
        if data.count == 0 && !data.truncated && !opts.regex {
            data.literal_pattern_hint = literal_pattern_hint(args.pattern);
        }
        if data.count == 0 && !data.truncated {
            let named: Vec<String> = roots
                .iter()
                .filter_map(|root| not_searched(root, workspace))
                .collect();
            data.worktrees_not_searched = (!named.is_empty()).then(|| named.join(" "));
        }
    }
    out
}

/// One folder a search ran in, with what it found and how a path in it is
/// written.
pub(crate) struct Searched {
    pub(crate) paths: ResultPaths,
    pub(crate) outcome: TextSearchOutcome,
}

/// [`format_text_search_hits`] of a search that ran in one folder, and of one
/// that ran in several (the project's, with no `path`): the hits of each
/// folder in turn, a total for each folder, and a zero that names every
/// folder it searched.
fn format_text_search_folders(
    searched: &[Searched],
    opts: &TextSearchOptions,
    sub_path: bool,
    shell_command_hint: Option<String>,
) -> ToolResponse<TextSearchData> {
    let [only] = searched else {
        return format_across_folders(searched, opts, sub_path, shell_command_hint);
    };
    format_text_search_hits(
        &only.outcome,
        &only.paths,
        opts,
        sub_path,
        shell_command_hint,
    )
}

/// The result of a search in several folders: what [`format_text_search_hits`]
/// says of one, with the lines of each folder after the last, its matches
/// counted as the folders' sum, `folders` giving each folder's own count, and
/// a capped result's `next` naming the folders to narrow to.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn format_across_folders(
    searched: &[Searched],
    opts: &TextSearchOptions,
    sub_path: bool,
    shell_command_hint: Option<String>,
) -> ToolResponse<TextSearchData> {
    let with_context = searched
        .iter()
        .flat_map(|s| &s.outcome.hits)
        .any(|h| !h.before.is_empty() || !h.after.is_empty());
    let mut cfg_test_cache: std::collections::HashMap<String, Option<usize>> =
        std::collections::HashMap::new();
    let mut lines: Vec<String> = Vec::new();
    for folder in searched {
        push_hit_lines(
            &folder.outcome,
            &folder.paths,
            with_context,
            &mut cfg_test_cache,
            &mut lines,
        );
    }
    let count: usize = searched.iter().map(|s| s.outcome.hits.len()).sum();
    let total: usize = searched
        .iter()
        .map(|s| s.outcome.matches.max(s.outcome.hits.len()))
        .sum();
    let truncated = total > count;
    let files_scanned: usize = searched.iter().map(|s| s.outcome.files_scanned).sum();
    let named = |folder: &Searched| folder.paths.root().to_string_lossy().into_owned();
    let folders: Vec<String> = searched
        .iter()
        .map(|folder| {
            let lines = folder.outcome.matches.max(folder.outcome.hits.len());
            format!("{}: {lines}", named(folder))
        })
        .collect();
    let zero_result_scope = (total == 0).then(|| {
        let mut scope = zero_hit_scope(searched[0].paths.root(), opts, sub_path);
        scope.folders = searched.iter().map(named).collect();
        scope
    });
    let summary = if truncated {
        format!(
            "the first {count} of {total} hit(s), {files_scanned} file(s) searched in {} folders",
            searched.len()
        )
    } else {
        format!(
            "{count} hit(s) across {files_scanned} file(s) in {} folders",
            searched.len()
        )
    };
    let data = TextSearchData {
        hits: lines.join("\n"),
        count,
        total: truncated.then_some(total),
        truncated,
        files_scanned,
        folders,
        zero_result_scope,
        shell_command_hint,
        literal_pattern_hint: None,
        worktrees_not_searched: None,
    };
    if truncated {
        ToolResponse::truncated(summary, data, narrow_next_folders(count, total, searched))
    } else {
        ToolResponse::ok(summary, data)
    }
}

/// A capped search of several folders: the folders the matching lines are in
/// are the places to narrow to, as values for `path`, each with its number of
/// lines. A folder that holds every match is narrowed as a search of it alone
/// is.
fn narrow_next_folders(count: usize, total: usize, searched: &[Searched]) -> String {
    let holding: Vec<&Searched> = searched
        .iter()
        .filter(|folder| folder.outcome.matches > 0)
        .collect();
    if let [only] = holding.as_slice() {
        return narrow_next(count, total, &only.outcome.by_file, &only.paths);
    }
    let shown = format!("`hits` holds the first {count} of {total} matching lines.");
    let (before, after) = (
        " To see the others, call `text_search` again with the same `pattern` and `path` set to \
         one of these folders, each with its number of matching lines: ",
        ". Or use a `pattern` that matches less.",
    );
    let mut listed: Vec<(String, usize)> = holding
        .iter()
        .map(|folder| {
            (
                folder.paths.root().to_string_lossy().into_owned(),
                folder.outcome.matches,
            )
        })
        .collect();
    // Most lines first; the folders' order (the workspace root first) keeps
    // equal ones.
    listed.sort_by_key(|place| std::cmp::Reverse(place.1));
    let items: Vec<String> = listed
        .iter()
        .map(|(folder, lines)| format!("`{folder}` ({lines})"))
        .collect();
    format!("{shown}{before}{}{after}", items.join(", "))
}

/// The lines of `outcome`'s hits, written as `file:line: text` after those in
/// `lines`: a rule between hits when there is context around them.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn push_hit_lines(
    outcome: &TextSearchOutcome,
    paths: &ResultPaths,
    with_context: bool,
    cfg_test_cache: &mut std::collections::HashMap<String, Option<usize>>,
    lines: &mut Vec<String>,
) {
    for h in &outcome.hits {
        if with_context && !lines.is_empty() {
            lines.push("--".to_string());
        }
        let file = paths.name(&h.file);
        let context = |c: &crate::search::ContextLine| format!("{file}-{}- {}", c.line, c.text);
        lines.extend(h.before.iter().map(context));
        // Inline the test/production fact so the model needn't infer it. The
        // file is opened from where the engine found it.
        let marker = if paths.is_test_context(&h.file, h.line, cfg_test_cache) {
            " [test]"
        } else {
            ""
        };
        // A hit on its own needs no indentation; around context it shows
        // where the match sits.
        let text = if with_context {
            h.text.as_str()
        } else {
            h.text.trim_start()
        };
        lines.push(format!("{file}:{}{marker}: {text}", h.line));
        lines.extend(h.after.iter().map(context));
    }
}

/// Render the hits, plus — on a zero-hit result — a structured
/// `zero_result_scope` that echoes the inputs which actually decided the
/// outcome (resolved root, effective globs, whether the search was narrowed,
/// the standing gitignore caveat). A zero from `text_search` is routinely
/// misread as "the symbol isn't here" when the real cause is a glob, a
/// sub-path, or gitignore. Every file the result names is written as the path
/// the file tools take ([`ResultPaths`]); `sub_path` is whether the call gave
/// a `path`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn format_text_search_hits(
    outcome: &TextSearchOutcome,
    paths: &ResultPaths,
    opts: &TextSearchOptions,
    sub_path: bool,
    shell_command_hint: Option<String>,
) -> ToolResponse<TextSearchData> {
    let hits = &outcome.hits;
    // Cache the first-`#[cfg(test)]` line per file so a file is read at most
    // once across all its hits (rule 3 of the shared test-context check).
    let mut cfg_test_cache: std::collections::HashMap<String, Option<usize>> =
        std::collections::HashMap::new();
    let with_context = hits
        .iter()
        .any(|h| !h.before.is_empty() || !h.after.is_empty());
    let mut lines: Vec<String> = Vec::new();
    push_hit_lines(
        outcome,
        paths,
        with_context,
        &mut cfg_test_cache,
        &mut lines,
    );

    let count = hits.len();
    // The search counts past its limit, so a capped result is one where more
    // lines matched than were kept: exactly `limit` matches is a whole result.
    let total = outcome.matches.max(count);
    let truncated = total > count;
    // The scope explains a search that matched nothing, not one that kept
    // nothing of what it matched.
    let zero_result_scope = (total == 0).then(|| zero_hit_scope(paths.root(), opts, sub_path));
    let summary = if truncated {
        format!(
            "the first {count} of {total} hit(s), {} file(s) searched",
            outcome.files_scanned
        )
    } else {
        format!("{count} hit(s) across {} file(s)", outcome.files_scanned)
    };
    let data = TextSearchData {
        hits: lines.join("\n"),
        count,
        total: truncated.then_some(total),
        truncated,
        files_scanned: outcome.files_scanned,
        folders: Vec::new(),
        zero_result_scope,
        shell_command_hint,
        literal_pattern_hint: None,
        worktrees_not_searched: None,
    };
    if truncated {
        let next = narrow_next(count, total, &outcome.by_file, paths);
        ToolResponse::truncated(summary, data, next)
    } else {
        ToolResponse::ok(summary, data)
    }
}

/// The most places a capped result's `next` names.
const MAX_NARROW_PLACES: usize = 6;

/// A capped search's `next`: where the matching lines are, as values for
/// `path`, so the next call is a narrower search and not the same one again.
/// The tool has no hit limit or glob argument on purpose (a weak model mixed
/// them up with `path`), so `path` and `pattern` are what it can change.
/// `by_file` is as the engine counts it, relative to the search root; each
/// place is written as a `path` the call can send as it stands.
fn narrow_next(
    count: usize,
    total: usize,
    by_file: &[(String, usize)],
    paths: &ResultPaths,
) -> String {
    let shown = format!("`hits` holds the first {count} of {total} matching lines.");
    let places = narrow_places(by_file);
    // One file holds them all (the search of one file is that case): no
    // narrower `path` exists, so the file is read, or the pattern says more.
    if places.len() < 2 {
        let file = match by_file.first() {
            Some((file, _)) if by_file.len() == 1 => paths.name(file),
            _ => String::new(),
        };
        return if file.is_empty() {
            format!("{shown} Call `text_search` again with a `pattern` that matches less.")
        } else {
            format!(
                "{shown} They are all in `{file}`: `read` that file by line range, or call \
                 `text_search` again with a `pattern` that matches less."
            )
        };
    }
    let (before, after) = (
        " To see the others, call `text_search` again with the same `pattern` and `path` set to \
         one of these, each with its number of matching lines: ",
        ". Or use a `pattern` that matches less.",
    );
    // As many places as fit whole: the envelope cuts a longer `next`, and a
    // path cut in two is one a model may send. `, and 9999 more` is the room
    // the count of the rest may take.
    let room = capabilities_core::MAX_NEXT_BYTES
        .saturating_sub(shown.len() + before.len() + after.len() + ", and 9999 more".len());
    let mut listed = String::new();
    let mut named = 0;
    for (place, lines) in places.iter().take(MAX_NARROW_PLACES) {
        let item = format!("`{}` ({lines})", paths.name(place));
        let joined = if named == 0 { 0 } else { ", ".len() };
        if listed.len() + joined + item.len() > room {
            break;
        }
        if named > 0 {
            listed.push_str(", ");
        }
        listed.push_str(&item);
        named += 1;
    }
    if named == 0 {
        // Not one place fits (a very long `path`): the pattern is what is left.
        return format!("{shown} Call `text_search` again with a `pattern` that matches less.");
    }
    let more = match places.len() - named {
        0 => String::new(),
        left => format!(", and {left} more"),
    };
    format!("{shown}{before}{listed}{more}{after}")
}

/// The places the matching lines are in, most lines first: the directories
/// (or files) one level under the deepest directory that holds every match,
/// so that each is a narrower `path` than the one searched. Fewer than two
/// places means one file holds every match.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn narrow_places(by_file: &[(String, usize)]) -> Vec<(String, usize)> {
    let parts: Vec<Vec<&str>> = by_file
        .iter()
        .map(|(file, _)| {
            file.split(['/', '\\'])
                .filter(|part| !part.is_empty())
                .collect()
        })
        .collect();
    let Some(first) = parts.first() else {
        return Vec::new();
    };
    // The components every file shares, never a whole file path.
    let mut shared = first.len().saturating_sub(1);
    for file in &parts {
        let same = first
            .iter()
            .zip(file.iter())
            .take_while(|(a, b)| a == b)
            .count();
        shared = shared.min(same).min(file.len().saturating_sub(1));
    }
    let mut sums: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for (file, (_, lines)) in parts.iter().zip(by_file) {
        let place = file[..=shared.min(file.len().saturating_sub(1))].join("/");
        *sums.entry(place).or_default() += lines;
    }
    let mut places: Vec<(String, usize)> = sums.into_iter().collect();
    // Most lines first; the map's order keeps equal ones by name.
    places.sort_by_key(|place| std::cmp::Reverse(place.1));
    places
}

/// Build the structured zero-hit scope: resolved root, effective globs, whether
/// the search was narrowed (so the model knows to widen before concluding
/// absence), and the always-on gitignore caveat — a missing match in this
/// engine very often means the file is gitignored or generated, not absent.
fn zero_hit_scope(root: &Path, opts: &TextSearchOptions, sub_path: bool) -> TextSearchScope {
    let narrowed = sub_path || !opts.include_globs.is_empty() || !opts.exclude_globs.is_empty();
    TextSearchScope {
        scanned_root: root.to_string_lossy().into_owned(),
        folders: Vec::new(),
        globs: opts.include_globs.clone(),
        exclude: opts.exclude_globs.clone(),
        narrowed,
        gitignore_respected: true,
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;
    use serde_json::{json, Value};
    use std::path::Path;

    fn workspace_dirs() -> Vec<std::path::PathBuf> {
        vec![Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("crate parent")
            .parent()
            .expect("workspace parent")
            .to_path_buf()]
    }

    /// Build args for `run_text_search` with everything but pattern/path/limit
    /// at its default — keeps the call sites in these tests terse.
    fn ts_args<'a>(
        pattern: &'a str,
        regex: bool,
        path_arg: Option<&'a str>,
    ) -> TextSearchArgsRef<'a> {
        TextSearchArgsRef {
            pattern,
            regex,
            case_insensitive: false,
            whole_word: false,
            context: None,
            include_globs: Vec::new(),
            exclude_globs: Vec::new(),
            path_arg,
            limit: None,
        }
    }

    /// A model-chosen `limit`/`context` is clamped to the ceilings: a search
    /// for something that occurs thousands of times returns at most
    /// `MAX_HITS`, each with at most `MAX_CONTEXT_LINES` lines either side.
    #[test]
    fn limit_and_context_are_clamped() {
        let mut args = ts_args("fn ", false, Some("capabilities/io"));
        args.limit = Some(1_000_000);
        args.context = Some(1_000);
        let out = run_text_search_in(&workspace_dirs(), args);
        let data = out.data.expect("hits");
        assert!(data.count > 0);
        assert!(data.count <= MAX_HITS, "{} hits", data.count);
        assert!(data
            .hits
            .split("\n--\n")
            .all(|group| group.lines().count() <= 2 * MAX_CONTEXT_LINES + 1));
    }

    /// A search that stops at its limit says so, so a checker never takes the
    /// capped count for the total; one that ends early does not.
    #[test]
    fn a_search_stopped_at_its_limit_is_marked_truncated() {
        let mut capped = ts_args("fn ", false, Some("capabilities/io"));
        capped.limit = Some(2);
        let out = run_text_search_in(&workspace_dirs(), capped);
        assert_eq!(out.code, capabilities_core::ToolCode::Truncated);
        // The remedy names places under the `path` that was searched, each a
        // `path` the next call can send as it stands.
        let next = out
            .next
            .clone()
            .expect("a capped search says what to do next");
        assert!(next.contains("`capabilities/io/src` ("), "{next}");
        assert!(next.contains("`capabilities/io/tests` ("), "{next}");
        let data = out.data.expect("hits");
        assert_eq!(data.count, 2);
        assert!(data.truncated);
        let total = data.total.expect("a capped search counts every match");
        assert!(total > 2, "{total}");
        assert!(next.contains(&format!("first 2 of {total}")), "{next}");

        let whole = ts_args("MAX_CONTEXT_LINES: usize", false, Some("capabilities/io"));
        let out = run_text_search_in(&workspace_dirs(), whole);
        assert_eq!(out.code, capabilities_core::ToolCode::Ok);
        let data = out.data.expect("hits");
        assert!(data.count > 0);
        assert!(!data.truncated);
        assert_eq!(data.total, None);
    }

    /// A search that finds exactly its limit is whole: nothing was left out,
    /// so it is `ok` and has no remedy.
    #[test]
    fn a_search_that_finds_exactly_its_limit_is_whole() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.txt"), "needle\nneedle\n").unwrap();
        let mut args = ts_args("needle", false, None);
        args.limit = Some(2);
        let out = run_text_search_in(&[tmp.path().to_path_buf()], args);
        assert_eq!(out.code, capabilities_core::ToolCode::Ok);
        assert_eq!(out.next, None);
        assert!(!out.data.expect("hits").truncated);
    }

    /// A linked worktree nested in the workspace is another checkout of the
    /// same repository: its copy of a match is not a second hit, unless the
    /// search names the worktree.
    #[test]
    fn a_nested_linked_worktree_is_searched_only_when_named() {
        let tmp = tempfile::tempdir().unwrap();
        let worktree = tmp.path().join("copies/one");
        std::fs::create_dir_all(&worktree).unwrap();
        // The workspace is a repository, and `copies/one` its linked worktree.
        let admin = tmp.path().join(".git/worktrees/one");
        std::fs::create_dir_all(&admin).unwrap();
        std::fs::write(admin.join("commondir"), "../..\n").unwrap();
        std::fs::write(
            admin.join("gitdir"),
            format!("{}\n", worktree.join(".git").display()),
        )
        .unwrap();
        std::fs::write(worktree.join(".git"), "gitdir: ../../.git/worktrees/one\n").unwrap();
        std::fs::write(worktree.join("copy.txt"), "needle\n").unwrap();
        std::fs::write(tmp.path().join("main.txt"), "needle\n").unwrap();
        let ws = [tmp.path().to_path_buf()];

        let out = run_text_search_in(&ws, ts_args("needle", false, None));
        let data = out.data.expect("hits");
        assert_eq!(data.count, 1, "{}", data.hits);
        assert!(data.hits.contains("main.txt"), "{}", data.hits);
        assert!(!data.hits.contains("copy.txt"), "{}", data.hits);

        let out = run_text_search_in(&ws, ts_args("needle", false, Some("copies/one")));
        let data = out.data.expect("hits");
        assert_eq!(data.count, 1, "{}", data.hits);
        assert!(data.hits.contains("copy.txt"), "{}", data.hits);
    }

    fn files(counts: &[(&str, usize)]) -> Vec<(String, usize)> {
        counts
            .iter()
            .map(|(file, lines)| ((*file).to_string(), *lines))
            .collect()
    }

    /// The places to narrow to are one level under the deepest directory that
    /// holds every match, most matching lines first.
    #[test]
    fn the_places_to_narrow_to_split_the_matches() {
        let spread = files(&[
            ("sdk/agent/src/a.rs", 3),
            ("clients/cli/b.rs", 10),
            ("sdk/model/c.rs", 4),
            ("README.md", 1),
        ]);
        assert_eq!(
            narrow_places(&spread),
            files(&[("clients", 10), ("sdk", 7), ("README.md", 1)])
        );
        // Every match under one directory: the split is inside it.
        let deep = files(&[
            ("sdk/agent/src/a.rs", 3),
            ("sdk/agent/tests/b.rs", 2),
            ("sdk/agent/src/c.rs", 1),
        ]);
        assert_eq!(
            narrow_places(&deep),
            files(&[("sdk/agent/src", 4), ("sdk/agent/tests", 2)])
        );
        // Files side by side are places too: `path` takes a file.
        let flat = files(&[("src/a.rs", 5), ("src/b.rs", 9)]);
        assert_eq!(
            narrow_places(&flat),
            files(&[("src/b.rs", 9), ("src/a.rs", 5)])
        );
        // One file is no split.
        assert_eq!(narrow_places(&files(&[("src/a.rs", 5)])).len(), 1);
        assert!(narrow_places(&[]).is_empty());
    }

    /// The result paths of a search of `root`, in a workspace whose primary
    /// root is `primary` (neither has to exist).
    fn paths(primary: &str, root: &str) -> ResultPaths {
        ResultPaths::new(&[std::path::PathBuf::from(primary)], Path::new(root))
    }

    /// The remedy is the next call: the places as `path` values the tools
    /// take as they stand, and no more of them than a model can read.
    #[test]
    fn a_capped_search_names_where_the_rest_is() {
        let spread = files(&[("agent/a.rs", 300), ("model/b.rs", 100)]);
        // A search of `sdk`: its places are named from the workspace root.
        let next = narrow_next(200, 400, &spread, &paths("/ws", "/ws/sdk"));
        assert!(next.starts_with("`hits` holds the first 200 of 400 matching lines."));
        assert!(
            next.contains("`sdk/agent` (300), `sdk/model` (100)"),
            "{next}"
        );
        // At the workspace root the places need no prefix.
        let at_root = paths("/ws", "/ws");
        let next = narrow_next(200, 400, &spread, &at_root);
        assert!(next.contains("`agent` (300), `model` (100)"), "{next}");
        // Beyond the workspace they are absolute.
        let next = narrow_next(200, 400, &spread, &paths("/ws", "/other/sdk"));
        assert!(
            next.contains("`/other/sdk/agent` (300), `/other/sdk/model` (100)"),
            "{next}"
        );

        // More places than fit: the first few, and how many are left.
        let many: Vec<(String, usize)> = (0..9).map(|d| (format!("d{d}/f.rs"), 50)).collect();
        let next = narrow_next(200, 450, &many, &at_root);
        assert_eq!(next.matches("` (50)").count(), MAX_NARROW_PLACES, "{next}");
        assert!(next.contains(", and 3 more"), "{next}");
        assert!(next.len() < 600, "{}", next.len());
    }

    /// The envelope cuts a `next` over its budget, and a path cut in two is
    /// one a model may send: long places are dropped whole, and the count of
    /// the rest and the last sentence are kept.
    #[test]
    fn long_places_are_dropped_whole_and_never_cut() {
        let deep = "src/main/java/com/acme/billing/service/impl";
        let long: Vec<(String, usize)> = (0..9)
            .map(|n| (format!("{deep}/InvoiceServiceNumber{n}Impl.java"), 90 - n))
            .collect();
        let beyond = paths("/ws", "/Users/someone/Development/project/modules");
        let next = narrow_next(200, 765, &long, &beyond);
        assert!(
            next.len() <= capabilities_core::MAX_NEXT_BYTES,
            "{}",
            next.len()
        );
        let named = next.matches("Impl.java` (").count();
        assert!((1..MAX_NARROW_PLACES).contains(&named), "{named}: {next}");
        assert!(
            next.contains(&format!(", and {} more", 9 - named)),
            "{next}"
        );
        assert!(
            next.ends_with("Or use a `pattern` that matches less."),
            "{next}"
        );

        // A `path` so long that no place fits leaves the pattern.
        let endless = format!("/ws/{}", "d/".repeat(300));
        let next = narrow_next(200, 765, &long, &paths("/ws", &endless));
        assert!(!next.contains("`path` set to"), "{next}");
        assert!(next.contains("a `pattern` that matches less"), "{next}");
    }

    /// A search told to keep nothing still matched: it is capped, and the
    /// notes for a search that matched nothing stay off it.
    #[test]
    fn a_search_that_kept_nothing_of_its_matches_is_not_a_zero() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a.txt"), "a|b\na|b\n").unwrap();
        let mut args = ts_args("a|b", false, None);
        args.limit = Some(0);
        let out = run_text_search_in(&[tmp.path().to_path_buf()], args);
        assert_eq!(out.code, capabilities_core::ToolCode::Truncated);
        let data = out.data.expect("data");
        assert_eq!((data.count, data.total), (0, Some(2)));
        assert!(data.zero_result_scope.is_none());
        assert!(data.literal_pattern_hint.is_none());
    }

    /// One file holding every match has no narrower `path`: it is read, or
    /// the pattern says more. A search of one file names that file as the
    /// tools take it, however the call spelled it.
    #[test]
    fn a_capped_search_of_one_file_says_to_read_it() {
        let one = files(&[("src/big.rs", 900)]);
        let next = narrow_next(200, 900, &one, &paths("/ws", "/ws"));
        assert!(next.contains("all in `src/big.rs`"), "{next}");
        assert!(next.contains("`read` that file by line range"), "{next}");
        assert!(!next.contains("`path` set to"), "{next}");

        // A search root that is a file is real: the engine strips it to its folder.
        let (ws, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let inside = ws.path().join("crates/x/src/big.rs");
        std::fs::create_dir_all(inside.parent().unwrap()).unwrap();
        std::fs::write(&inside, "x\n").unwrap();
        std::fs::write(other.path().join("big.rs"), "x\n").unwrap();
        let big = files(&[("big.rs", 900)]);
        let primary = ws.path().to_str().unwrap();
        let next = narrow_next(200, 900, &big, &paths(primary, inside.to_str().unwrap()));
        assert!(next.contains("all in `crates/x/src/big.rs`"), "{next}");
        let beyond = other.path().join("big.rs");
        let next = narrow_next(200, 900, &big, &paths(primary, beyond.to_str().unwrap()));
        assert!(
            next.contains(&format!("all in `{}`", beyond.display())),
            "{next}"
        );
    }

    #[test]
    fn text_search_beyond_the_workspace_searches_there() {
        // Where a search may reach is the gate's to decide, before it runs.
        let beside = tempfile::tempdir().unwrap();
        std::fs::write(beside.path().join("notes.txt"), "a beside_marker line\n").unwrap();
        let root = beside.path().to_str().unwrap();
        let out = run_text_search_in(
            &workspace_dirs(),
            ts_args("beside_marker", false, Some(root)),
        );
        assert_eq!(out.code, capabilities_core::ToolCode::Ok);
        assert_eq!(out.data.expect("hits").count, 1);
        let gone = beside.path().join("gone");
        let out = run_text_search_in(
            &workspace_dirs(),
            ts_args("x", false, Some(gone.to_str().unwrap())),
        )
        .to_json();
        assert!(out.contains("does not exist"), "out={out}");
    }

    #[test]
    fn text_search_empty_pattern_returns_error() {
        let out = run_text_search_in(&workspace_dirs(), ts_args("", false, None)).to_json();
        assert!(out.contains("error"));
    }

    #[test]
    fn text_search_finds_literal_in_workspace() {
        // Search this crate's own source for a string we know exists.
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let path = dir.to_string_lossy().to_string();
        let out = run_text_search_in(
            &workspace_dirs(),
            ts_args("fn run_text_search", false, Some(&path)),
        )
        .to_json();
        let parsed: Value = serde_json::from_str(&out).unwrap();
        let count = parsed["data"]["count"].as_u64().unwrap_or(0);
        assert!(
            count > 0,
            "expected to find `fn run_text_search`; out={out}"
        );
    }

    #[test]
    fn text_search_invalid_regex_returns_error() {
        let out = run_text_search_in(&workspace_dirs(), ts_args("(unclosed", true, None)).to_json();
        assert!(out.contains("error"));
    }

    #[test]
    fn shell_command_pattern_gets_redirect_hint() {
        assert!(shell_command_hint("ls -R").is_some());
        assert!(shell_command_hint("find . -name '*.rs'").is_some());
        assert!(shell_command_hint("tree").is_some());
        // A real content-search term is not flagged.
        assert!(shell_command_hint("fn run_text_search").is_none());
        assert!(shell_command_hint("TextSearchData").is_none());
    }

    /// A `grep`-shaped pattern (`a\|b`, `a|b`, `.*`, anchors) that a literal
    /// search cannot match is flagged; a plain term, and a term with a legit
    /// literal `(`, are not.
    #[test]
    fn grep_syntax_in_a_literal_pattern_gets_a_hint() {
        assert!(literal_pattern_hint("shell guard\\|Shell\\|classify").is_some());
        assert!(literal_pattern_hint("classify|shell").is_some());
        assert!(literal_pattern_hint("fn .*_hint").is_some());
        assert!(literal_pattern_hint("^use crate").is_some());
        assert!(literal_pattern_hint("Verdict$").is_some());
        assert!(literal_pattern_hint("\\bclassify\\b").is_some());
        assert!(literal_pattern_hint("fn run_text_search").is_none());
        assert!(literal_pattern_hint("run_text_search_in(").is_none());
        assert!(literal_pattern_hint("a.b").is_none());
    }

    /// The hint rides on a zero-hit literal search only: a regex search with
    /// the same pattern, or a literal search that did match, carries none.
    #[test]
    fn literal_pattern_hint_only_on_a_zero_hit_literal_search() {
        let ws = workspace_dirs();
        let scope = Some("capabilities/io/src/tools");
        // `\|` searched literally: nothing in this tree contains it.
        let zero = run_text_search_in(&ws, ts_args("zero_hit_scope\\|context_lines", false, scope));
        let data = zero.data.expect("payload");
        assert_eq!(data.count, 0);
        assert!(
            data.literal_pattern_hint.is_some(),
            "zero-hit literal with `\\|` must hint"
        );
        assert!(
            data.zero_result_scope.is_some(),
            "the scope still travels beside the hint"
        );
        // As a regex with a bare `|` it finds both names and carries no hint.
        let found = run_text_search_in(&ws, ts_args("zero_hit_scope|context_lines", true, scope));
        let data = found.data.expect("payload");
        assert!(data.count > 0, "regex alternation must match");
        assert!(data.literal_pattern_hint.is_none());
        // A literal `|` that does match (Rust's `||`) is what the caller meant.
        let legit = run_text_search_in(&ws, ts_args("||", false, scope));
        let data = legit.data.expect("payload");
        assert!(data.count > 0);
        assert!(data.literal_pattern_hint.is_none());
        // A plain term that misses gets the scope but no syntax hint. The
        // needle is assembled at run time so this test file never contains it.
        let needle = format!("no_such_{}", "symbol_qzx");
        let plain = run_text_search_in(&ws, ts_args(&needle, false, scope));
        let data = plain.data.expect("payload");
        assert_eq!(data.count, 0);
        assert!(data.literal_pattern_hint.is_none());
        assert!(data.zero_result_scope.is_some());
    }

    #[test]
    fn text_search_finds_literal_reports_files_scanned() {
        // A successful search reports how many files it actually scanned, so
        // the model can tell "searched nothing" from "searched lots, no match".
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let path = dir.to_string_lossy().to_string();
        let out = run_text_search_in(
            &workspace_dirs(),
            ts_args("fn run_text_search", false, Some(&path)),
        )
        .to_json();
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert!(
            parsed["data"]["files_scanned"].as_u64().unwrap_or(0) > 0,
            "expected files_scanned > 0; out={out}"
        );
    }

    #[test]
    fn zero_hit_scope_unnarrowed_has_gitignore_caveat_only() {
        // No glob, no exclude, no sub-path: the typed scope carries the
        // always-on gitignore caveat and the resolved root, but is NOT marked
        // narrowed (there is nothing to widen).
        let outcome = TextSearchOutcome {
            hits: Vec::new(),
            files_scanned: 42,
            ..TextSearchOutcome::default()
        };
        let opts = TextSearchOptions::default();
        let out =
            format_text_search_hits(&outcome, &paths("/ws", "/ws"), &opts, false, None).to_json();
        let env: ToolResponse<TextSearchData> = serde_json::from_str(&out).unwrap();
        let data = env.data.expect("ok envelope carries data");
        assert_eq!(data.count, 0);
        assert_eq!(data.files_scanned, 42);
        let scope = data.zero_result_scope.expect("zero hits carry typed scope");
        assert!(scope.gitignore_respected, "gitignore caveat is always on");
        assert!(scope.scanned_root.contains("/ws"), "out={out}");
        assert!(
            !scope.narrowed,
            "unnarrowed search must not be flagged narrowed"
        );
        // The legacy free-prose `note` key is gone.
        let raw: Value = serde_json::from_str(&out).unwrap();
        assert!(
            raw["data"].get("note").is_none(),
            "no prose note; out={out}"
        );
    }

    #[test]
    fn hits_are_annotated_with_in_test() {
        // Two hits over this crate's own `src/format.rs` (which has a
        // `#[cfg(test)]` module): one inside the test module is marked
        // `[test]`, one in the production region (line 1) is not. The search
        // root is the crate manifest dir, so the relative hit path resolves to
        // the real file on disk for rule 3.
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let rel = "src/format.rs";
        let text = std::fs::read_to_string(root.join(rel)).unwrap();
        let cfg = text
            .lines()
            .position(|l| l.trim_start().starts_with("#[cfg(test)]"))
            .map(|i| i + 1)
            .expect("format.rs has a #[cfg(test)] module");

        let outcome = TextSearchOutcome {
            hits: vec![
                crate::search::TextSearchHit {
                    file: rel.to_string(),
                    line: cfg + 1,
                    text: "in a test module".to_string(),
                    before: Vec::new(),
                    after: Vec::new(),
                },
                crate::search::TextSearchHit {
                    file: rel.to_string(),
                    line: 1,
                    text: "    module doc comment".to_string(),
                    before: Vec::new(),
                    after: Vec::new(),
                },
            ],
            files_scanned: 1,
            ..TextSearchOutcome::default()
        };
        let root_str = root.to_str().unwrap();
        let out = format_text_search_hits(
            &outcome,
            &paths(root_str, root_str),
            &TextSearchOptions::default(),
            false,
            None,
        )
        .to_json();
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            parsed["data"]["hits"],
            json!(format!(
                "src/format.rs:{} [test]: in a test module\nsrc/format.rs:1: module doc comment",
                cfg + 1
            )),
            "only the test-module hit is marked; out={out}"
        );
    }

    /// With context, the lines around a match read `file-line- text` and
    /// each match's group is parted from the next by `--`, as `grep -C` does.
    #[test]
    fn context_lines_surround_their_match() {
        let context = |line: usize, text: &str| crate::search::ContextLine {
            line,
            text: text.to_string(),
        };
        let outcome = TextSearchOutcome {
            hits: vec![
                crate::search::TextSearchHit {
                    file: "a.rs".to_string(),
                    line: 2,
                    text: "let x = 1;".to_string(),
                    before: vec![context(1, "fn f() {")],
                    after: vec![context(3, "}")],
                },
                crate::search::TextSearchHit {
                    file: "b.rs".to_string(),
                    line: 9,
                    text: "x".to_string(),
                    before: Vec::new(),
                    after: Vec::new(),
                },
            ],
            files_scanned: 2,
            ..TextSearchOutcome::default()
        };
        let data = format_text_search_hits(
            &outcome,
            &paths("/ws", "/ws"),
            &TextSearchOptions::default(),
            false,
            None,
        )
        .data
        .expect("data");
        assert_eq!(
            data.hits,
            "a.rs-1- fn f() {\na.rs:2: let x = 1;\na.rs-3- }\n--\nb.rs:9: x"
        );
        assert_eq!(data.count, 2);
    }

    #[test]
    fn tests_path_segment_hit_is_in_test() {
        // Rule 1 short-circuits on a `tests/` path segment without any read, so
        // a non-existent file is still marked `[test]`.
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let outcome = TextSearchOutcome {
            hits: vec![crate::search::TextSearchHit {
                file: "tests/integration.rs".to_string(),
                line: 1,
                text: "fn it_works() {}".to_string(),
                before: Vec::new(),
                after: Vec::new(),
            }],
            files_scanned: 1,
            ..TextSearchOutcome::default()
        };
        let root_str = root.to_str().unwrap();
        let out = format_text_search_hits(
            &outcome,
            &paths(root_str, root_str),
            &TextSearchOptions::default(),
            false,
            None,
        )
        .to_json();
        let parsed: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            parsed["data"]["hits"],
            json!("tests/integration.rs:1 [test]: fn it_works() {}"),
            "out={out}"
        );
    }

    #[test]
    fn zero_hit_scope_narrowed_flags_narrowing() {
        // A glob (or a sub-path) narrowed the search — the typed scope must be
        // flagged `narrowed` (signalling the model to re-run at the root with no
        // glob before concluding absence) and echo the effective globs.
        let outcome = TextSearchOutcome {
            hits: Vec::new(),
            files_scanned: 3,
            ..TextSearchOutcome::default()
        };
        let opts = TextSearchOptions {
            include_globs: vec!["*.rs".to_string()],
            ..TextSearchOptions::default()
        };
        let out = format_text_search_hits(&outcome, &paths("/ws", "/ws/sub"), &opts, true, None)
            .to_json();
        let env: ToolResponse<TextSearchData> = serde_json::from_str(&out).unwrap();
        let scope = env
            .data
            .expect("ok envelope carries data")
            .zero_result_scope
            .expect("zero hits carry typed scope");
        assert!(scope.narrowed, "narrowed search must be flagged; out={out}");
        assert_eq!(
            scope.globs,
            vec!["*.rs".to_string()],
            "echoes globs; out={out}"
        );
        assert!(scope.gitignore_respected, "gitignore caveat is always on");
        let wire: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            wire["data"]["zero_result_scope"]["globs"],
            json!(["*.rs"]),
            "a glob that was given is shown: {out}"
        );
        assert!(
            wire["data"]["zero_result_scope"].get("exclude").is_none(),
            "{out}"
        );
    }

    /// The tool passes no glob, so the model read `"globs": [], "exclude": []`
    /// on every search that found nothing: an empty list is left out.
    #[test]
    fn a_zero_hit_scope_leaves_out_the_empty_glob_lists() {
        let outcome = TextSearchOutcome {
            hits: Vec::new(),
            files_scanned: 3,
            ..TextSearchOutcome::default()
        };
        let out = format_text_search_hits(
            &outcome,
            &paths("/ws", "/ws"),
            &TextSearchOptions::default(),
            false,
            None,
        )
        .to_json();
        let wire: Value = serde_json::from_str(&out).unwrap();
        let scope = wire["data"]["zero_result_scope"]
            .as_object()
            .expect("a zero carries its scope");
        assert!(!scope.contains_key("globs"), "{out}");
        assert!(!scope.contains_key("exclude"), "{out}");
        assert_eq!(scope["narrowed"], json!(false), "{out}");
        // The envelope still reads back with the lists empty.
        let env: ToolResponse<TextSearchData> = serde_json::from_str(&out).unwrap();
        let scope = env.data.unwrap().zero_result_scope.unwrap();
        assert!(scope.globs.is_empty() && scope.exclude.is_empty());
    }

    /// An app session's worktree sits at `<repo>/.lulu/worktrees/<name>`,
    /// under the `.lulu/.gitignore` of `*` lulu writes: a search there still
    /// finds the worktree's files, whether it is the workspace or a folder in
    /// it, and its own `.gitignore` still applies.
    #[test]
    fn a_worktree_under_the_lulu_folder_is_searched() {
        let tmp = tempfile::tempdir().unwrap();
        let lulu = tmp.path().join(".lulu");
        std::fs::create_dir_all(&lulu).unwrap();
        std::fs::write(lulu.join(".gitignore"), "*\n").unwrap();
        let worktree = lulu.join("worktrees/x");
        std::fs::create_dir_all(worktree.join("src")).unwrap();
        std::fs::write(worktree.join(".git"), "gitdir: /nonexistent/worktrees/x\n").unwrap();
        std::fs::write(worktree.join(".gitignore"), "*.log\n").unwrap();
        std::fs::write(worktree.join("src/a.rs"), "needle\n").unwrap();
        std::fs::write(worktree.join("src/a.log"), "needle\n").unwrap();
        let workspace = [worktree];

        for path in [None, Some("src")] {
            let out = run_text_search_in(&workspace, ts_args("needle", false, path));
            let data = out.data.expect("hits");
            assert_eq!(data.count, 1, "{path:?}: {}", data.hits);
            assert!(data.hits.contains("a.rs"), "{path:?}: {}", data.hits);
        }
    }

    /// A project of two folders: the primary with `src/main.rs`, the source
    /// with `lib/parser.rs`. Each holds `shared_marker` and one its own.
    fn project() -> (
        tempfile::TempDir,
        tempfile::TempDir,
        Vec<std::path::PathBuf>,
    ) {
        let (primary, source) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for (root, file, text) in [
            (
                &primary,
                "src/main.rs",
                "fn shared_marker() {}\nfn primary_only() {}\n",
            ),
            (
                &source,
                "lib/parser.rs",
                "fn shared_marker() {}\nfn source_only() {}\n",
            ),
        ] {
            let path = root.path().join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        let roots = vec![primary.path().to_path_buf(), source.path().to_path_buf()];
        (primary, source, roots)
    }

    /// With no `path` the primary is searched first and then each source: a
    /// symbol only in the source is found by its absolute path, each folder
    /// has its total, and a `path` narrows to the one folder.
    #[test]
    fn a_search_with_no_path_goes_on_into_the_projects_other_folders() {
        let (primary, source, roots) = project();
        let found = run_text_search_in(&roots, ts_args("source_only", false, None));
        let data = found.data.expect("hits");
        let wanted = source.path().join("lib/parser.rs");
        assert_eq!(data.count, 1);
        assert!(
            data.hits.starts_with(&format!("{}:2: ", wanted.display())),
            "{}",
            data.hits
        );
        let primary_root = primary.path();
        assert_eq!(
            data.folders,
            [
                format!("{}: 0", primary_root.display()),
                format!("{}: 1", source.path().display()),
            ],
            "a total for each folder, the primary first"
        );

        // A name both hold: the primary's line first, in its relative path.
        let both = run_text_search_in(&roots, ts_args("shared_marker", false, None))
            .data
            .expect("hits");
        let lines: Vec<&str> = both.hits.lines().collect();
        assert_eq!(lines.len(), 2, "{}", both.hits);
        assert!(lines[0].starts_with("src/main.rs:1: "), "{}", both.hits);
        assert!(
            lines[1].starts_with(&wanted.display().to_string()),
            "{}",
            both.hits
        );

        // A `path` is the one folder: the source's symbol is not in it, and
        // the result is the single-folder one (no totals by folder).
        let narrowed = run_text_search_in(&roots, ts_args("source_only", false, Some("src")))
            .data
            .expect("data");
        assert_eq!(narrowed.count, 0);
        assert!(narrowed.folders.is_empty());
        assert!(narrowed
            .zero_result_scope
            .expect("scope")
            .folders
            .is_empty());
    }

    /// A zero from a search of the whole project names every folder it
    /// searched, the primary's first as `scanned_root`.
    #[test]
    fn a_zero_hit_search_names_every_folder_it_searched() {
        let (primary, source, roots) = project();
        let data = run_text_search_in(&roots, ts_args("nowhere_at_all", false, None))
            .data
            .expect("data");
        assert_eq!(data.count, 0);
        let scope = data.zero_result_scope.expect("a zero has its scope");
        let (one, two) = (
            primary.path().display().to_string(),
            source.path().display().to_string(),
        );
        assert_eq!(scope.scanned_root, one, "the field the checks read");
        assert_eq!(scope.folders, [one, two]);
        assert!(!scope.narrowed);
        let json = serde_json::to_value(&scope).unwrap();
        assert_eq!(json["folders"].as_array().map(Vec::len), Some(2));
    }

    /// The hit limit is shared: the primary spends it first, a folder after it
    /// counts its matches and keeps none, and the capped result's `next` names
    /// the folders to narrow to with their totals.
    #[test]
    fn the_limit_is_spent_primary_first_and_the_next_names_folders() {
        let (primary, source, roots) = project();
        let many = |n: usize| "fn capped_marker() {}\n".repeat(n);
        std::fs::write(primary.path().join("src/many.rs"), many(3)).unwrap();
        std::fs::write(source.path().join("lib/many.rs"), many(2)).unwrap();
        let mut args = ts_args("capped_marker", false, None);
        args.limit = Some(4);
        let out = run_text_search_in(&roots, args);
        let data = out.data.expect("hits");
        assert_eq!(data.count, 4, "the limit holds across folders");
        assert!(data.truncated);
        assert_eq!(data.total, Some(5));
        let mut kept = data.hits.lines();
        assert!(kept
            .by_ref()
            .take(3)
            .all(|line| line.starts_with("src/many.rs:")));
        assert!(
            kept.next()
                .unwrap()
                .starts_with(&source.path().join("lib/many.rs").display().to_string()),
            "{}",
            data.hits
        );
        let next = out.next.expect("a capped result says what to do");
        for folder in [&primary, &source] {
            let folder = folder.path().display().to_string();
            assert!(next.contains(&format!("`{folder}`")), "{next}");
        }
        assert!(next.contains("(3)") && next.contains("(2)"), "{next}");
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
        let data = run_text_search_in(&roots, ts_args("shared_name", false, None))
            .data
            .expect("hits");
        let lines: Vec<&str> = data.hits.lines().collect();
        assert_eq!(lines.len(), 2, "{}", data.hits);
        assert!(lines[0].starts_with("src/lib.rs:1: "), "{}", data.hits);
        assert!(
            lines[1].contains(":4 [test]: "),
            "the source's own test module: {}",
            data.hits
        );
    }

    /// A project of one folder reads as it always did: no totals by folder, no
    /// list of folders in a zero.
    #[test]
    fn a_project_of_one_folder_reports_no_folders() {
        let (primary, _source, _roots) = project();
        let alone = vec![primary.path().to_path_buf()];
        let zero = run_text_search_in(&alone, ts_args("nowhere_at_all", false, None));
        let json: Value = serde_json::from_str(&zero.to_json()).unwrap();
        assert!(json["data"].get("folders").is_none(), "{json}");
        assert!(json["data"]["zero_result_scope"].get("folders").is_none());
        let hit = run_text_search_in(&alone, ts_args("primary_only", false, None));
        assert!(hit.data.expect("hits").folders.is_empty());
    }
}
