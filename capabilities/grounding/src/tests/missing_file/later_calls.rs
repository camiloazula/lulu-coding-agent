//! What the calls after a miss do to it: a read, a search or a listing of
//! its folder, a miss outside the workspace, a read that found the twin, and
//! the forms of the not-found error.

use super::*;

/// The result of a search whose hits are `hits`.
fn searched(hits: &str) -> String {
    let count = hits.lines().count();
    json!({"code": "ok", "data": {"hits": hits, "count": count, "truncated": false}}).to_string()
}

/// The result of a `bash` call that exited `exit`.
fn shell(exit: i32) -> String {
    json!({"code": "ok", "data": {"exit": exit, "output": "out"}}).to_string()
}

/// Whether the answer `It renders the pages.` after `step` on a turn that
/// missed `src/views.rs` (error `LISTING`: the folder `src`) is accepted.
async fn accepted_after(step: impl AsyncFnOnce(&GroundingCapability, &CapabilityContext)) -> bool {
    let (_dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "src/views.rs", LISTING).await;
    step(&cap, &ctx).await;
    matches!(
        answer(&cap, &ctx, "It renders the pages.").await,
        OutputVerdict::Accept
    )
}

#[tokio::test]
async fn a_read_under_the_folder_looks_into_the_miss() {
    for path in ["src/other.rs", "src/views/deep/mod.rs", "./src/../src/a.rs"] {
        assert!(
            accepted_after(async |cap, ctx| {
                call(cap, ctx, "read", json!({"path": path}), read_ok(path)).await;
            })
            .await,
            "{path}"
        );
    }
    // A file in another folder is no look at this one, nor is a folder above.
    for path in ["crates/x/src/lib.rs", "Cargo.toml", "srcs/a.rs"] {
        assert!(
            !accepted_after(async |cap, ctx| {
                call(cap, ctx, "read", json!({"path": path}), read_ok(path)).await;
            })
            .await,
            "{path}"
        );
    }
    // A write of another file is no look either.
    assert!(
        !accepted_after(async |cap, ctx| {
            call(cap, ctx, "write", json!({"path": "src/new.rs"}), OK.into()).await;
        })
        .await
    );
}

#[tokio::test]
async fn a_search_of_the_folder_or_one_that_hit_in_it_looks_into_the_miss() {
    for (tool, args, result) in [
        (
            "text_search",
            json!({"pattern": "x", "path": "src"}),
            searched(""),
        ),
        (
            "ast_search",
            json!({"pattern": "x", "path": "src/views"}),
            searched(""),
        ),
        (
            "text_search",
            json!({"pattern": "render"}),
            searched("src/alpha.rs:3: fn render()\ncrates/y/lib.rs:1: x"),
        ),
        (
            "ast_search",
            json!({"pattern": "fn $A()"}),
            searched("src/alpha.rs:3-5 [test]: fn a() {}"),
        ),
    ] {
        assert!(
            accepted_after(async |cap, ctx| {
                call(cap, ctx, tool, args.clone(), result.clone()).await;
            })
            .await,
            "{tool} {args}"
        );
    }
    for (args, result) in [
        // Another folder, a hit elsewhere, a context line, a failed search.
        (json!({"pattern": "x", "path": "crates"}), searched("")),
        (
            json!({"pattern": "x"}),
            searched("crates/y/lib.rs:1: src/a.rs:2: x"),
        ),
        (json!({"pattern": "x"}), searched("src/a.rs-3- context")),
        (
            json!({"pattern": "x", "path": "src"}),
            json!({"code": "error", "summary": "bad pattern", "error": "x"}).to_string(),
        ),
    ] {
        assert!(
            !accepted_after(async |cap, ctx| {
                call(cap, ctx, "text_search", args.clone(), result.clone()).await;
            })
            .await,
            "{args}"
        );
    }
}

