//! What a citation may stand on: a file shown before a resume, hidden and
//! ignored files, a repo map row, the hits of a failed search, a file edited
//! this session, a copy, a failed print, and the finish note's reuse of the pass.

use super::*;

async fn shell_failed(
    capability: &GroundingCapability,
    ctx: &CapabilityContext,
    command: &str,
    output: &str,
    exit: i32,
) {
    call(
        capability,
        ctx,
        "bash",
        json!({ "command": command }),
        json!({"code": "error", "error": "the search failed", "data": {"exit": exit, "output": output, "truncated": false}}),
    )
    .await;
}

/// A file no call on record showed may have been shown before a resume by a
/// call whose output the journal does not keep. Its citation is said in the
/// footer, not sent back. A file no walk finds, hidden and ignored ones included, still is.
#[tokio::test]
async fn a_citation_of_a_file_no_call_showed_is_only_in_the_footer() {
    let dir = workspace();
    let ctx = context(dir.path());
    let capability = GroundingCapability::new();
    capability.before_turn(&ctx).await.unwrap();
    let answer = "`Command::new(\"sh\")` starts the shell (`process.rs:322`).";
    assert!(matches!(
        capability.before_finish(&ctx, answer).await,
        OutputVerdict::Accept
    ));
    let note = capability
        .finish_note(&ctx, answer)
        .await
        .expect("a footer");
    assert!(
        note.contains("- `process.rs:322` (the answer): no tool call on record showed `sdk/capabilities-core/src/process.rs`"),
        "{note}"
    );
    let message = retry(
        capability
            .before_finish(&ctx, "The pool is sized in `pool.rs:12`.")
            .await,
    );
    assert!(
        message.contains("no file `pool.rs` is in the workspace"),
        "{message}"
    );
}

/// `ci.yml:14` names `.github/workflows/ci.yml`, which the filtered walk
/// skips as hidden; a generated file the ignore rules skip is there too.
#[tokio::test]
async fn a_hidden_or_ignored_file_is_not_called_missing() {
    let dir = workspace();
    let root = dir.path();
    std::fs::create_dir_all(root.join(".github/workflows")).unwrap();
    std::fs::write(
        root.join(".github/workflows/ci.yml"),
        "on: push\n".repeat(20),
    )
    .unwrap();
    std::fs::create_dir_all(root.join(".git")).unwrap();
    std::fs::write(root.join(".gitignore"), "generated/\n").unwrap();
    std::fs::create_dir_all(root.join("generated")).unwrap();
    std::fs::write(root.join("generated/schema.rs"), "fn a() {}\n".repeat(20)).unwrap();
    let ctx = context(root);
    let capability = GroundingCapability::new();
    capability.before_turn(&ctx).await.unwrap();
    for answer in [
        "CI runs `cargo test` on every push (`ci.yml:14`).",
        "The schema is generated (`schema.rs:3`).",
    ] {
        assert!(
            matches!(
                capability.before_finish(&ctx, answer).await,
                OutputVerdict::Accept
            ),
            "{answer}"
        );
        let note = capability
            .finish_note(&ctx, answer)
            .await
            .expect("a footer");
        assert!(!note.contains("is in the workspace"), "{note}");
    }
}

/// What a `repo_map` listed and what a `grep -n` of one file printed
/// (`500:text`, no path) were shown: a citation of those lines stands.
#[tokio::test]
async fn a_repo_map_row_or_a_grep_of_one_file_shows_its_lines() {
    let dir = workspace();
    let (capability, ctx) = (GroundingCapability::new(), context(dir.path()));
    the_sessions_reads(&capability, &ctx).await;
    let answer = "The proxy connects upstream (`egress.rs:500`).";
    let message = retry(capability.before_finish(&ctx, answer).await);
    assert!(
        message.contains(
            "the tools showed you only lines 1-120 of `capabilities/plugins/src/egress.rs`"
        ),
        "{message}"
    );

    let (capability, ctx) = (GroundingCapability::new(), context(dir.path()));
    the_sessions_reads(&capability, &ctx).await;
    shell(
        &capability,
        &ctx,
        "grep -n 'fn connect' capabilities/plugins/src/egress.rs | head -5",
        "500:    fn connect(&self) {",
    )
    .await;
    assert!(matches!(
        capability.before_finish(&ctx, answer).await,
        OutputVerdict::Accept
    ));

    let (capability, ctx) = (GroundingCapability::new(), context(dir.path()));
    the_sessions_reads(&capability, &ctx).await;
    call(
        &capability,
        &ctx,
        "repo_map",
        json!({"path": "capabilities/plugins/src"}),
        json!({"code": "ok", "data": {"root": "capabilities/plugins/src", "file_count": 1, "symbol_count": 2,
               "map": "capabilities/plugins/src/egress.rs: EgressProxy:450, connect:500"}}),
    )
    .await;
    assert!(matches!(
        capability.before_finish(&ctx, answer).await,
        OutputVerdict::Accept
    ));

    // A search of two files prints paths; its bare numbers are not taken.
    let (capability, ctx) = (GroundingCapability::new(), context(dir.path()));
    the_sessions_reads(&capability, &ctx).await;
    shell(
        &capability,
        &ctx,
        "grep -n 'fn connect' capabilities/plugins/src/egress.rs | sort | uniq -c",
        "      1 500:    fn connect(&self) {",
    )
    .await;
    assert!(matches!(
        capability.before_finish(&ctx, answer).await,
        OutputVerdict::Retry(_)
    ));
}

