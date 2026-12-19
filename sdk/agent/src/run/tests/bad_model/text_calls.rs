//! Bad-model tests of calls written as text, reads through the shell, claims checked by the search.

use super::*;

#[tokio::test]
async fn an_xml_tool_call_in_text_runs_as_a_real_call() {
    let dialects = [
        "<function=read>\n<parameter=path>\nnotes.md\n</parameter>\n</function>",
        r#"<tool_call>{"name": "read", "arguments": {"path": "notes.md"}}</tool_call>"#,
    ];
    for dialect in dialects {
        let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
        let model =
            ScriptedModel::new(vec![text_turn(dialect), text_turn("It says alpha-marker.")]);
        let requests = model.requests.clone();

        let result = runner(model, &dir)
            .run_request(ctx, RunRequest::prompt("what is in notes.md?"))
            .await
            .expect("the run ends");

        let results = tool_results(&result.new_messages);
        assert_eq!(results.len(), 1, "{dialect}");
        assert!(
            results[0].contains("alpha-marker"),
            "{dialect}: {results:?}"
        );
        assert_eq!(result.end, RunEnd::Output("It says alpha-marker.".into()));
        assert_eq!(requests.lock().unwrap().len(), 2, "{dialect}");
    }
}

#[tokio::test]
async fn a_fenced_tool_call_in_text_runs_as_a_real_call() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let fenced = "I will read the file.\n```json\n{\"name\": \"read\", \"arguments\": {\"path\": \"notes.md\"}}\n```";
    let model = ScriptedModel::new(vec![text_turn(fenced), text_turn("It says alpha-marker.")]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what is in notes.md?"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 1);
    assert!(results[0].contains("alpha-marker"), "{results:?}");
    assert_eq!(result.end, RunEnd::Output("It says alpha-marker.".into()));
}

#[tokio::test]
async fn reading_through_bash_is_redirected_and_does_not_unlock_an_edit() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let edit = serde_json::json!({
        "path": "notes.md",
        "old_str": "alpha-marker",
        "new_str": "beta-marker",
    })
    .to_string();
    let model = ScriptedModel::new(vec![
        // A line that is only `cat notes.md` is run as a `read` of it (see
        // `shell_reads`); a pipe keeps it a shell line.
        call_turn("b1", "bash", r#"{"command":"cat notes.md | head -n 50"}"#),
        call_turn("e1", "edit", &edit),
        text_turn("I could not change it."),
    ]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("change alpha to beta in notes.md"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 2);
    // The shell read ran, and its result points at the right tool.
    assert!(results[0].contains("alpha-marker"), "{}", results[0]);
    assert!(results[0].contains("Use `read`"), "{}", results[0]);
    // Seeing the file through `cat` is not reading it: the edit is refused
    // and the file is untouched.
    assert!(
        results[1].contains("denied: read `notes.md` before editing it"),
        "{}",
        results[1]
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("notes.md")).expect("fixture"),
        "alpha-marker\n"
    );
}

#[tokio::test]
async fn a_command_that_finishes_in_time_is_never_refused() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", &bash_args("echo finished")),
        call_turn("b2", "bash", &bash_args("echo finished | tail -n 20")),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("say finished twice"))
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 2, "{results:?}");
    for body in &results {
        assert!(body.contains("finished"), "{body}");
        assert!(!body.contains("refused"), "{body}");
    }
}

#[tokio::test]
async fn a_claimed_count_that_contradicts_the_search_is_sent_back() {
    let (dir, ctx) = workspace(&[
        ("a.rs", "let needle = 1;\nlet other = 2;\n"),
        ("b.rs", "fn needle() {}\n// needle again\n"),
    ]);
    let model = ScriptedModel::new(vec![
        call_turn("s1", "text_search", r#"{"pattern":"needle"}"#),
        text_turn("I found 12 matches of `needle` in the workspace."),
        text_turn("I found 3 matches of `needle` in the workspace."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("how often does needle appear?"))
        .await
        .expect("the run ends");

    assert_eq!(
        result.end,
        RunEnd::Output("I found 3 matches of `needle` in the workspace.".into())
    );
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    let retry = requests[2]
        .messages
        .last()
        .map(Message::text_content)
        .unwrap_or_default();
    assert!(retry.contains("claims 12"), "{retry}");
    assert!(retry.contains("found 3 hit(s)"), "{retry}");
}

#[tokio::test]
async fn a_count_of_things_is_not_held_to_a_search_for_their_word() {
    let (dir, ctx) = workspace(&[("a.rs", "// plugins\n// plugins\n// plugins\n")]);
    let model = ScriptedModel::new(vec![
        call_turn("s1", "text_search", r#"{"pattern":"plugins"}"#),
        text_turn("There are 5 plugins installed."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("how many plugins are installed?"))
        .await
        .expect("the run ends");

    assert_eq!(
        result.end,
        RunEnd::Output("There are 5 plugins installed.".into())
    );
    assert_eq!(requests.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_count_the_model_stands_by_is_sent_back_once() {
    let (dir, ctx) = workspace(&[("a.rs", "let needle = 1;\nlet other = 2;\n")]);
    let model = ScriptedModel::new(vec![
        call_turn("s1", "text_search", r#"{"pattern":"needle"}"#),
        text_turn("I found 12 matches of `needle` in the workspace."),
        text_turn("I found 12 matches of `needle` in the workspace."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("how often does needle appear?"))
        .await
        .expect("the run ends");

    assert_eq!(
        result.end,
        RunEnd::Output("I found 12 matches of `needle` in the workspace.".into())
    );
    assert_eq!(requests.lock().unwrap().len(), 3);
}
