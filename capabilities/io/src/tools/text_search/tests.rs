//! The text search's tests: limits, remedies, hints, test markers, worktrees and projects.
use super::*;
use crate::tools::result_paths::on_drive;
use serde_json::{json, Value};
use std::path::Path;

mod project;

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
fn ts_args<'a>(pattern: &'a str, regex: bool, path_arg: Option<&'a str>) -> TextSearchArgsRef<'a> {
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
    let workspace = [tmp.path().to_path_buf()];

    let out = run_text_search_in(&workspace, ts_args("needle", false, None));
    let data = out.data.expect("hits");
    assert_eq!(data.count, 1, "{}", data.hits);
    assert!(data.hits.contains("main.txt"), "{}", data.hits);
    assert!(!data.hits.contains("copy.txt"), "{}", data.hits);

    let out = run_text_search_in(&workspace, ts_args("needle", false, Some("copies/one")));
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
    let root = on_drive(root);
    ResultPaths::new(&[on_drive(primary).into()], Path::new(&root))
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
    let (agent, model) = (on_drive("/other/sdk/agent"), on_drive("/other/sdk/model"));
    assert!(
        next.contains(&format!("`{agent}` (300), `{model}` (100)")),
        "{next}"
    );

    // More places than fit: the first few, and how many are left.
    let many: Vec<(String, usize)> = (0..9)
        .map(|directory| (format!("d{directory}/f.rs"), 50))
        .collect();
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
    let (workspace, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let inside = workspace.path().join("crates/x/src/big.rs");
    std::fs::create_dir_all(inside.parent().unwrap()).unwrap();
    std::fs::write(&inside, "x\n").unwrap();
    std::fs::write(other.path().join("big.rs"), "x\n").unwrap();
    let big = files(&[("big.rs", 900)]);
    let primary = workspace.path().to_str().unwrap();
    let next = narrow_next(200, 900, &big, &paths(primary, inside.to_str().unwrap()));
    assert!(next.contains("all in `crates/x/src/big.rs`"), "{next}");
    let beyond = other.path().join("big.rs");
    let next = narrow_next(200, 900, &big, &paths(primary, beyond.to_str().unwrap()));
    assert!(
        next.contains(&format!("all in `{}`", slash_spelled(&beyond))),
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
    let workspace = workspace_dirs();
    let scope = Some("capabilities/io/src/tools");
    // `\|` searched literally: nothing in this tree contains it.
    let zero = run_text_search_in(
        &workspace,
        ts_args("zero_hit_scope\\|context_lines", false, scope),
    );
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
    let found = run_text_search_in(
        &workspace,
        ts_args("zero_hit_scope|context_lines", true, scope),
    );
    let data = found.data.expect("payload");
    assert!(data.count > 0, "regex alternation must match");
    assert!(data.literal_pattern_hint.is_none());
    // A literal `|` that does match (Rust's `||`) is what the caller meant.
    let legit = run_text_search_in(&workspace, ts_args("||", false, scope));
    let data = legit.data.expect("payload");
    assert!(data.count > 0);
    assert!(data.literal_pattern_hint.is_none());
    // A plain term that misses gets the scope but no syntax hint. The
    // needle is assembled at run time so this test file never contains it.
    let needle = format!("no_such_{}", "symbol_qzx");
    let plain = run_text_search_in(&workspace, ts_args(&needle, false, scope));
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
    let options = TextSearchOptions::default();
    let out =
        format_text_search_hits(&outcome, &paths("/ws", "/ws"), &options, false, None).to_json();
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
        .position(|source_line| source_line.trim_start().starts_with("#[cfg(test)]"))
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
    let options = TextSearchOptions {
        include_globs: vec!["*.rs".to_string()],
        ..TextSearchOptions::default()
    };
    let out =
        format_text_search_hits(&outcome, &paths("/ws", "/ws/sub"), &options, true, None).to_json();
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