/// One file searched with `grep -rn` prints no file name on BSD and macOS
/// grep and its path on GNU grep, and `cat -n f | sed -n 'A,Bp'` prints
/// numbered lines: each showed the lines it printed.
/// A folder operand prints names and shows nothing by its bare numbers.
#[tokio::test]
async fn a_recursive_grep_of_one_file_or_a_numbered_print_shows_its_lines() {
    let dir = workspace();
    let answer = "The proxy connects upstream (`egress.rs:500-502`).";
    let file = "capabilities/plugins/src/egress.rs";
    let printed = "500:    fn connect(&self) {\n501:        let x = 1;\n502:    }";
    let numbered = "   500\t    fn connect(&self) {\n   501\t        let x = 1;\n   502\t    }";
    let named = printed
        .lines()
        .map(|line| format!("{file}:{line}"))
        .collect::<Vec<_>>()
        .join("\n");
    for (command, output) in [
        // macOS grep: one operand, so no file name even with `-r`.
        (format!("grep -rn 'connect' {file}"), printed),
        // GNU grep names it.
        (format!("grep -rn 'connect' {file}"), named.as_str()),
        (format!("cat -n {file} | sed -n '500,502p'"), numbered),
        (format!("nl -ba -p {file} | sed -n '500,502p'"), numbered),
    ] {
        let (capability, ctx) = (GroundingCapability::new(), context(dir.path()));
        the_sessions_reads(&capability, &ctx).await;
        shell(&capability, &ctx, &command, output).await;
        assert!(
            matches!(
                capability.before_finish(&ctx, answer).await,
                OutputVerdict::Accept
            ),
            "{command}"
        );
    }

    let (capability, ctx) = (GroundingCapability::new(), context(dir.path()));
    the_sessions_reads(&capability, &ctx).await;
    shell(
        &capability,
        &ctx,
        "grep -rn 'connect' capabilities/plugins/src",
        printed,
    )
    .await;
    assert!(matches!(
        capability.before_finish(&ctx, answer).await,
        OutputVerdict::Retry(_)
    ));
}

/// `grep -rn foo src tests 2>/dev/null | head` with `tests` missing exits 2
/// after printing its hits: they were shown.
#[tokio::test]
async fn the_hits_of_a_search_that_failed_after_printing_are_shown() {
    let dir = workspace();
    let ctx = context(dir.path());
    let capability = GroundingCapability::new();
    the_sessions_reads(&capability, &ctx).await;
    shell_failed(
        &capability,
        &ctx,
        "grep -rn 'fn connect' capabilities/plugins/src missing/ 2>/dev/null | head",
        "capabilities/plugins/src/egress.rs:500:    fn connect(&self) {",
        2,
    )
    .await;
    assert!(matches!(
        capability
            .before_finish(&ctx, "The proxy connects upstream (`egress.rs:500`).")
            .await,
        OutputVerdict::Accept
    ));
}

/// "Removed the redundant `unwrap()` at `withheld_key.rs:80`" is of the file
/// before the edit: a file written or edited this session is not quoted
/// against.
#[tokio::test]
async fn a_quote_of_a_file_edited_this_session_is_not_checked() {
    let dir = workspace();
    let answer = "Removed the redundant `unwrap()` at `withheld_key.rs:80`.";
    let (capability, ctx) = (GroundingCapability::new(), context(dir.path()));
    the_sessions_reads(&capability, &ctx).await;
    let message = retry(capability.before_finish(&ctx, answer).await);
    assert!(
        message.contains("no call of it is on those lines"),
        "{message}"
    );

    let (capability, ctx) = (GroundingCapability::new(), context(dir.path()));
    the_sessions_reads(&capability, &ctx).await;
    let path = "sdk/config/src/schema/withheld_key.rs";
    call(
        &capability,
        &ctx,
        "edit",
        json!({"path": path, "old_str": ".unwrap()", "new_str": ".unwrap_or_else(|| x)"}),
        json!({"code": "ok", "summary": "EDITED", "data": {"path": path}}),
    )
    .await;
    assert!(matches!(
        capability.before_finish(&ctx, answer).await,
        OutputVerdict::Accept
    ));

    let (capability, ctx) = (GroundingCapability::new(), context(dir.path()));
    the_sessions_reads(&capability, &ctx).await;
    shell(
        &capability,
        &ctx,
        &format!("sed -i '' 's/unwrap()/expect(\"x\")/' {path}"),
        "",
    )
    .await;
    assert!(matches!(
        capability.before_finish(&ctx, answer).await,
        OutputVerdict::Accept
    ));
}

