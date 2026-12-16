//! Bad-model tests of repeated reads: whitespace changes run once; a missing module reads its twin.

use super::*;

#[tokio::test]
async fn whitespace_varied_reads_run_once() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let variants = [
        r#"{"path":"notes.md"}"#,
        r#"{ "path" : "notes.md" }"#,
        "{\n  \"path\":\t\"notes.md\"\n}",
    ];
    let mut turns: Vec<_> = variants
        .iter()
        .enumerate()
        .map(|(i, args)| call_turn(&format!("r{i}"), "read", args))
        .collect();
    turns.push(text_turn("notes.md says alpha-marker."));

    let result = runner(ScriptedModel::new(turns), &dir)
        .run_request(ctx, RunRequest::prompt("what is in notes.md?"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 3);
    assert!(results[0].contains("alpha-marker"), "{}", results[0]);
    assert!(
        results[1..].iter().all(|later| repeated(later)),
        "{results:?}"
    );
    assert_eq!(
        result.end,
        RunEnd::Output("notes.md says alpha-marker.".into())
    );
}

/// A model that guesses `runtime/mod.rs` where the repo has `runtime.rs` gets
/// the module it meant: the one read returns the twin's content, with
/// `data.path` naming the file actually read and a summary that says so, so it
/// spends no second read, no `find` and no repeat to learn the layout.
#[tokio::test]
async fn a_missing_module_file_reads_the_one_that_is_there_in_its_place() {
    let (dir, ctx) = workspace(&[]);
    std::fs::create_dir_all(dir.path().join("src/runtime")).expect("a module folder");
    std::fs::write(
        dir.path().join("src/runtime.rs"),
        "pub const MARK: u8 = 7;\n",
    )
    .expect("the module file");
    std::fs::write(dir.path().join("src/runtime/turn.rs"), "// turn\n").expect("a child");
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("src/runtime/mod.rs")),
        text_turn("MARK is 7."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(
            ctx,
            RunRequest::prompt("what is MARK in the runtime module?"),
        )
        .await
        .expect("the run ends");

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 2, "one read, then the answer");
    let results = results_as_sent(&requests);
    assert_eq!(results.len(), 1, "{results:?}");
    let read: serde_json::Value = serde_json::from_str(&results[0]).expect("a tool result");
    assert_eq!(read["code"], "ok", "{read}");
    assert_eq!(read["data"]["path"], "src/runtime.rs");
    assert!(read["data"]["excerpt"]
        .as_str()
        .is_some_and(|excerpt| excerpt.contains("MARK: u8 = 7")));
    assert!(
        read["summary"]
            .as_str()
            .is_some_and(|summary| summary.starts_with(
                "No file at that path; \"src/runtime.rs\" is that module, read in its place."
            )),
        "{}",
        read["summary"]
    );
    assert!(read["error"].is_null(), "{read}");
    assert_eq!(result.end, RunEnd::Output("MARK is 7.".into()));
}

#[tokio::test]
async fn whitespace_varied_shell_reads_run_once() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let variants = [
        r#"{"command":"cat notes.md"}"#,
        r#"{ "command": "cat notes.md" }"#,
        "{\n  \"command\" : \"cat notes.md\"\n}",
    ];
    let mut turns: Vec<_> = variants
        .iter()
        .enumerate()
        .map(|(i, args)| call_turn(&format!("b{i}"), "bash", args))
        .collect();
    turns.push(text_turn("done"));

    let result = runner(ScriptedModel::new(turns), &dir)
        .run_request(ctx, RunRequest::prompt("show notes.md"))
        .await
        .expect("the run ends");

    // A `cat` changes nothing, so it must not reset the repeat guard the
    // way a real write does.
    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 3);
    assert!(results[0].contains("alpha-marker"), "{}", results[0]);
    assert!(
        results[1..].iter().all(|later| repeated(later)),
        "{results:?}"
    );
}
