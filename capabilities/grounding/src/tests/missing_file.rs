use super::*;
use crate::rules::missing_file::{
    describes, listed_folders, parse_not_found, says_missing, Listed, NotFound,
};
use capabilities_core::{FinishHooks, ToolGates, ToolResultHooks, TurnHooks};
use serde_json::json;

// ── R12 ──────────────────────────────────────────────────────────────

const OK: &str = r#"{"code":"ok"}"#;

const SIMILAR: &str =
    "No file at that path. Similar names in that folder: \"src/view.rs\", \"src/views/\".";
const LISTING: &str = "No file at that path, and no close name. \"src\" holds: \"alpha.rs\", \
                       \"views/\".";
const NEAREST: &str = "No file at that path, and no folder \"x/y\". The nearest folder there, \
                       \"x\", holds: \"a.rs\" and 3 more.";

/// The result of a `read` that found no file, with `error` as its text.
fn not_found(error: &str) -> String {
    json!({"code": "error", "summary": "file not found", "error": error}).to_string()
}

/// The result of a `read` that read `path`.
fn read_ok(path: &str) -> String {
    json!({"code": "ok", "summary": "read", "data": {"path": path, "excerpt": ""}}).to_string()
}

/// A capability for a turn in a workspace holding the `files`.
async fn turn(files: &[&str]) -> (tempfile::TempDir, CapabilityContext, GroundingCapability) {
    let dir = tempfile::tempdir().expect("workspace");
    for file in files {
        let path = dir.path().join(file);
        std::fs::create_dir_all(path.parent().expect("a folder")).unwrap();
        std::fs::write(path, "x\n").unwrap();
    }
    let mut ctx = CapabilityContext::detached();
    ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    let cap = GroundingCapability::new();
    cap.before_turn(&ctx).await.unwrap();
    (dir, ctx, cap)
}

async fn call(
    cap: &GroundingCapability,
    ctx: &CapabilityContext,
    tool: &str,
    args: Value,
    result: String,
) {
    cap.after_tool(ctx, tool, &args, &mut result.clone()).await;
}

/// A `read` of `path` that failed with `error`.
async fn missed(cap: &GroundingCapability, ctx: &CapabilityContext, path: &str, error: &str) {
    call(cap, ctx, "read", json!({ "path": path }), not_found(error)).await;
}

async fn answer(cap: &GroundingCapability, ctx: &CapabilityContext, text: &str) -> OutputVerdict {
    cap.before_finish(ctx, text).await
}

fn retry(verdict: OutputVerdict) -> String {
    match verdict {
        OutputVerdict::Retry(feedback) => feedback,
        OutputVerdict::Accept => panic!("expected a retry"),
    }
}

#[tokio::test]
async fn an_unresolved_miss_bounces_the_answer_naming_the_path_and_the_first_suggestion() {
    let (_dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "src/views.rs", SIMILAR).await;
    let feedback = retry(answer(&cap, &ctx, "The views module renders the pages.").await);
    assert!(feedback.contains("`src/views.rs`"), "{feedback}");
    assert!(feedback.contains("`src/view.rs`"), "{feedback}");
    assert!(feedback.contains("not there"), "{feedback}");
    assert!(!feedback.contains("src/views/"), "{feedback}");
}

#[tokio::test]
async fn the_unresolved_miss_names_the_folder_when_the_error_suggests_no_file() {
    let (_dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "src/views.rs", LISTING).await;
    let feedback = retry(answer(&cap, &ctx, "It renders the pages.").await);
    assert!(feedback.contains("`src/views.rs`"), "{feedback}");
    assert!(feedback.contains("`src`"), "{feedback}");

    // A plain `not found` names the asked path's own folder.
    let (_dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "src/ui/views.rs", "not found").await;
    let feedback = retry(answer(&cap, &ctx, "It renders the pages.").await);
    assert!(feedback.contains("`src/ui`"), "{feedback}");
}