#[tokio::test]
async fn a_shell_listing_of_the_folder_looks_into_the_miss() {
    for command in [
        "ls src",
        "ls -la ./src/",
        "find src -name '*.rs'",
        "tree -L 2 src",
        "fd rs src",
        "ls -R",
        "find . -type f | head",
        "find",
        "tree",
        "ls src | head -20",
    ] {
        assert!(
            accepted_after(async |cap, ctx| {
                call(cap, ctx, "bash", json!({"command": command}), shell(0)).await;
            })
            .await,
            "{command}"
        );
    }
    for (command, exit) in [
        ("ls crates", 0),
        ("ls", 0),
        ("ls src/views", 0),
        ("cat src/a.rs", 0),
        ("echo src", 0),
        ("cd src && ls", 0),
        ("ls src", 2),
        ("ls $(pwd)/src", 0),
    ] {
        assert!(
            !accepted_after(async |cap, ctx| {
                call(cap, ctx, "bash", json!({"command": command}), shell(exit)).await;
            })
            .await,
            "{command} exit {exit}"
        );
    }
}

#[test]
fn the_folders_a_shell_line_lists_are_read_from_its_words() {
    let at = |command: &str| listed_folders(command, Path::new("/w"));
    let list = |folder: &str, recursive: bool| Listed {
        folder: folder.into(),
        recursive,
    };
    assert_eq!(at("ls src"), vec![list("/w/src", false)]);
    assert_eq!(at("ls"), vec![list("/w", false)]);
    assert_eq!(
        at("ls -R src /abs"),
        vec![list("/w/src", true), list("/abs", true)]
    );
    assert_eq!(at("find src/a -type d"), vec![list("/w/src/a", true)]);
    assert_eq!(at("find"), vec![list("/w", true)]);
    assert_eq!(at("tree -L 2"), vec![list("/w", true)]);
    assert_eq!(at("fd pat src"), vec![list("/w/src", true)]);
    assert_eq!(at("fd pat"), vec![list("/w", true)]);
    assert_eq!(at("sudo ls ../x && cat f"), vec![list("/x", false)]);
    // After a `cd` only an absolute operand is known.
    assert_eq!(at("cd src && ls"), Vec::new());
    assert_eq!(at("cd src && ls /abs"), vec![list("/abs", false)]);
    assert_eq!(at("echo $(ls src)"), Vec::new());
    assert_eq!(at("cat src/a.rs"), Vec::new());
}

