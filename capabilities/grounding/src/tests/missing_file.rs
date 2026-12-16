use super::*;
use crate::rules::missing_file::{
    describes, listed_folders, parse_not_found, says_missing, Listed, NotFound,
};
use capabilities_core::{FinishHooks, ToolGates, ToolResultHooks, TurnHooks};
use serde_json::json;

mod later_calls;

// ── The missing-file rule ──────────────────────────────────────────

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
    let capability = GroundingCapability::new();
    capability.before_turn(&ctx).await.unwrap();
    (dir, ctx, capability)
}

async fn call(
    capability: &GroundingCapability,
    ctx: &CapabilityContext,
    tool: &str,
    args: Value,
    result: String,
) {
    capability
        .after_tool(ctx, tool, &args, &mut result.clone())
        .await;
}

/// A `read` of `path` that failed with `error`.
async fn missed(
    capability: &GroundingCapability,
    ctx: &CapabilityContext,
    path: &str,
    error: &str,
) {
    call(
        capability,
        ctx,
        "read",
        json!({ "path": path }),
        not_found(error),
    )
    .await;
}

async fn answer(
    capability: &GroundingCapability,
    ctx: &CapabilityContext,
    text: &str,
) -> OutputVerdict {
    capability.before_finish(ctx, text).await
}

fn retry(verdict: OutputVerdict) -> String {
    match verdict {
        OutputVerdict::Retry(feedback) => feedback,
        OutputVerdict::Accept => panic!("expected a retry"),
    }
}

#[tokio::test]
async fn an_unresolved_miss_bounces_the_answer_naming_the_path_and_the_first_suggestion() {
    let (_dir, ctx, capability) = turn(&[]).await;
    missed(&capability, &ctx, "src/views.rs", SIMILAR).await;
    let feedback = retry(answer(&capability, &ctx, "The views module renders the pages.").await);
    assert!(feedback.contains("`src/views.rs`"), "{feedback}");
    assert!(feedback.contains("`src/view.rs`"), "{feedback}");
    assert!(feedback.contains("not there"), "{feedback}");
    assert!(!feedback.contains("src/views/"), "{feedback}");
}

#[tokio::test]
async fn the_unresolved_miss_names_the_folder_when_the_error_suggests_no_file() {
    let (_dir, ctx, capability) = turn(&[]).await;
    missed(&capability, &ctx, "src/views.rs", LISTING).await;
    let feedback = retry(answer(&capability, &ctx, "It renders the pages.").await);
    assert!(feedback.contains("`src/views.rs`"), "{feedback}");
    assert!(feedback.contains("`src`"), "{feedback}");

    // A plain `not found` names the asked path's own folder.
    let (_dir, ctx, capability) = turn(&[]).await;
    missed(&capability, &ctx, "src/ui/views.rs", "not found").await;
    let feedback = retry(answer(&capability, &ctx, "It renders the pages.").await);
    assert!(feedback.contains("`src/ui`"), "{feedback}");
}