/// A workspace under a `tests` folder is not all test code: whether a line
/// is a test's is told by its path in the workspace.
#[tokio::test]
async fn a_workspace_under_a_tests_folder_is_not_all_test_code() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("tests/ws");
    std::fs::create_dir_all(root.join("src")).unwrap();
    let mut text = String::new();
    for n in 1..=40 {
        if n == 12 {
            text.push_str("    let child = Command::new(\"sh\").spawn()?;\n");
        } else {
            let _ = writeln!(text, "// line {n}");
        }
    }
    std::fs::write(root.join("src/run.rs"), text).unwrap();
    let ctx = context(&root);
    let capability = GroundingCapability::new();
    capability.before_turn(&ctx).await.unwrap();
    read(&capability, &ctx, "src/run.rs", 40, &[(1, 40)]).await;
    assert!(matches!(
        capability
            .before_finish(
                &ctx,
                "`Command::new(\"sh\")` runs in non-test code (`run.rs:12`)."
            )
            .await,
        OutputVerdict::Accept
    ));
}

/// `cat a.log b.log > out.txt` copies files the model did not write: they are
/// not its prose.
#[tokio::test]
async fn a_file_copied_by_cat_is_not_the_models_prose() {
    let dir = workspace();
    let ctx = context(dir.path());
    let capability = GroundingCapability::new();
    capability.before_turn(&ctx).await.unwrap();
    std::fs::write(dir.path().join("a.md"), "I reviewed every file.\n").unwrap();
    let command = "cat a.md > notes.md";
    let mut args = json!({ "command": command });
    let _ = capability.before_tool(&ctx, "bash", false, &mut args).await;
    std::fs::copy(dir.path().join("a.md"), dir.path().join("notes.md")).unwrap();
    capability
        .after_tool(
            &ctx,
            "bash",
            &args,
            &mut json!({"code": "ok", "data": {"exit": 0, "output": "", "truncated": false}})
                .to_string(),
        )
        .await;
    read(
        &capability,
        &ctx,
        "capabilities/io/src/sandbox.rs",
        1211,
        &[(1, 100)],
    )
    .await;
    assert!(matches!(
        capability.before_finish(&ctx, "Copied the notes.").await,
        OutputVerdict::Accept
    ));
}

/// `sed -n '1,60p' src/fake.rs` failed (exit 1): no file, so nothing was
/// shown, and `fake.rs:20` is still a file that is not there.
#[tokio::test]
async fn a_failed_print_of_a_missing_file_shows_nothing() {
    let dir = workspace();
    let ctx = context(dir.path());
    let capability = GroundingCapability::new();
    capability.before_turn(&ctx).await.unwrap();
    for command in ["sed -n '1,60p' src/fake.rs", "cat src/fake.rs"] {
        shell_failed(
            &capability,
            &ctx,
            command,
            "[stderr]\nsed: src/fake.rs: No such file or directory",
            1,
        )
        .await;
    }
    let message = retry(
        capability
            .before_finish(&ctx, "The fake handler starts at `fake.rs:20`.")
            .await,
    );
    assert!(
        message.contains("no file `fake.rs` is in the workspace"),
        "{message}"
    );
}

/// The finish note reuses what the pass found on the same answer in
/// `before_finish`, until a tool call runs: then it reads again.
#[tokio::test]
async fn the_finish_note_reuses_the_pass_until_a_call_runs() {
    let dir = workspace();
    let ctx = context(dir.path());
    let capability = GroundingCapability::new();
    capability.before_turn(&ctx).await.unwrap();
    let answer = "The pool is sized in `pool.rs:12`.";
    let _ = retry(capability.before_finish(&ctx, answer).await);
    // The file appears with no call: the note is the pass already run.
    std::fs::write(dir.path().join("pool.rs"), "// pool\n".repeat(20)).unwrap();
    let note = capability
        .finish_note(&ctx, answer)
        .await
        .expect("a footer");
    assert!(
        note.contains("no file `pool.rs` is in the workspace"),
        "{note}"
    );
    // Another answer is read afresh.
    let other = "The pool is sized in `pool.rs:12` still.";
    let note = capability.finish_note(&ctx, other).await.expect("a footer");
    assert!(
        note.contains("no tool call on record showed `pool.rs`"),
        "{note}"
    );
    // A call runs: the same answer is read again.
    let _ = capability.before_finish(&ctx, answer).await;
    shell(&capability, &ctx, "ls", "pool.rs").await;
    std::fs::remove_file(dir.path().join("pool.rs")).unwrap();
    let note = capability
        .finish_note(&ctx, answer)
        .await
        .expect("a footer");
    assert!(
        note.contains("no file `pool.rs` is in the workspace"),
        "{note}"
    );
}