#[tokio::test]
async fn the_unresolved_miss_bounces_once() {
    let (_dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "src/views.rs", SIMILAR).await;
    retry(answer(&cap, &ctx, "It renders the pages.").await);
    // The model was told once; an answer that still names nothing passes.
    assert!(matches!(
        answer(&cap, &ctx, "It renders the pages.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn reading_what_the_error_pointed_at_resolves_the_miss() {
    for (error, looked_at) in [
        (SIMILAR, "src/view.rs"),
        (SIMILAR, "src/views"),
        (LISTING, "src"),
        (NEAREST, "x"),
        ("not found", "src"),
    ] {
        let asked = if error == NEAREST {
            "x/y/z.rs"
        } else {
            "src/views.rs"
        };
        let (_dir, ctx, cap) = turn(&[]).await;
        missed(&cap, &ctx, asked, error).await;
        call(
            &cap,
            &ctx,
            "read",
            json!({"path": looked_at}),
            read_ok(looked_at),
        )
        .await;
        assert!(
            matches!(
                answer(&cap, &ctx, "It renders the pages.").await,
                OutputVerdict::Accept
            ),
            "{error} then a read of {looked_at}"
        );
    }
}

#[tokio::test]
async fn mapping_the_folder_resolves_the_miss_and_a_read_before_the_miss_does_not() {
    let (_dir, ctx, cap) = turn(&[]).await;
    call(&cap, &ctx, "read", json!({"path": "src"}), read_ok("src")).await;
    missed(&cap, &ctx, "src/views.rs", LISTING).await;
    // The folder was read before the miss: the miss still stands.
    retry(answer(&cap, &ctx, "It renders the pages.").await);

    let (_dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "src/views.rs", LISTING).await;
    call(&cap, &ctx, "repo_map", json!({"path": "src"}), OK.into()).await;
    assert!(matches!(
        answer(&cap, &ctx, "It renders the pages.").await,
        OutputVerdict::Accept
    ));

    // A map of the whole workspace looks at every folder in it.
    let (_dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "src/views.rs", LISTING).await;
    call(&cap, &ctx, "repo_map", json!({}), OK.into()).await;
    assert!(matches!(
        answer(&cap, &ctx, "It renders the pages.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn a_read_that_failed_again_does_not_resolve_the_miss() {
    let (_dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "src/views.rs", SIMILAR).await;
    missed(&cap, &ctx, "src/view.rs", "not found").await;
    retry(answer(&cap, &ctx, "It renders the pages.").await);
}

#[tokio::test]
async fn an_answer_that_says_the_file_is_not_there_passes() {
    for said in [
        "src/views.rs was not found, so I could not read it.",
        "The file does not exist.",
        "src/views.rs doesn't exist in this repo.",
        "There is no such file.",
        "That file isn\u{2019}t there.",
        "The module file is missing.",
        "Nothing is at that path: there is no views module.",
        "I couldn't find it.",
    ] {
        let (_dir, ctx, cap) = turn(&[]).await;
        missed(&cap, &ctx, "src/views.rs", SIMILAR).await;
        assert!(
            matches!(answer(&cap, &ctx, said).await, OutputVerdict::Accept),
            "{said}"
        );
    }
    for said in [
        "There is no src/views.rs.",
        "There's no src/views.rs.",
        "There isn't one.",
        "No file there.",
        "The file is missing.",
        "It is absent.",
        "It was removed, deleted, renamed or moved.",
        "The crate has no views module.",
        "The crate lacks it.",
        "It doesn't have it.",
        "It does not have it.",
        "It is not present.",
        "It is not there.",
    ] {
        assert!(says_missing(said), "{said}");
    }
    assert!(!says_missing(
        "It renders the pages and exists for the app."
    ));
}

/// An answer to a turn whose read of `src/views.rs` found nothing and whose
/// folder was read since, so only part (b) is left.
async fn cited_turn() -> (tempfile::TempDir, CapabilityContext, GroundingCapability) {
    let (dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "src/views.rs", SIMILAR).await;
    call(&cap, &ctx, "read", json!({"path": "src"}), read_ok("src")).await;
    (dir, ctx, cap)
}

#[tokio::test]
async fn citing_a_missing_path_as_existing_content_bounces() {
    for cited in [
        "`src/views.rs` defines the pages.",
        "./src/views.rs contains the render function.",
        "It renders the pages (src/views.rs:12).",
        "See src/views.rs:12:5 for the pages.",
        "In `src/views.rs`, the pages are rendered.",
        "src/views.rs is where the pages are rendered.",
        "src/views.rs has a function render.",
        "src/views.rs exports render and implements Page.",
        "ROOT/src/views.rs declares the pages.",
    ] {
        let (dir, ctx, cap) = cited_turn().await;
        let cited = cited.replace("ROOT", &dir.path().display().to_string());
        let feedback = retry(answer(&cap, &ctx, &cited).await);
        assert!(feedback.contains("`src/views.rs`"), "{cited}: {feedback}");
    }
}

#[tokio::test]
async fn an_answer_that_proposes_making_the_file_takes_it_as_not_there() {
    let (_dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "src/views.rs", SIMILAR).await;
    assert!(matches!(
        answer(&cap, &ctx, "I would create src/views.rs for the pages.").await,
        OutputVerdict::Accept
    ));
    // Making another file says nothing of this one.
    let (_dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "src/views.rs", SIMILAR).await;
    retry(answer(&cap, &ctx, "I would create src/other.rs for the pages.").await);
}

#[tokio::test]
async fn naming_a_missing_path_without_presenting_it_as_content_passes() {
    for said in [
        // Says it is not there, in the natural ways.
        "There is no src/views.rs; the module is src/views/mod.rs.",
        "There's no src/views.rs.",
        "There isn't a src/views.rs in this crate.",
        "src/views.rs was removed in the last commit.",
        "src/views.rs has been renamed to src/view.rs.",
        "src/views.rs lacks a body, since it is absent.",
        "The crate has no file src/views.rs.",
        "src/views.rs doesn't have any pages.",
        // Proposes making it.
        "Create src/views.rs to hold the pages.",
        "I would add src/views.rs, which defines the pages.",
        "A new file src/views.rs defines the pages.",
        "The pages would go in src/views.rs, which contains the render function.",
        "src/views.rs should be added, and it declares the pages.",
        // Names it with no sign it is there.
        "You asked about src/views.rs.",
        "The crates/x/src/views.rs file defines the pages.",
        "src/view.rs defines the pages.",
        "It renders the pages, as src/views.rs does.",
    ] {
        let (_dir, ctx, cap) = cited_turn().await;
        assert!(
            matches!(answer(&cap, &ctx, said).await, OutputVerdict::Accept),
            "{said}"
        );
    }
}

#[test]
fn a_sentence_describes_the_file_only_as_content_that_is_there() {
    let workspace = Path::new("/w");
    let at = |sentence: &str| describes(sentence, "/w/src/views.rs", workspace);
    assert!(at("src/views.rs defines render"));
    assert!(at("it is in src/views.rs:40"));
    assert!(at("in src/views.rs, render builds the page"));
    assert!(at("src/views.rs is where it lives"));
    assert!(at("`src/views.rs` has the function render"));
    assert!(!at("There is no src/views.rs"));
    assert!(!at("src/views.rs defines render, but it is missing"));
    assert!(!at("create src/views.rs, which defines render"));
    assert!(!at("src/views.rs renders pages"));
    assert!(!at("in the file src/views.rs it lives"));
    assert!(!at("lib.rs defines render"));
}

#[tokio::test]
async fn citing_a_missing_path_bounces_once() {
    let (_dir, ctx, cap) = cited_turn().await;
    retry(answer(&cap, &ctx, "src/views.rs defines the pages.").await);
    // Sent back once; the same answer again is accepted, with no budget spent.
    assert!(matches!(
        answer(&cap, &ctx, "src/views.rs defines the pages.").await,
        OutputVerdict::Accept
    ));

    // Each part has its one bounce: the unlooked miss, then the citation.
    let (_dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "src/views.rs", SIMILAR).await;
    retry(answer(&cap, &ctx, "It renders the pages.").await);
    retry(answer(&cap, &ctx, "src/views.rs defines the pages.").await);
    assert!(matches!(
        answer(&cap, &ctx, "src/views.rs defines the pages.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn a_later_read_of_the_same_path_clears_the_miss() {
    let (_dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "src/views.rs", SIMILAR).await;
    // The same file, spelled another way.
    call(
        &cap,
        &ctx,
        "read",
        json!({"path": "./src/views.rs"}),
        read_ok("src/views.rs"),
    )
    .await;
    assert!(matches!(
        answer(&cap, &ctx, "`src/views.rs` defines the pages.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn a_file_written_or_there_now_is_no_missing_file() {
    let (_dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "src/views.rs", SIMILAR).await;
    call(
        &cap,
        &ctx,
        "write",
        json!({"path": "src/views.rs"}),
        OK.into(),
    )
    .await;
    assert!(matches!(
        answer(&cap, &ctx, "I added src/views.rs, which defines the pages.").await,
        OutputVerdict::Accept
    ));

    // A shell line made the file.
    let (dir, ctx, cap) = turn(&[]).await;
    missed(&cap, &ctx, "src/views.rs", SIMILAR).await;
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/views.rs"), "x\n").unwrap();
    assert!(matches!(
        answer(&cap, &ctx, "src/views.rs defines the pages.").await,
        OutputVerdict::Accept
    ));
}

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
