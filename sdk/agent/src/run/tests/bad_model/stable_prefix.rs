//! A request keeps its prefix. A local engine answers fast by reusing the
//! evaluated start of the last request, so what comes before a turn's newest
//! messages must be byte for byte the same from one request to the next. Every
//! test runs the real `io` and grounding capabilities (and, where it says so,
//! workspace-context) behind a scripted model and compares the requests it was
//! sent.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;

/// A message as the model sees it: its role and parts. The run and
/// conversation ids a run stamps on it are bookkeeping no provider sends.
fn wire(message: &Message) -> String {
    serde_json::to_string(&(&message.role, &message.parts)).expect("a message serializes")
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
        .run_request(ctx, RunRequest::prompt("what do a.md, b.md and c.md say?"))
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
        !first.messages[0]
            .text_content()
            .contains("Grounding reminder"),
        "the grounding rules are stated once, by the capability's instructions"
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
        text.contains("Files you read this turn, unchanged since: a.md, b.md, c.md"),
        "the list of files read rides at the end of the request: {text}"
    );
    assert!(
        !last.messages[0].text_content().contains("a.md"),
        "and not in the system message"
    );
}

/// A workspace with a project guide, and the real workspace-context capability
/// configured over it, as `lulu` runs it.
pub(super) fn workspace_with_a_guide() -> (tempfile::TempDir, CapabilityContext, Arc<dyn Capability>)
{
    let (dir, ctx) = workspace(&[
        (
            "CLAUDE.md",
            "Guide-marker: run cargo test before you finish.\n",
        ),
        ("a.md", "alpha\n"),
    ]);
    let capability = capability_workspace_context::register();
    capability.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![dir.path().to_path_buf()]),
    );
    let mut cfg = config::Config::default();
    cfg.set_profile(config::Profile::Claude);
    capability.configure(&cfg);
    (dir, ctx, capability)
}

async fn requests_of_a_question(
    dir: &tempfile::TempDir,
    ctx: &CapabilityContext,
    capability: &Arc<dyn Capability>,
    question: &str,
    history: &[Message],
) -> Vec<CompletionRequest> {
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("a.md")),
        text_turn("It says alpha."),
    ]);
    let requests = model.requests.clone();
    runner_with(model, dir, vec![capability.clone()])
        .run_request(ctx.clone(), RunRequest::prompt(question).history(history))
        .await
        .expect("the run ends");
    let sent = requests.lock().expect("requests").clone();
    sent
}

#[tokio::test]
async fn the_workspace_block_rides_in_the_system_message_and_never_moves() {
    let (dir, ctx, capability) = workspace_with_a_guide();
    let requests =
        requests_of_a_question(&dir, &ctx, &capability, "what does a.md say?", &[]).await;
    assert_eq!(requests.len(), 2);
    let system = requests[0].messages[0].text_content();
    assert!(system.contains("# Workspace context"), "{system}");
    assert!(
        system.contains("- Project guide: `CLAUDE.md` (read for architecture and conventions, before your first change)"),
        "the guide is named in the block: {system}"
    );
    assert!(
        !system.contains("Guide-marker"),
        "and its text is not injected: {system}"
    );
    for request in &requests {
        assert_eq!(wire(&request.messages[0]), wire(&requests[0].messages[0]));
        for message in request.messages.iter().skip(1) {
            let text = message.text_content();
            assert!(
                !text.contains("# Workspace context") && !text.contains("Project guide"),
                "the block is not repeated at the end of the request: {text}"
            );
        }
    }
}

/// The next turn starts with what the last one started with: the system
/// message, which names the guide, and the first question are the same bytes, so
/// the server answers the start of the second turn from its cache. Turn 2 is
/// given turn 1's durable history (the question and its answer), as a session
/// carries it.
#[tokio::test]
async fn the_next_turn_starts_with_the_start_of_the_last_one() {
    let (dir, ctx, capability) = workspace_with_a_guide();
    let question = "what does a.md say?";
    let first = requests_of_a_question(&dir, &ctx, &capability, question, &[]).await;
    let history = [
        Message::user(question),
        Message::assistant_text("It says alpha."),
    ];
    let second = requests_of_a_question(&dir, &ctx, &capability, "and what else?", &history).await;

    // The system message and the first question: the start of both turns.
    assert!(
        shared_messages(&first[0], &second[0]) >= 2,
        "turn 2 repeats the system message and the first question"
    );
    assert_eq!(tool_wire(&second[0]), tool_wire(&first[0]));
    assert!(
        first[0].messages[0]
            .text_content()
            .contains("Project guide"),
        "the shared start holds the workspace block, not only the fixed prompt"
    );
}

/// `/context` counts the workspace block where it now is, under the system
/// prompt, and leaves the carried history alone.
#[tokio::test]
async fn the_context_report_counts_the_workspace_block_as_system_prompt() {
    let (dir, ctx, capability) = workspace_with_a_guide();
    let history = [Message::user("hello"), Message::assistant_text("hi")];
    let plain = runner(ScriptedModel::new(Vec::new()), &dir);
    let with_block = runner_with(ScriptedModel::new(Vec::new()), &dir, vec![capability]);

    let segment = |messages: &[Message], tools: &[ToolDef], label: &str| {
        crate::commands::context_report::build_breakdown_from_request(
            messages,
            tools,
            0,
            capabilities_core::budget::WindowPlan::new(0),
            "",
        )
        .segments
        .iter()
        .find(|segment| segment.label == label)
        .map(|segment| segment.tokens)
        .expect("the breakdown has the segment")
    };
    let (plain_messages, plain_tools) = plain.preview_request(&ctx, &history).await;
    let (block_messages, block_tools) = with_block.preview_request(&ctx, &history).await;

    assert!(
        segment(&block_messages, &block_tools, "System prompt")
            > segment(&plain_messages, &plain_tools, "System prompt"),
        "the block counts as system prompt"
    );
    assert_eq!(
        segment(&block_messages, &block_tools, "Carried history"),
        segment(&plain_messages, &plain_tools, "Carried history"),
        "and not as carried history"
    );
}
