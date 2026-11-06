//! The `text_search` tool implementation. Plain text/regex content search
//! powered by ripgrep's engine (`grep-searcher` + `grep-regex`) over
//! [`crate::search`], respecting .gitignore. The schema and wiring live with
//! the `#[tool] text_search` method in `lib.rs`.

use serde::{Deserialize, Serialize};
use tool_macro::ToolResult;

use std::path::Path;

use crate::response::ToolResponse;
use crate::search::{text_search, TextSearchOptions, TextSearchOutcome};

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
    #[field(description = "Effective include globs (empty = all files).")]
    pub globs: Vec<String>,
    #[field(description = "Effective exclude globs.")]
    pub exclude: Vec<String>,
    #[field(
        description = "True when the search was narrowed (sub-path or any glob/exclude) — the\n\
                       model should re-run at the workspace root with no glob before concluding\n\
                       absence."
    )]
    pub narrowed: bool,
    #[field(
        description = "Always true for this engine: it respects .gitignore, so\n\
                       gitignored/generated files are invisible here (use `--no-ignore` to\n\
                       include them). A standing caveat, made explicit rather than implied."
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
                       sits in test code. With `context`, the lines around a match read \
                       `file-line- text`, indentation kept, and groups are parted by `--`. Read \
                       the file at that line with `read` when a hit needs more."
    )]
    pub hits: String,
    #[field(
        description = "Number of hits in `hits`. Treat it as the total only when `truncated` is \
                       false."
    )]
    pub count: usize,
    #[field(
        description = "`true` when the search stopped at its hit limit, so `count` is a floor \
                       and more matches may exist; the envelope's `code` is `truncated` in this case. \
                       Narrow `path` or the globs, or raise `limit`, before concluding there are \
                       no others. Always present, because a completeness check (grounding's count \
                       claim) needs to know whether `count` is the total."
    )]
    pub truncated: bool,
    #[field(description = "Number of files searched.")]
    pub files_scanned: usize,
    #[field(
        description = "Present only when `count == 0`: the directory, globs and .gitignore that \
                       decided the empty result. A zero is not proof the text is absent; check \
                       this scope and widen it (no glob, workspace root) before concluding."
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
/// in `lib.rs` is decoded and defaulted into this borrowed form. Grouped into a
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

pub(crate) fn run_text_search_in(
    workspace: &[std::path::PathBuf],
    args: TextSearchArgsRef<'_>,
) -> ToolResponse<TextSearchData> {
    if args.pattern.is_empty() {
        return ToolResponse::error("empty pattern", "empty pattern");
    }
    let root = match crate::tools::resolve_path_in(workspace, args.path_arg) {
        Ok(r) => r,
        Err(e) => return ToolResponse::error("text_search path error", e),
    };
    let opts = TextSearchOptions {
        regex: args.regex,
        case_insensitive: args.case_insensitive,
        whole_word: args.whole_word,
        context: args.context.unwrap_or(0).min(MAX_CONTEXT_LINES),
        include_globs: args.include_globs,
        exclude_globs: args.exclude_globs,
        limit: Some(args.limit.unwrap_or(DEFAULT_HITS).min(MAX_HITS)),
        ..TextSearchOptions::default()
    };
    // A shell-command-shaped pattern is almost always a tool mix-up (the model
    // wanting `ls`/`find`); attach a redirect hint but still run the search.
    let hint = shell_command_hint(args.pattern);
    match text_search(args.pattern, &root, &opts) {
        // A path arg means we searched a sub-path, not the workspace root —
        // one of the kinds of narrowing the zero-hit scope warns about.
        Ok(outcome) => {
            let mut out =
                format_text_search_hits(&outcome, &root, &opts, args.path_arg.is_some(), hint);
            // A literal search that found nothing while the pattern reads as a
            // regex: say so, beside the scope, so the next call fixes the syntax
            // instead of concluding the text is absent.
            if let Some(data) = out.data.as_mut() {
                if data.count == 0 && !opts.regex {
                    data.literal_pattern_hint = literal_pattern_hint(args.pattern);
                }
            }
            out
        }
        Err(e) => ToolResponse::error("text_search failed", format!("text_search failed: {e}")),
    }
}

