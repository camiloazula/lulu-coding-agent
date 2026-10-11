//! The guide guard. The system prompt only names the project guide, and a weak
//! model skips a prompt rule to read it, so the first change of a session is
//! refused until the guide has been read. The refusal names the file and never
//! carries its text.

use super::stable_prefix::workspace_with_a_guide;
use super::*;

const GUIDE_MARKER: &str = "Guide-marker";

fn write_args() -> String {
    serde_json::json!({ "path": "out.txt", "content": "done\n" }).to_string()
}

#[tokio::test]
async fn the_first_write_waits_for_the_guide_and_then_runs() {
    let (dir, ctx, cap) = workspace_with_a_guide();
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("w1", "write", &write_args()),
        call_turn("r1", "read", &read_args("CLAUDE.md")),
        call_turn("w2", "write", &write_args()),
        text_turn("written"),
    ]);
    let requests = model.requests.clone();

    let result = runner_with(model, &dir, vec![cap])
        .run(ctx, "create out.txt", &[])
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 3, "{results:?}");
    assert!(
        results[0].contains("denied: read the project guide `CLAUDE.md`"),
        "{}",
        results[0]
    );
    assert!(
        !results[0].contains(GUIDE_MARKER),
        "the refusal names the file, not its text: {}",
        results[0]
    );
    assert!(
        results[1].contains(GUIDE_MARKER),
        "the guide reaches the model as its own read: {}",
        results[1]
    );
    assert!(
        dir.path().join("out.txt").exists(),
        "the write after the read ran: {}",
        results[2]
    );
    // The guide is never in the system message, before or after the guard.
    for request in requests.lock().expect("requests").iter() {
        assert!(
            !request.messages[0].text_content().contains(GUIDE_MARKER),
            "the system message holds no guide text"
        );
    }
}

#[tokio::test]
async fn reading_the_guide_through_bash_does_not_unlock_a_write() {
    let (dir, ctx, cap) = workspace_with_a_guide();
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("b1", "bash", r#"{"command":"cat CLAUDE.md"}"#),
        call_turn("w1", "write", &write_args()),
        text_turn("could not write"),
    ]);

    let result = runner_with(model, &dir, vec![cap])
        .run(ctx, "create out.txt", &[])
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert!(
        results[1].contains("denied: read the project guide"),
        "{}",
        results[1]
    );
    assert!(!dir.path().join("out.txt").exists());
}

#[tokio::test]
async fn a_second_turn_of_the_session_is_not_asked_again() {
    let (dir, ctx, cap) = workspace_with_a_guide();
    set_session_mode(&ctx, Mode::Bypass);
    let first = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("CLAUDE.md")),
        text_turn("read it"),
    ]);
    let history = runner_with(first, &dir, vec![cap.clone()])
        .run(ctx.clone(), "look at the guide", &[])
        .await
        .expect("the run ends")
        .new_messages;
    let second = ScriptedModel::new(vec![
        call_turn("w1", "write", &write_args()),
        text_turn("written"),
    ]);

    let result = runner_with(second, &dir, vec![cap])
        .run(ctx, "create out.txt", &history)
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert!(dir.path().join("out.txt").exists(), "{results:?}");
}

#[tokio::test]
async fn a_workspace_with_no_guide_writes_at_once() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let cap = capability_workspace_context::register();
    cap.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![dir.path().to_path_buf()]),
    );
    cap.configure(&config::Config::default());
    let model = ScriptedModel::new(vec![
        call_turn("w1", "write", &write_args()),
        text_turn("written"),
    ]);

    runner_with(model, &dir, vec![cap])
        .run(ctx, "create out.txt", &[])
        .await
        .expect("the run ends");

    assert!(dir.path().join("out.txt").exists());
}

#[tokio::test]
async fn a_refused_write_sent_again_with_nothing_between_is_still_a_repeat() {
    let (dir, ctx, cap) = workspace_with_a_guide();
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("w1", "write", &write_args()),
        call_turn("w2", "write", &write_args()),
        text_turn("could not write"),
    ]);

    let result = runner_with(model, &dir, vec![cap])
        .run(ctx, "create out.txt", &[])
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert!(
        results[0].contains("denied: read the project guide"),
        "{results:?}"
    );
    assert!(repeated(&results[1]), "{results:?}");
    assert!(!dir.path().join("out.txt").exists());
}

/// A refusal that the model fixes by reading is not a repeat when the same call
/// comes again: the grounding read-before-edit gate is the same case.
#[tokio::test]
async fn an_edit_refused_until_the_file_is_read_runs_when_sent_again_after_the_read() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let edit = serde_json::json!({
        "path": "notes.md",
        "old_str": "alpha-marker",
        "new_str": "beta-marker",
    })
    .to_string();
    let model = ScriptedModel::new(vec![
        call_turn("e1", "edit", &edit),
        call_turn("r1", "read", &read_args("notes.md")),
        call_turn("e2", "edit", &edit),
        text_turn("changed"),
    ]);

    let result = runner(model, &dir)
        .run(ctx, "change alpha to beta in notes.md", &[])
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert!(
        results[0].contains("denied: read `notes.md`"),
        "{results:?}"
    );
    assert!(!repeated(&results[2]), "{results:?}");
    assert_eq!(
        std::fs::read_to_string(dir.path().join("notes.md")).expect("fixture"),
        "beta-marker\n"
    );
}
