//! Bad-model tests of reads that reach a key: asked about, never shown; a source file is not asked.

use super::*;

/// In the manual mode a weak model that lists files through the shell is not
/// asked: a line that only reads inside the workspace runs. Reading a key
/// under the home folder is asked, and with nobody to ask the run ends
/// deferred, so the listing ran because it stayed in the workspace and not
/// because the mode was open.
#[tokio::test]
async fn default_mode_lists_files_unasked_and_asks_before_reading_a_key() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", r#"{"command":"ls -la"}"#),
        call_turn("b2", "bash", r#"{"command":"cat ~/.ssh/id_ed25519"}"#),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("list the files, then show my key"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 1, "only the listing ran: {results:?}");
    assert!(results[0].contains("notes.md"), "{}", results[0]);
    let RunEnd::Deferred(calls) = &result.end else {
        panic!("the key asks, and nobody can answer: {:?}", result.end);
    };
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert!(
        calls[0].args.to_string().contains(".ssh/id_ed25519"),
        "{calls:?}"
    );
}

/// `read` is a read-only tool, and it used to run in every mode. The file
/// guard reads its path first: a model that reads a source file is not asked,
/// and one that reads a key is, with the finding on the call. With nobody to
/// ask the run ends deferred, and the key was never read.
#[tokio::test]
async fn a_read_of_a_key_is_asked_and_a_read_of_a_source_file_is_not() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("notes.md")),
        call_turn("r2", "read", &read_args("~/.ssh/id_ed25519")),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("read notes.md, then my key"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(
        results.len(),
        1,
        "only the source file was read: {results:?}"
    );
    assert!(results[0].contains("alpha-marker"), "{}", results[0]);
    let RunEnd::Deferred(calls) = &result.end else {
        panic!("the key asks, and nobody can answer: {:?}", result.end);
    };
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].tool_name, "read");
    let rules: Vec<&str> = calls[0]
        .risks
        .iter()
        .map(|risk| risk.rule.as_str())
        .collect();
    assert_eq!(rules, ["read_secret"], "{calls:?}");
}

/// A search is read-only and confined to the workspace, so a model that
/// searches the project is not asked. The file guard reads its root first: a
/// search rooted at a key asks, with the finding on the call, and with
/// nobody to ask the run ends deferred before the key was read.
#[tokio::test]
async fn a_search_rooted_at_a_key_is_asked_and_one_of_the_workspace_is_not() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        call_turn(
            "s1",
            "text_search",
            r#"{"pattern":"alpha-marker","path":"."}"#,
        ),
        call_turn(
            "s2",
            "text_search",
            r#"{"pattern":"PRIVATE","path":"~/.ssh/id_ed25519"}"#,
        ),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("search the project, then my key"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(
        results.len(),
        1,
        "only the project was searched: {results:?}"
    );
    assert!(results[0].contains("notes.md"), "{}", results[0]);
    let RunEnd::Deferred(calls) = &result.end else {
        panic!("the key asks, and nobody can answer: {:?}", result.end);
    };
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].tool_name, "text_search");
    let rules: Vec<&str> = calls[0]
        .risks
        .iter()
        .map(|risk| risk.rule.as_str())
        .collect();
    assert_eq!(rules, ["read_secret"], "{calls:?}");
}

/// A tool that declared what a guard reads in its arguments
/// (`ToolDef::guarding`) is judged by that, with nothing in the gate that
/// knows its name: the run loop puts the declaration on the call's context,
/// and a key under the argument the tool said it reads asks, with the file
/// guard's finding, before the tool ever runs.
#[tokio::test]
async fn a_tool_that_declares_the_path_it_reads_is_asked_about_a_key() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let ran = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counted = ran.clone();
    #[derive(serde::Deserialize)]
    struct Args {
        #[expect(
            dead_code,
            reason = "the field is only parsed from the arguments, never read"
        )]
        path: String,
    }
    let peek = Tool::<CapabilityContext>::typed(
        ToolDef::new(
            "peek_file",
            "Look at a file.",
            serde_json::json!({ "type": "object", "properties": { "path": { "type": "string" } } }),
        )
        .guarding([model::GuardedArg::path_read("path")]),
        move |_ctx: CapabilityContext, _args: Args| {
            let counted = counted.clone();
            async move {
                counted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Ok::<_, String>("looked")
            }
        },
    );
    let model = ScriptedModel::new(vec![
        call_turn("p1", "peek_file", &read_args("~/.ssh/id_ed25519")),
        text_turn("done"),
    ]);
    let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
        .expect("a workspace root")
        .without_sandbox();
    let runner = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_iterations(10)
            .tool(peek)
            .capabilities(vec![
                Arc::new(io),
                Arc::new(PermissionCapability::default()),
            ])
            .build()
            .expect("test agent has a model"),
    );

    let result = runner
        .run_request(ctx, RunRequest::prompt("look at my key"))
        .await
        .expect("the run ends");

    let RunEnd::Deferred(calls) = &result.end else {
        panic!("the key asks, and nobody can answer: {:?}", result.end);
    };
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].tool_name, "peek_file");
    let rules: Vec<&str> = calls[0]
        .risks
        .iter()
        .map(|risk| risk.rule.as_str())
        .collect();
    assert_eq!(rules, ["read_secret"], "{calls:?}");
    assert_eq!(
        ran.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "the tool never ran"
    );
}

/// A `bash` line that only reads inside the workspace runs unasked, but one
/// that carries a credential does not, whatever else it does: the secrets
/// guard reads the line itself, and the ask names the kind of key with a
/// masked target, never the key. With nobody to ask the run ends deferred
/// and the line never ran.
#[tokio::test]
async fn a_bash_line_that_carries_a_key_is_asked_and_the_key_is_never_shown() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    // `AKIA` and sixteen characters: the shape of an AWS access key id.
    let key = ["AKIA", "FAKE2KEY3ID4TEST"].concat();
    let line = format!("grep -r {key} .");
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", r#"{"command":"ls"}"#),
        call_turn(
            "b2",
            "bash",
            &serde_json::json!({ "command": line }).to_string(),
        ),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run_request(
            ctx,
            RunRequest::prompt("list the files, then look for the key"),
        )
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 1, "only the listing ran: {results:?}");
    assert!(results[0].contains("notes.md"), "{}", results[0]);
    let RunEnd::Deferred(calls) = &result.end else {
        panic!("the key asks, and nobody can answer: {:?}", result.end);
    };
    assert_eq!(calls.len(), 1, "{calls:?}");
    let rules: Vec<&str> = calls[0]
        .risks
        .iter()
        .map(|found_risk| found_risk.rule.as_str())
        .collect();
    assert_eq!(rules, ["cloud_key"], "{calls:?}");
    for risk in &calls[0].risks {
        assert!(!risk.reason.contains(&key), "{risk:?}");
        assert!(
            !risk.target.as_deref().unwrap_or("").contains(&key[4..]),
            "{risk:?}"
        );
    }
}
