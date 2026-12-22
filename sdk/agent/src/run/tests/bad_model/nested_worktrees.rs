//! A weak model counts and searches with the shell, and a folder that holds
//! other checkouts of the repository (linked git worktrees, one per session
//! under `.claude/worktrees`) holds a second copy of every file: a `find` that
//! counted 4,220 Rust files where the checkout has 1,062 was one of them. The
//! in-process tools leave those checkouts out, and a shell line cannot be made
//! to, so its result names them. Each test plays that through the real run
//! loop and the real io tools.

use super::*;

/// A repository with a file of its own and three linked worktrees below it,
/// each a copy of `lib.rs`, laid out as `git worktree add` leaves them.
fn repository_with_copies() -> (tempfile::TempDir, CapabilityContext) {
    let (dir, ctx) = workspace(&[("main.rs", "fn main() {}\n")]);
    let root = dunce::canonicalize(dir.path()).expect("a real folder");
    std::fs::create_dir_all(root.join(".git/worktrees")).expect("a git folder");
    std::fs::write(root.join(".git/config"), "[core]\n\tbare = false\n").expect("a config");
    for name in ["a", "b", "c"] {
        let copy = root.join("copies").join(name);
        let admin = root.join(".git/worktrees").join(name);
        std::fs::create_dir_all(&admin).expect("an admin folder");
        std::fs::write(admin.join("commondir"), "../..\n").expect("commondir");
        std::fs::write(
            admin.join("gitdir"),
            format!("{}\n", copy.join(".git").display()),
        )
        .expect("the back-link");
        std::fs::create_dir_all(&copy).expect("a checkout");
        std::fs::write(copy.join(".git"), format!("gitdir: {}\n", admin.display()))
            .expect("the pointer");
        std::fs::write(copy.join("lib.rs"), "pub fn lib() {}\n").expect("a copy");
    }
    let mut ctx = ctx;
    ctx.session.workspace_dirs = Arc::from([root]);
    (dir, ctx)
}

/// The `bash` results of the run, as the model was sent them.
fn bash_results(requests: &[CompletionRequest]) -> Vec<serde_json::Value> {
    results_as_sent(requests)
        .iter()
        .map(|result| serde_json::from_str(result).expect("a tool result"))
        .collect()
}

