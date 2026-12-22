//! An answer a check sends back goes to the model as lulu's note, and the
//! rewrite is held to the answer it replaces (`run/reply/bounce.rs`).

use super::*;
use capabilities_core::FinishHooks;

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

impl Capability for Vetoing {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "grounding"
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            finish: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl FinishHooks for Vetoing {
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

/// Run `turns` against a check that sends the first `vetoes` answers back
/// with turn 6's reason.
async fn run(vetoes: u32, turns: Vec<Vec<StreamEvent>>) -> Ran {
    run_with(TURN6_REASON, vetoes, turns).await
}

/// Run `turns` against a check that sends the first `vetoes` answers back
/// with `reason`.
async fn run_with(reason: &'static str, vetoes: u32, turns: Vec<Vec<StreamEvent>>) -> Ran {
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .capabilities(vec![Arc::new(Vetoing {
                vetoes: HookU32::new(vetoes),
                reason,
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
    assert_eq!(
        last_text(&ran.requests[1]),
        sent_back_note(&reply::bounce::note(
            TURN6_REASON,
            reply::bounce::BounceForm::Text
        ))
    );
    let draft = &second[second.len() - 2];
    assert_eq!(
        draft.role,
        Role::Assistant,
        "the draft stays above the note"
    );
    assert_eq!(draft.text_content(), TURN6_DRAFT);

    let again = reply::bounce::Shortfall::RepliesToNote {
        opener: "You're right".to_string(),
    }
    .feedback();
    assert_eq!(
        last_text(&ran.requests[2]),
        sent_back_note(&reply::bounce::note(
            &again,
            reply::bounce::BounceForm::Text
        ))
    );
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
    assert_eq!(
        ran.output,
        format!("{stub}\n\n{}", reply::bounce::LEFT_OUT_NOTE)
    );
}

/// The run's bounce takes none of the finish retries: the check still judges
/// every answer it judged before. With the check's retries spent on the
/// drafts, the reply to the note still goes back once, and the check still
/// sends back the answer after it, which before the bounce would have been
/// the third.
#[tokio::test]
async fn the_runs_bounce_takes_no_finish_retry() {
    let fixed = TURN6_DRAFT.replace("transport.rs:112", "transport.rs:115");
    let ran = run(
        FINISH_RETRY_LIMIT,
        vec![
            text_turn(TURN6_DRAFT),
            text_turn(TURN6_DRAFT),
            text_turn(TURN6_REWRITE),
            text_turn(TURN6_DRAFT),
            text_turn(&fixed),
        ],
    )
    .await;
    let names: Vec<&str> = ran
        .rejected
        .iter()
        .map(|(capability, _)| capability.as_str())
        .collect();
    assert_eq!(
        names,
        ["grounding", "grounding", RUN_LOOP_NAME, "grounding"]
    );
    assert_eq!(ran.output, fixed);
}

/// A check that asks for less ("say it is not there; do not describe it"):
/// the right answer is short. Straight after the note, the run sends it back
/// once, saying it may stand; sent again as it was, it is the answer, with
/// nothing under it.
#[tokio::test]
async fn a_short_answer_a_check_asked_for_stands_when_sent_again() {
    const NOT_THERE: &str =
        "`src/views.rs` was not found. Say in your answer that `src/views.rs` is \
                       not there; do not describe it.";
    // (Each sentence differs, as a description's do: one line that says the
    // same sentence fourteen times is a loop and is cut, backtick or not.)
    use std::fmt::Write as _;
    let mut described = String::from("`src/views.rs` renders the pages. ");
    for view in 1..=14 {
        let _ = write!(
            described,
            "It builds view {view} from the model and its template. "
        );
    }
    let short = "`src/views.rs` is not in this repository.";
    let ran = run_with(
        NOT_THERE,
        1,
        vec![
            text_turn(&described),
            text_turn(short),
            text_turn(short),
            text_turn("never requested"),
        ],
    )
    .await;
    assert_eq!(ran.requests.len(), 3);
    assert_eq!(ran.output, short, "no line under it");
    assert!(
        last_text(&ran.requests[2]).contains("send your answer above again as it is"),
        "{}",
        last_text(&ran.requests[2])
    );
}

/// Turn 6's reply without its opener, against a draft the length the real
/// one likely had (the trace kept the first 1.6 KB; turn 4's findings stand
/// in for the rest, as a block said three times would be cut as a loop):
/// straight after the note it keeps too little and goes back.
#[tokio::test]
async fn turn_6s_reply_without_its_opener_is_caught_by_length() {
    let draft = format!("{TURN6_DRAFT}{TURN4_DRAFT}");
    let reply = TURN6_REWRITE.replacen("You're right — I cited the wrong line. ", "", 1);
    let ran = run(
        1,
        vec![text_turn(&draft), text_turn(&reply), text_turn(&draft)],
    )
    .await;
    assert_eq!(ran.requests.len(), 3);
    assert!(matches!(
        ran.rejected.last(),
        Some((capability, reason)) if capability == RUN_LOOP_NAME && reason.contains("characters long")
    ));
    assert_eq!(ran.output, draft);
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
