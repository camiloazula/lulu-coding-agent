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
    let mut options = TextSearchOptions {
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
        options.limit = Some(limit.saturating_sub(kept));
        match text_search(args.pattern, root, &options) {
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
    let mut out = format_text_search_folders(&searched, &options, sub_path, hint);
    // A literal search that found nothing while the pattern reads as a regex:
    // say so, beside the scope, so the next call fixes the syntax instead of
    // concluding the text is absent.
    if let Some(data) = out.data.as_mut() {
        if data.count == 0 && !data.truncated && !options.regex {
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
    options: &TextSearchOptions,
    sub_path: bool,
    shell_command_hint: Option<String>,
) -> ToolResponse<TextSearchData> {
    let [only] = searched else {
        return format_across_folders(searched, options, sub_path, shell_command_hint);
    };
    format_text_search_hits(
        &only.outcome,
        &only.paths,
        options,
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
    options: &TextSearchOptions,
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
        let mut scope = zero_hit_scope(searched[0].paths.root(), options, sub_path);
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
    options: &TextSearchOptions,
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
    let zero_result_scope = (total == 0).then(|| zero_hit_scope(paths.root(), options, sub_path));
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
fn zero_hit_scope(root: &Path, options: &TextSearchOptions, sub_path: bool) -> TextSearchScope {
    let narrowed =
        sub_path || !options.include_globs.is_empty() || !options.exclude_globs.is_empty();
    TextSearchScope {
        scanned_root: root.to_string_lossy().into_owned(),
        folders: Vec::new(),
        globs: options.include_globs.clone(),
        exclude: options.exclude_globs.clone(),
        narrowed,
        gitignore_respected: true,
    }
}

#[cfg(test)]
mod tests;