/// A `find` that counts files through the checkouts is told it did; one that
/// leaves them out, and one that does not search, is not.
#[tokio::test]
async fn a_find_that_counts_another_checkout_is_told_so_and_an_excluding_one_is_not() {
    let (dir, ctx) = repository_with_copies();
    set_session_mode(&ctx, Mode::Bypass);
    let find = r#"{"command":"find . -name '*.rs' | wc -l"}"#;
    let excluding = r#"{"command":"find . -name '*.rs' -not -path './copies/*' | wc -l"}"#;
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", find),
        call_turn("b2", "bash", excluding),
        call_turn("b3", "bash", r#"{"command":"echo done"}"#),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("how many Rust files are there?"))
        .await
        .expect("the run ends");

    let results = bash_results(&requests.lock().unwrap());
    assert_eq!(results.len(), 3, "{results:?}");
    // The count includes the three copies: four files, not one.
    assert!(
        results[0]["data"]["output"]
            .as_str()
            .is_some_and(|out| out.trim() == "4"),
        "{}",
        results[0]
    );
    let note = results[0]["data"]["nested_worktrees"]
        .as_str()
        .expect("the count went through the checkouts and says so");
    assert!(
        note.contains("`.` holds 3 other checkouts of this repository"),
        "{note}"
    );
    assert!(
        note.contains("`copies/a`, `copies/b`, `copies/c`"),
        "{note}"
    );
    assert!(note.contains("any count made from it"), "{note}");
    assert!(note.contains("-not -path './copies/a/*'"), "{note}");
    assert!(note.len() <= 500, "{}", note.len());
    // The same line that leaves them out counts this checkout's one file, and says nothing.
    assert!(
        results[1]["data"]["output"]
            .as_str()
            .is_some_and(|out| out.trim() == "1"),
        "{}",
        results[1]
    );
    assert!(
        results[1]["data"].get("nested_worktrees").is_none(),
        "{}",
        results[1]
    );
    assert!(
        results[2]["data"].get("nested_worktrees").is_none(),
        "{}",
        results[2]
    );
}

/// The note rides on each result that earns it, not once a turn: a model that
/// runs the same kind of count again is told again.
#[tokio::test]
async fn the_note_is_said_each_time_a_line_goes_through_the_checkouts() {
    let (dir, ctx) = repository_with_copies();
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", r#"{"command":"find . -name '*.rs' | wc -l"}"#),
        call_turn("b2", "bash", r#"{"command":"grep -rl 'pub fn' . | wc -l"}"#),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    runner(model, &dir)
        .run_request(
            ctx,
            RunRequest::prompt("count the Rust files and the public functions"),
        )
        .await
        .expect("the run ends");

    let results = bash_results(&requests.lock().unwrap());
    assert_eq!(results.len(), 2, "{results:?}");
    for result in &results {
        assert!(result["data"]["nested_worktrees"].is_string(), "{result}");
    }
    assert!(results[1]["data"]["nested_worktrees"]
        .as_str()
        .is_some_and(|note| note.contains("`text_search`")));
}

/// A later stage of the pipeline that takes the checkouts out again makes the
/// count right, so there is nothing to say: a note there would be false.
#[tokio::test]
async fn a_pipeline_that_filters_the_checkouts_out_is_not_told_it_counted_them() {
    let (dir, ctx) = repository_with_copies();
    set_session_mode(&ctx, Mode::Bypass);
    let filtered = r#"{"command":"find . -name '*.rs' | grep -v copies | wc -l"}"#;
    let counted = r#"{"command":"find . -name '*.rs' | sort | wc -l"}"#;
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", filtered),
        call_turn("b2", "bash", counted),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("how many Rust files are there?"))
        .await
        .expect("the run ends");

    let results = bash_results(&requests.lock().unwrap());
    assert_eq!(results.len(), 2, "{results:?}");
    // The filtered count is this checkout's one file, and says nothing.
    assert!(
        results[0]["data"]["output"]
            .as_str()
            .is_some_and(|out| out.trim() == "1"),
        "{}",
        results[0]
    );
    assert!(
        results[0]["data"].get("nested_worktrees").is_none(),
        "{}",
        results[0]
    );
    // One that only sorts the list still counted all four.
    assert!(
        results[1]["data"]["nested_worktrees"].is_string(),
        "{}",
        results[1]
    );
}

/// An in-process search leaves a nested checkout out and, when that is why it
/// found nothing, names it; a search rooted inside the checkout finds the copy.
#[tokio::test]
async fn a_search_leaves_a_nested_worktree_out_and_a_search_inside_it_finds_it() {
    let (dir, ctx) = repository_with_copies();
    let code = capability_code::register();
    let backend = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
        .expect("a workspace root")
        .without_sandbox();
    code.bind_resources(&capabilities_core::CapabilityResources::new(Some(
        Arc::new(backend),
    )));
    let searches = [
        (
            "text_search",
            serde_json::json!({ "pattern": "pub fn lib" }),
            serde_json::json!({ "pattern": "pub fn lib", "path": "copies/a" }),
        ),
        (
            "ast_search",
            serde_json::json!({ "pattern": "pub fn $N() {}", "language": "rust" }),
            serde_json::json!({ "pattern": "pub fn $N() {}", "language": "rust", "path": "copies/a" }),
        ),
    ];
    for (tool, whole, inside) in searches {
        let model = ScriptedModel::new(vec![
            call_turn("s1", tool, &whole.to_string()),
            call_turn("s2", tool, &inside.to_string()),
            text_turn("done"),
        ]);
        let requests = model.requests.clone();
        runner_with_tools(model, &dir, Vec::new(), None, code.tools())
            .run_request(ctx.clone(), RunRequest::prompt("where is `lib` defined?"))
            .await
            .expect("the run ends");

        let results = bash_results(&requests.lock().unwrap());
        assert_eq!(results.len(), 2, "{tool}: {results:?}");
        assert_eq!(results[0]["data"]["count"], 0, "{tool}: {}", results[0]);
        let said = results[0]["data"]["worktrees_not_searched"]
            .as_str()
            .unwrap_or_else(|| panic!("{tool}: a zero names the copies: {}", results[0]));
        assert!(said.contains("3 other checkouts"), "{tool}: {said}");
        assert!(said.contains("set `path` to it"), "{tool}: {said}");
        assert_eq!(results[1]["data"]["count"], 1, "{tool}: {}", results[1]);
        assert!(
            results[1]["data"]["hits"]
                .as_str()
                .is_some_and(|hits| hits.starts_with("copies/a/lib.rs")),
            "{tool}: {}",
            results[1]
        );
        assert!(
            results[1]["data"].get("worktrees_not_searched").is_none(),
            "{tool}: {}",
            results[1]
        );
    }
}