/// Render the hits, plus — on a zero-hit result — a structured
/// `zero_result_scope` that echoes the inputs which actually decided the
/// outcome (resolved root, effective globs, whether the search was narrowed,
/// the standing gitignore caveat). A zero from `text_search` is routinely
/// misread as "the symbol isn't here" when the real cause is a glob, a
/// sub-path, or gitignore.
fn format_text_search_hits(
    outcome: &TextSearchOutcome,
    root: &Path,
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
    for h in hits {
        if with_context && !lines.is_empty() {
            lines.push("--".to_string());
        }
        let context = |c: &crate::search::ContextLine| format!("{}-{}- {}", h.file, c.line, c.text);
        lines.extend(h.before.iter().map(context));
        // Inline the test/production fact so the model needn't infer it.
        let marker = if crate::format::is_test_context(root, &h.file, h.line, &mut cfg_test_cache) {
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
        lines.push(format!("{}:{}{marker}: {text}", h.file, h.line));
        lines.extend(h.after.iter().map(context));
    }

    let zero_result_scope = hits
        .is_empty()
        .then(|| zero_hit_scope(root, opts, sub_path));

    let count = hits.len();
    let truncated = opts.limit.is_some_and(|limit| count >= limit);
    let summary = if truncated {
        format!(
            "{count} hit(s) across {} file(s), stopped at the hit limit",
            outcome.files_scanned
        )
    } else {
        format!("{count} hit(s) across {} file(s)", outcome.files_scanned)
    };
    let data = TextSearchData {
        hits: lines.join("\n"),
        count,
        truncated,
        files_scanned: outcome.files_scanned,
        zero_result_scope,
        shell_command_hint,
        literal_pattern_hint: None,
    };
    if truncated {
        ToolResponse::truncated(summary, data)
    } else {
        ToolResponse::ok(summary, data)
    }
}

/// Build the structured zero-hit scope: resolved root, effective globs, whether
/// the search was narrowed (so the model knows to widen before concluding
/// absence), and the always-on gitignore caveat — a missing match in this
/// engine very often means the file is gitignored or generated, not absent.
fn zero_hit_scope(root: &Path, opts: &TextSearchOptions, sub_path: bool) -> TextSearchScope {
    let narrowed = sub_path || !opts.include_globs.is_empty() || !opts.exclude_globs.is_empty();
    TextSearchScope {
        scanned_root: root.to_string_lossy().into_owned(),
        globs: opts.include_globs.clone(),
        exclude: opts.exclude_globs.clone(),
        narrowed,
        gitignore_respected: true,
    }
}

#[cfg(test)]
mod tests {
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
        let data = out.data.expect("hits");
        assert_eq!(data.count, 2);
        assert!(data.truncated);

        let whole = ts_args("MAX_CONTEXT_LINES: usize", false, Some("capabilities/io"));
        let out = run_text_search_in(&workspace_dirs(), whole);
        assert_eq!(out.code, capabilities_core::ToolCode::Ok);
        let data = out.data.expect("hits");
        assert!(data.count > 0);
        assert!(!data.truncated);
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
        };
        let opts = TextSearchOptions::default();
        let out = format_text_search_hits(&outcome, Path::new("/ws"), &opts, false, None).to_json();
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
        };
        let out =
            format_text_search_hits(&outcome, root, &TextSearchOptions::default(), false, None)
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
        };
        let data = format_text_search_hits(
            &outcome,
            Path::new("/ws"),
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
        };
        let out =
            format_text_search_hits(&outcome, root, &TextSearchOptions::default(), false, None)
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
        };
        let opts = TextSearchOptions {
            include_globs: vec!["*.rs".to_string()],
            ..TextSearchOptions::default()
        };
        let out =
            format_text_search_hits(&outcome, Path::new("/ws/sub"), &opts, true, None).to_json();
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
    }
}
