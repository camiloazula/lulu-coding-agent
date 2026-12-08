//! An answer a check sends back goes to the model as lulu's note, and the
//! rewrite is held to the answer it replaces (`runtime/bounce.rs`).

use super::*;

const TURN6_DRAFT: &str = include_str!("bounced_answers/turn6_draft.txt");
const TURN6_REWRITE: &str = include_str!("bounced_answers/turn6_rewrite.txt");
const TURN4_DRAFT: &str = include_str!("bounced_answers/turn4_draft.txt");
const TURN4_REWRITE: &str = include_str!("bounced_answers/turn4_rewrite.txt");

/// Grounding's words for turn 6's draft, as the session's log has them.
const TURN6_REASON: &str = "Your answer quotes `Command::new(program)` at \
     `capabilities/mcp/src/transport.rs:112`, but no call of it is on those lines: line 112 is \
     `|| std::ffi::OsString::from(command),`. Cite the line the call is on, or quote what the \
     line holds.";

/// A `before_finish` that sends the first `vetoes` answers back with
/// `reason`, under grounding's name.
struct Vetoing {
    vetoes: HookU32,
    reason: &'static str,
}

#[async_trait::async_trait]
impl Capability for Vetoing {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "grounding"
    }
    async fn before_finish(&self, _ctx: &CapabilityContext, _output: &str) -> OutputVerdict {
        let left = self.vetoes.load(HookOrdering::SeqCst);
        if left == 0 {
            return OutputVerdict::Accept;
        }
        self.vetoes.store(left - 1, HookOrdering::SeqCst);
        OutputVerdict::Retry(self.reason.to_string())
    }
}

struct Ran {
    output: String,
    requests: Vec<CompletionRequest>,
    /// Each `FinishRejected`'s capability and reason, in order.
    rejected: Vec<(String, String)>,
}

/// Run `turns` against a check that sends the first `vetoes` answers back.
async fn run(vetoes: u32, turns: Vec<Vec<StreamEvent>>) -> Ran {
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![Arc::new(Vetoing {
                vetoes: HookU32::new(vetoes),
                reason: TURN6_REASON,
            })])
            .tool(recording_tool(Arc::new(HookMutex::new(None))))
            .build()
            .expect("test agent has a model"),
    );
    let (mut rx, handle) = agent.run_stream(
        CapabilityContext::detached(),
        "find more fishy code",
        vec![],
    );
    let mut rejected = Vec::new();
    let mut output = None;
    while let Some(event) = rx.recv().await {
        match event {
            RunEvent::FinishRejected {
                capability, reason, ..
            } => rejected.push((capability, reason)),
            RunEvent::FinalOutput(answer) => output = Some(answer),
            _ => {}
        }
    }
    handle
        .await
        .expect("run task joins")
        .expect("run should succeed");
    let requests = requests.lock().expect("requests lock").clone();
    Ran {
        output: output.expect("the run finished"),
        requests,
        rejected,
    }
}

fn last_text(request: &CompletionRequest) -> String {
    request
        .messages
        .last()
        .map(Message::text_content)
        .unwrap_or_default()
}

/// Session 1ead766d, turn 6, as it went and as it goes now: the findings go
/// back for one wrong line number in lulu's note, with the draft kept just
/// before it; the reply to the note ("You're right — I cited the wrong line")
/// goes back once more; the complete answer is what the user gets.
#[tokio::test]
async fn turn_6_ends_on_the_whole_answer_not_on_the_reply_to_the_note() {
    let fixed = TURN6_DRAFT.replace("transport.rs:112", "transport.rs:115");
    let ran = run(
        1,
        vec![
            text_turn(TURN6_DRAFT),
            text_turn(TURN6_REWRITE),
            text_turn(&fixed),
        ],
    )
    .await;
    assert_eq!(ran.output, fixed);
    assert_eq!(ran.requests.len(), 3);

    let second = &ran.requests[1].messages;
    assert_eq!(last_text(&ran.requests[1]), bounce::note(TURN6_REASON));
    let draft = &second[second.len() - 2];
    assert_eq!(
        draft.role,
        Role::Assistant,
        "the draft stays above the note"
    );
    assert_eq!(draft.text_content(), TURN6_DRAFT);

    let again = bounce::Shortfall::RepliesToNote {
        opener: "You're right".to_string(),
    }
    .feedback();
    assert_eq!(last_text(&ran.requests[2]), bounce::note(&again));
    assert_eq!(
        ran.rejected,
        [
            ("grounding".to_string(), TURN6_REASON.to_string()),
            (RUN_LOOP_NAME.to_string(), again),
        ],
        "the frontends see each check's own words, not the frame"
    );
}

/// The rewrite is sent back once a run, never in a loop: a second reply to
/// the note is the answer, with lulu's line under it that it replaces a
/// longer one.
#[tokio::test]
async fn a_second_reply_to_the_note_is_accepted_with_lulus_line() {
    let stub = "You're right — the call is on line 115.";
    let ran = run(
        1,
        vec![
            text_turn(TURN6_DRAFT),
            text_turn(TURN6_REWRITE),
            text_turn(stub),
            text_turn("never requested"),
        ],
    )
    .await;
    assert_eq!(ran.requests.len(), 3);
    assert_eq!(ran.output, format!("{stub}\n\n{}", bounce::LEFT_OUT_NOTE));
}

/// The rewrite shares the finish retries: with them spent on the check's own
/// vetoes there is nothing left to send it back with, and it is accepted with
/// the line.
#[tokio::test]
async fn a_reply_to_the_note_after_the_retries_are_spent_is_accepted_with_the_line() {
    let ran = run(
        FINISH_RETRY_LIMIT,
        vec![
            text_turn(TURN6_DRAFT),
            text_turn(TURN6_DRAFT),
            text_turn(TURN6_DRAFT),
            text_turn(TURN6_REWRITE),
        ],
    )
    .await;
    assert_eq!(ran.requests.len(), 4);
    assert_eq!(
        ran.output,
        format!("{TURN6_REWRITE}\n\n{}", bounce::LEFT_OUT_NOTE)
    );
    assert!(ran.rejected.iter().all(|(cap, _)| cap == "grounding"));
}

/// Turn 4's rewrite keeps most of the findings: it stands, with no line.
/// So does a short rewrite that comes after a tool call: more work came
/// between, and a line that says what it did may be all the answer needs.
#[tokio::test]
async fn honest_rewrites_stand() {
    let ran = run(1, vec![text_turn(TURN4_DRAFT), text_turn(TURN4_REWRITE)]).await;
    assert_eq!(ran.output, TURN4_REWRITE);
    assert_eq!(ran.requests.len(), 2);

    let long = "finding. ".repeat(100);
    let ran = run(
        1,
        vec![
            text_turn(&long),
            call_turn("c1", "do_it", "{}"),
            text_turn("Fixed: the call is on line 115."),
        ],
    )
    .await;
    assert_eq!(ran.output, "Fixed: the call is on line 115.");
    assert_eq!(ran.requests.len(), 3);
}
