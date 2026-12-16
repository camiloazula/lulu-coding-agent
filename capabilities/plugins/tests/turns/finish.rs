//! The end of a turn: `after_finish`, failed edits, the egress gate and a cleaned reason.

use super::*;

#[tokio::test]
async fn after_finish_plugins_tidy_the_answer_in_folder_order() {
    let fixture = Fx::new();
    fixture.plugin(
        "a-first",
        &json!({ "after_finish": entry(&["append_answer", " [A]"]) }),
    );
    fixture.plugin(
        "b-second",
        &json!({ "after_finish": entry(&["append_answer", " [B]"]) }),
    );
    let model = ScriptedModel::new(vec![text("done")]);

    let result = fixture
        .runner(model, vec![], &fixture.capability())
        .run_request(fixture.context(), RunRequest::prompt("go"))
        .await
        .unwrap();

    assert_eq!(result.end, RunEnd::Output("done [A] [B]".into()));
}

#[tokio::test]
async fn a_failed_edit_hook_changes_nothing_and_a_failed_before_turn_aborts() {
    let fixture = Fx::new();
    std::fs::write(fixture.file("notes.md"), "alpha\n").unwrap();
    let broken = entry(&["exit3"]);
    fixture.plugin(
        "broken",
        &json!({
            "before_request": broken,
            "after_tool": broken,
            "before_finish": broken,
            "after_finish": broken,
            "after_turn": broken,
        }),
    );
    let model = ScriptedModel::new(vec![
        call("r1", "read", &json!({"path": "notes.md"})),
        text("done"),
    ]);
    let requests = model.requests.clone();

    let result = fixture
        .runner(model, vec![], &fixture.capability())
        .run_request(fixture.context(), RunRequest::prompt("read it"))
        .await
        .unwrap();

    // The no-op for an edit, `Accept` for `before_finish`.
    assert_eq!(result.end, RunEnd::Output("done".into()));
    assert!(tool_results(&requests.lock().unwrap())[0].contains("alpha"));

    let fixture = Fx::new();
    fixture.plugin("broken", &json!({ "before_turn": entry(&["exit3"]) }));
    let model = ScriptedModel::new(vec![text("never")]);
    let Err(error) = fixture
        .runner(model, vec![], &fixture.capability())
        .run_request(fixture.context(), RunRequest::prompt("go"))
        .await
    else {
        panic!("a failed before_turn must end the turn");
    };
    assert!(
        error
            .to_string()
            .contains("broken plugin's before_turn hook failed"),
        "{error}"
    );
}

#[tokio::test]
async fn the_egress_gate_denies_and_cannot_rewrite() {
    // A deny.
    let fixture = Fx::new();
    std::fs::write(fixture.file("notes.md"), "alpha\n").unwrap();
    fixture.plugin(
        "egress-deny",
        &json!({ "before_tool_egress": entry(&["deny_tool", "read"]) }),
    );
    let model = ScriptedModel::new(vec![
        call("r1", "read", &json!({"path": "notes.md"})),
        text("done"),
    ]);
    let requests = model.requests.clone();
    fixture
        .runner(model, vec![], &fixture.capability())
        .run_request(fixture.context(), RunRequest::prompt("read it"))
        .await
        .unwrap();
    let results = tool_results(&requests.lock().unwrap());
    assert!(
        results[0].contains("read is refused by the test plugin"),
        "{}",
        results[0]
    );
    assert!(!results[0].contains("alpha"));

    // `updated_args` is not a field of an egress reply: it fails the hook,
    // and a failed gate denies. The call is `write`, which `rewrite_path`
    // answers with `updated_args`.
    let fixture = Fx::new();
    fixture.plugin(
        "egress-rewrite",
        &json!({ "before_tool_egress": entry(&["rewrite_path", "docs/x.txt"]) }),
    );
    let model = ScriptedModel::new(vec![
        call("w1", "write", &json!({"path": "a.txt", "content": "x"})),
        text("done"),
    ]);
    let requests = model.requests.clone();
    fixture
        .runner(model, vec![], &fixture.capability())
        .run_request(fixture.context(), RunRequest::prompt("write it"))
        .await
        .unwrap();
    let results = tool_results(&requests.lock().unwrap());
    assert!(
        results[0].contains("egress-rewrite plugin's before_tool_egress gate failed"),
        "{}",
        results[0]
    );
    assert!(!fixture.file("a.txt").exists() && !fixture.file("docs/x.txt").exists());
}

