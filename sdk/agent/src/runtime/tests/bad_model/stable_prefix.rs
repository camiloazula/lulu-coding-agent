//! A request keeps its prefix. A local engine answers fast by reusing the
//! evaluated start of the last request, so what comes before a turn's newest
//! messages must be byte for byte the same from one request to the next. Every
//! test runs the real `io` and grounding capabilities behind a scripted model
//! and compares the requests it was sent.

use super::*;

/// A message as the wire carries it.
fn wire(message: &Message) -> String {
    serde_json::to_string(message).expect("a message serializes")
}

/// How many leading messages two requests share byte for byte.
fn shared_messages(earlier: &CompletionRequest, later: &CompletionRequest) -> usize {
    earlier
        .messages
        .iter()
        .zip(&later.messages)
        .take_while(|(a, b)| wire(a) == wire(b))
        .count()
}

/// The tool list as the wire carries it.
fn tool_wire(request: &CompletionRequest) -> String {
    serde_json::to_string(&request.tools).expect("tools serialize")
}

/// A turn that reads three files one after the other, then answers: four
/// requests, the later ones after files have been read.
async fn requests_of_a_turn_that_reads_three_files() -> Vec<CompletionRequest> {
    let (dir, ctx) = workspace(&[("a.md", "alpha\n"), ("b.md", "beta\n"), ("c.md", "gamma\n")]);
    let turns = vec![
        call_turn("r1", "read", &read_args("a.md")),
        call_turn("r2", "read", &read_args("b.md")),
        call_turn("r3", "read", &read_args("c.md")),
        text_turn("They say alpha, beta and gamma."),
    ];
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();
    runner(model, &dir)
        .run(ctx, "what do a.md, b.md and c.md say?", &[])
        .await
        .expect("the run ends");
    let sent = requests.lock().expect("requests").clone();
    assert_eq!(sent.len(), 4, "one request per scripted turn");
    sent
}

#[tokio::test]
async fn the_system_message_and_the_tools_do_not_change_within_a_turn() {
    let requests = requests_of_a_turn_that_reads_three_files().await;
    let first = &requests[0];
    assert_eq!(first.messages[0].role, Role::System);
    for (at, request) in requests.iter().enumerate().skip(1) {
        assert_eq!(
            wire(&request.messages[0]),
            wire(&first.messages[0]),
            "the system message of request {} differs from the first",
            at + 1
        );
        assert_eq!(
            tool_wire(request),
            tool_wire(first),
            "the tool list of request {} differs from the first",
            at + 1
        );
    }
    assert!(
        first.messages[0]
            .text_content()
            .contains("Grounding reminder"),
        "the static reminder stays in the system message"
    );
}

#[tokio::test]
async fn each_request_begins_with_the_whole_previous_one_but_its_last_message() {
    let requests = requests_of_a_turn_that_reads_three_files().await;
    for pair in requests.windows(2) {
        // The previous request's last message carries the per-request tail
        // context, so it is the one allowed to differ.
        assert!(
            shared_messages(&pair[0], &pair[1]) >= pair[0].messages.len() - 1,
            "the next request must repeat everything before the previous one's newest message"
        );
    }
}

#[tokio::test]
async fn the_files_read_still_reach_the_model_at_the_end_of_the_request() {
    let requests = requests_of_a_turn_that_reads_three_files().await;
    let last = requests.last().expect("a request");
    let tail = last.messages.last().expect("a message");
    let text = tail.text_content();
    assert!(
        text.contains("Files you have read this turn") && text.contains("a.md, b.md, c.md"),
        "the list of files read rides at the end of the request: {text}"
    );
    assert!(
        !last.messages[0].text_content().contains("a.md"),
        "and not in the system message"
    );
}