#[tokio::test]
async fn a_miss_outside_the_workspace_never_sends_the_model_to_read_there() {
    let (_dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "/elsewhere/notes/views.rs", SIMILAR).await;
    let feedback = retry(answer(&cap, &ctx, "It renders the pages.").await);
    assert!(
        feedback.contains("`/elsewhere/notes/views.rs`"),
        "{feedback}"
    );
    assert!(feedback.contains("not there"), "{feedback}");
    assert!(!feedback.contains("`read`"), "{feedback}");
    assert!(!feedback.contains("looked at"), "{feedback}");
    // Once, as for any miss.
    assert!(matches!(
        answer(&cap, &ctx, "It renders the pages.").await,
        OutputVerdict::Accept
    ));

    // Part (b) still applies, once; a miss in the workspace still reads.
    let (_dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "/elsewhere/notes/views.rs", SIMILAR).await;
    missed(&cap, &ctx, "src/views.rs", SIMILAR).await;
    let feedback = retry(answer(&cap, &ctx, "It renders the pages.").await);
    assert!(
        feedback.contains("`/elsewhere/notes/views.rs`"),
        "{feedback}"
    );
    let feedback = retry(answer(&cap, &ctx, "It renders the pages.").await);
    assert!(
        feedback.contains("`src/views.rs`") && feedback.contains("looked at"),
        "{feedback}"
    );
    let feedback = retry(answer(&cap, &ctx, "/elsewhere/notes/views.rs:3 defines it.").await);
    assert!(feedback.contains("describes"), "{feedback}");
    assert!(matches!(
        answer(&cap, &ctx, "/elsewhere/notes/views.rs:3 defines it.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn a_turn_without_a_miss_is_unaffected() {
    let (_dir, ctx, cap) = turn(&[]).await;
    assert!(matches!(
        answer(&cap, &ctx, "src/views.rs defines the pages.").await,
        OutputVerdict::Accept
    ));
    call(
        &cap,
        &ctx,
        "read",
        json!({"path": "src/views.rs"}),
        read_ok("src/views.rs"),
    )
    .await;
    // Another kind of failed read is no miss.
    call(
        &cap,
        &ctx,
        "read",
        json!({"path": "src/gone.rs"}),
        json!({"code": "error", "summary": "io error", "error": "denied"}).to_string(),
    )
    .await;
    assert!(matches!(
        answer(&cap, &ctx, "src/views.rs and src/gone.rs define the pages.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn a_read_that_found_the_twin_records_the_twin_as_the_file_read() {
    let (dir, ctx, cap) = turn(&["src/views/mod.rs"]).await;
    // The asked path was `src/views.rs`; the result is the twin's.
    call(
        &cap,
        &ctx,
        "read",
        json!({"path": "src/views.rs"}),
        read_ok("src/views/mod.rs"),
    )
    .await;
    assert_eq!(cap.lock().reads.unchanged_reads(), vec!["src/views/mod.rs"]);
    let twin = format!("{}/src/views/mod.rs", dir.path().display());
    assert!(cap.lock().reads.is_read(&twin));
    assert!(!cap
        .lock()
        .reads
        .is_read(&format!("{}/src/views.rs", dir.path().display())));
    // The twin is what the model may edit, and the asked path is no miss.
    let mut edit = json!({"path": "src/views/mod.rs", "old_str": "a", "new_str": "b"});
    assert!(matches!(
        cap.before_tool(&ctx, "edit", false, &mut edit).await,
        ToolGate::Proceed
    ));
    assert!(matches!(
        answer(&cap, &ctx, "`src/views.rs` defines the pages.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn a_read_keeps_the_path_as_the_model_spelled_it_when_the_result_names_the_same_file() {
    let (dir, ctx, cap) = turn(&[]).await;
    let absolute = format!("{}/src/lib.rs", dir.path().display());
    call(
        &cap,
        &ctx,
        "read",
        json!({"path": "src/lib.rs"}),
        read_ok(&absolute),
    )
    .await;
    assert_eq!(cap.lock().reads.unchanged_reads(), vec!["src/lib.rs"]);
}

#[test]
fn the_not_found_error_forms_are_read() {
    let parsed = |error: &str| parse_not_found(&not_found(error)).expect("a miss");
    assert_eq!(parsed("not found"), NotFound::default());
    assert_eq!(
        parsed(SIMILAR),
        NotFound {
            suggested: vec!["src/view.rs".into(), "src/views".into()],
            folder: None
        }
    );
    assert_eq!(
        parsed(LISTING),
        NotFound {
            suggested: Vec::new(),
            folder: Some("src".into())
        }
    );
    assert_eq!(
        parsed(NEAREST),
        NotFound {
            suggested: Vec::new(),
            folder: Some("x".into())
        }
    );
    assert_eq!(
        parsed("No file at that path, but \"src/views/mod.rs\" is there. Read that.").suggested,
        vec!["src/views/mod.rs"]
    );
    assert_eq!(
        parsed("No file at that path. Similar names in that folder: \"a \\\"b\\\".rs\".").suggested,
        vec!["a \"b\".rs"]
    );
    // Any other result is no miss.
    assert_eq!(parse_not_found(&read_ok("x.rs")), None);
    assert_eq!(
        parse_not_found(&json!({"code": "error", "summary": "io error"}).to_string()),
        None
    );
    assert_eq!(parse_not_found("not json"), None);
}