// ---------------------------------------------------------------------------
// What a plugin may say to the model, and a plugin that changes under trust
// ---------------------------------------------------------------------------

/// A plugin's reason reaches the model as plain words of a bounded length:
/// no control character, and no more than 500 of them (and an ellipsis).
#[tokio::test]
async fn a_plugins_reason_is_cleaned_and_cut_before_the_model_sees_it() {
    // A gate's deny.
    let fixture = Fx::new();
    fixture.plugin("noisy", &json!({ "before_tool": entry(&["deny_noisy"]) }));
    let model = ScriptedModel::new(vec![
        call("b1", "bash", &json!({"command": "true"})),
        text("ok"),
    ]);
    let requests = model.requests.clone();
    fixture
        .runner(model, vec![], &fixture.capability())
        .run_request(fixture.context(), RunRequest::prompt("go"))
        .await
        .unwrap();
    let results = tool_results(&requests.lock().unwrap());
    let seen = &results[0];
    assert!(seen.contains("line one line two"), "{seen}");
    assert!(
        !seen.chars().any(|ch| ch.is_control() && ch != '\n'),
        "no control character: {seen:?}"
    );
    assert!(seen.chars().count() < 600, "cut: {}", seen.chars().count());
    assert!(seen.contains('…'), "the cut is shown: {seen}");

    // A before_turn abort: its reason is the error's text.
    let fixture = Fx::new();
    fixture.plugin(
        "stopper",
        &json!({ "before_turn": entry(&["abort", "not\ntoday\u{1b}[0m"]) }),
    );
    let Err(error) = fixture
        .runner(ScriptedModel::new(vec![]), vec![], &fixture.capability())
        .run_request(fixture.context(), RunRequest::prompt("go"))
        .await
    else {
        panic!("the turn must not run");
    };
    let error = error.to_string();
    assert!(error.contains("plugin stopper: not today[0m"), "{error:?}");
    assert!(
        !error.contains('\u{1b}') && !error.contains("not\ntoday"),
        "{error:?}"
    );

    // A before_finish retry: its feedback is sent to the model.
    let fixture = Fx::new();
    fixture.plugin(
        "picky",
        &json!({ "before_finish": entry(&["retry", "say\nmore\u{7}"]) }),
    );
    let model = ScriptedModel::new(vec![text("a"), text("b"), text("c"), text("d")]);
    let requests = model.requests.clone();
    fixture
        .runner(model, vec![], &fixture.capability())
        .run_request(fixture.context(), RunRequest::prompt("go"))
        .await
        .unwrap();
    let feedback: Vec<String> = requests
        .lock()
        .unwrap()
        .iter()
        .flat_map(|request| &request.messages)
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::Text { content: text } if text.contains("say more") => Some(text.to_string()),
            _ => None,
        })
        .collect();
    assert!(!feedback.is_empty(), "the feedback reached the model");
    assert!(
        feedback.iter().all(|text| !text.contains('\u{7}')),
        "{feedback:?}"
    );
}

/// A capability a rebuild created after the session began was never told it:
/// its plugins' `session_start` runs once, before their first turn, and not
/// again when a boundary reached it first.
#[tokio::test]
async fn a_capability_created_after_the_boundary_starts_the_session_at_its_first_turn() {
    let fixture = Fx::new();
    fixture.plugin(
        "watch",
        &json!({ "session_start": entry(&["record", "start"]) }),
    );

    // Created by a rebuild: no boundary reached it.
    let late = fixture.capability();
    late.before_turn(&fixture.context()).await.unwrap();
    late.before_turn(&fixture.context()).await.unwrap();
    let starts = fixture.recorded("watch", "start");
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert_eq!(starts[0]["params"]["source"], "new");

    // One a boundary reached already starts nothing more at its first turn.
    let fixture = Fx::new();
    fixture.plugin(
        "watch",
        &json!({ "session_start": entry(&["record", "start"]) }),
    );
    let early = fixture.capability();
    early.reset_session(SessionSource::Resume).await;
    early.before_turn(&fixture.context()).await.unwrap();
    let starts = fixture.recorded("watch", "start");
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert_eq!(starts[0]["params"]["source"], "resume");
}
