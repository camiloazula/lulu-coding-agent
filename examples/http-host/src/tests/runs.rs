//! Runs over real TCP: a deferred call resumed, a denied one, streamed
//! text, and a resume with nothing pending.

use super::*;

/// The approval round trip crosses two requests to two
/// separately built hosts, with the conversation carried by the client.
#[tokio::test]
async fn a_deferred_write_resumes_on_a_freshly_started_host() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let file = workspace.path().join("hello.txt");

    let deferred = deferred_write(workspace.path()).await;
    assert_eq!(deferred["type"], "deferred");
    assert_eq!(
        deferred["calls"],
        json!([{
            "call_id": "w1",
            "tool_name": "write",
            "args": {"path": "hello.txt", "content": "hi\n"},
        }])
    );
    assert!(!file.exists(), "a deferred call does not run");
    let history = deferred["history"].clone();

    let fresh = start_host(workspace.path(), vec![text_turn(&["Created hello.txt."])]).await;
    let frames = post_turn(
        fresh,
        &json!({
            "history": history,
            "decisions": [{"call_id": "w1", "decision": "approve"}],
        }),
    )
    .await;

    assert!(kinds(&frames).contains(&"tool_end"), "{frames:?}");
    let output = terminal(&frames);
    assert_eq!(output["type"], "output", "{output}");
    assert_eq!(output["text"], "Created hello.txt.");
    assert_eq!(
        std::fs::read_to_string(&file).expect("the approved write ran"),
        "hi\n"
    );
    let sent = history.as_array().expect("history is a list");
    let returned = output["history"].as_array().expect("history is a list");
    assert!(returned.len() > sent.len());
    assert_eq!(&returned[..sent.len()], sent.as_slice());
}

#[tokio::test]
async fn a_denied_call_never_runs_and_the_run_still_answers() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let deferred = deferred_write(workspace.path()).await;

    let fresh = start_host(workspace.path(), vec![text_turn(&["Left it alone."])]).await;
    let frames = post_turn(
        fresh,
        &json!({
            "history": deferred["history"],
            "decisions": [{"call_id": "w1", "decision": "deny", "reason": "not today"}],
        }),
    )
    .await;

    let output = terminal(&frames);
    assert_eq!(output["type"], "output", "{output}");
    assert!(!workspace.path().join("hello.txt").exists());
    assert!(output["history"].to_string().contains("not today"));
}

#[tokio::test]
async fn text_streams_before_the_terminal_frame() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), vec![text_turn(&["Hel", "lo"])]).await;

    let frames = post_turn(host, &json!({"message": "hi"})).await;

    // The response's counted request follows its text.
    assert_eq!(
        kinds(&frames),
        ["text_delta", "text_delta", "context", "output"]
    );
    assert_eq!(frames[0]["text"], "Hel");
    assert_eq!(frames[1]["text"], "lo");
    let output = terminal(&frames);
    assert_eq!(output["text"], "Hello");
    let roles: Vec<_> = output["history"]
        .as_array()
        .expect("history is a list")
        .iter()
        .map(|message| message["role"].clone())
        .collect();
    assert_eq!(roles, [json!("user"), json!("assistant")]);
}

#[tokio::test]
async fn a_resume_with_nothing_pending_ends_in_an_error_frame() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), Vec::new()).await;

    let frames = post_turn(host, &json!({"history": [], "decisions": []})).await;

    assert_eq!(kinds(&frames), ["error"]);
    assert!(
        terminal(&frames)["message"]
            .as_str()
            .expect("an error message")
            .contains("resume"),
        "{frames:?}"
    );
}