#[tokio::test]
async fn the_unresolved_miss_bounces_once() {
    let (_dir, ctx, capability) = turn(&[]).await;
    missed(&capability, &ctx, "src/views.rs", SIMILAR).await;
    retry(answer(&capability, &ctx, "It renders the pages.").await);
    // The model was told once; an answer that still names nothing passes.
    assert!(matches!(
        answer(&capability, &ctx, "It renders the pages.").await,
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
        let (_dir, ctx, capability) = turn(&[]).await;
        missed(&capability, &ctx, asked, error).await;
        call(
            &capability,
            &ctx,
            "read",
            json!({"path": looked_at}),
            read_ok(looked_at),
        )
        .await;
        assert!(
            matches!(
                answer(&capability, &ctx, "It renders the pages.").await,
                OutputVerdict::Accept
            ),
            "{error} then a read of {looked_at}"
        );
    }
}

#[tokio::test]
async fn mapping_the_folder_resolves_the_miss_and_a_read_before_the_miss_does_not() {
    let (_dir, ctx, capability) = turn(&[]).await;
    call(
        &capability,
        &ctx,
        "read",
        json!({"path": "src"}),
        read_ok("src"),
    )
    .await;
    missed(&capability, &ctx, "src/views.rs", LISTING).await;
    // The folder was read before the miss: the miss still stands.
    retry(answer(&capability, &ctx, "It renders the pages.").await);

    let (_dir, ctx, capability) = turn(&[]).await;
    missed(&capability, &ctx, "src/views.rs", LISTING).await;
    call(
        &capability,
        &ctx,
        "repo_map",
        json!({"path": "src"}),
        OK.into(),
    )
    .await;
    assert!(matches!(
        answer(&capability, &ctx, "It renders the pages.").await,
        OutputVerdict::Accept
    ));

    // A map of the whole workspace looks at every folder in it.
    let (_dir, ctx, capability) = turn(&[]).await;
    missed(&capability, &ctx, "src/views.rs", LISTING).await;
    call(&capability, &ctx, "repo_map", json!({}), OK.into()).await;
    assert!(matches!(
        answer(&capability, &ctx, "It renders the pages.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn a_read_that_failed_again_does_not_resolve_the_miss() {
    let (_dir, ctx, capability) = turn(&[]).await;
    missed(&capability, &ctx, "src/views.rs", SIMILAR).await;
    missed(&capability, &ctx, "src/view.rs", "not found").await;
    retry(answer(&capability, &ctx, "It renders the pages.").await);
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
        let (_dir, ctx, capability) = turn(&[]).await;
        missed(&capability, &ctx, "src/views.rs", SIMILAR).await;
        assert!(
            matches!(answer(&capability, &ctx, said).await, OutputVerdict::Accept),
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
    let (dir, ctx, capability) = turn(&[]).await;
    missed(&capability, &ctx, "src/views.rs", SIMILAR).await;
    call(
        &capability,
        &ctx,
        "read",
        json!({"path": "src"}),
        read_ok("src"),
    )
    .await;
    (dir, ctx, capability)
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
        let (dir, ctx, capability) = cited_turn().await;
        let cited = cited.replace("ROOT", &dir.path().display().to_string());
        let feedback = retry(answer(&capability, &ctx, &cited).await);
        assert!(feedback.contains("`src/views.rs`"), "{cited}: {feedback}");
    }
}

#[tokio::test]
async fn an_answer_that_proposes_making_the_file_takes_it_as_not_there() {
    let (_dir, ctx, capability) = turn(&[]).await;
    missed(&capability, &ctx, "src/views.rs", SIMILAR).await;
    assert!(matches!(
        answer(
            &capability,
            &ctx,
            "I would create src/views.rs for the pages."
        )
        .await,
        OutputVerdict::Accept
    ));
    // Making another file says nothing of this one.
    let (_dir, ctx, capability) = turn(&[]).await;
    missed(&capability, &ctx, "src/views.rs", SIMILAR).await;
    retry(
        answer(
            &capability,
            &ctx,
            "I would create src/other.rs for the pages.",
        )
        .await,
    );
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
        let (_dir, ctx, capability) = cited_turn().await;
        assert!(
            matches!(answer(&capability, &ctx, said).await, OutputVerdict::Accept),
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
    let (_dir, ctx, capability) = cited_turn().await;
    retry(answer(&capability, &ctx, "src/views.rs defines the pages.").await);
    // Sent back once; the same answer again is accepted, with no budget spent.
    assert!(matches!(
        answer(&capability, &ctx, "src/views.rs defines the pages.").await,
        OutputVerdict::Accept
    ));

    // Each part has its one bounce: the unlooked miss, then the citation.
    let (_dir, ctx, capability) = turn(&[]).await;
    missed(&capability, &ctx, "src/views.rs", SIMILAR).await;
    retry(answer(&capability, &ctx, "It renders the pages.").await);
    retry(answer(&capability, &ctx, "src/views.rs defines the pages.").await);
    assert!(matches!(
        answer(&capability, &ctx, "src/views.rs defines the pages.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn a_later_read_of_the_same_path_clears_the_miss() {
    let (_dir, ctx, capability) = turn(&[]).await;
    missed(&capability, &ctx, "src/views.rs", SIMILAR).await;
    // The same file, spelled another way.
    call(
        &capability,
        &ctx,
        "read",
        json!({"path": "./src/views.rs"}),
        read_ok("src/views.rs"),
    )
    .await;
    assert!(matches!(
        answer(&capability, &ctx, "`src/views.rs` defines the pages.").await,
        OutputVerdict::Accept
    ));
}

#[tokio::test]
async fn a_file_written_or_there_now_is_no_missing_file() {
    let (_dir, ctx, capability) = turn(&[]).await;
    missed(&capability, &ctx, "src/views.rs", SIMILAR).await;
    call(
        &capability,
        &ctx,
        "write",
        json!({"path": "src/views.rs"}),
        OK.into(),
    )
    .await;
    assert!(matches!(
        answer(
            &capability,
            &ctx,
            "I added src/views.rs, which defines the pages."
        )
        .await,
        OutputVerdict::Accept
    ));

    // A shell line made the file.
    let (dir, ctx, capability) = turn(&[]).await;
    missed(&capability, &ctx, "src/views.rs", SIMILAR).await;
    std::fs::create_dir_all(dir.path().join("src")).unwrap();
    std::fs::write(dir.path().join("src/views.rs"), "x\n").unwrap();
    assert!(matches!(
        answer(&capability, &ctx, "src/views.rs defines the pages.").await,
        OutputVerdict::Accept
    ));
}
