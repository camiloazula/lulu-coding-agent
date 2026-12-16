//! The `ast_search` tool: its refusals, limits, test-code marks, reasons, and folders.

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
    let capped_out = run_ast_search(&workspace, "fn $NAME() {}", "rust", None, Some(2)).to_json();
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
    let workspace = Path::new("/ws");
    let out =
        format_hits_json(&outcome, &paths(workspace, workspace), "rust", DEFAULT_HITS).to_json();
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
    let workspace = Path::new("/ws");
    let out = format_hits_json(
        &outcome,
        &paths(workspace, workspace),
        "python",
        DEFAULT_HITS,
    )
    .to_json();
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
