//! Guard-text tests: a stall is nudged again after progress, and an empty reply is nudged.

use super::*;

// ── D: a stall is nudged again after progress ────────────────────────────

fn stall_turn(n: usize) -> Vec<StreamEvent> {
    text_turn(&format!("Let me read the next note ({n}):"))
}

/// A workspace of `n` notes (`n0.md` …) and a model that plays `turns`.
fn stalling(n: usize, turns: Vec<Vec<StreamEvent>>) -> (tempfile::TempDir, ScriptedModel) {
    let files: Vec<(String, String)> = (0..n)
        .map(|i| (format!("n{i}.md"), format!("note-{i}\n")))
        .collect();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_str()))
        .collect();
    let (dir, _) = workspace(&refs);
    (dir, ScriptedModel::new(turns))
}

fn note_ctx(dir: &tempfile::TempDir) -> CapabilityContext {
    let mut ctx = CapabilityContext::detached();
    ctx.session.id = Arc::from("bad-model");
    ctx.session.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    ctx
}

/// Stall, nudge, two calls, stall again, nudge again, two calls: the turn goes
/// on and ends in an answer. The call the nudge's retry forces and one the
/// model made on its own are progress; the second stall is a new one.
#[tokio::test]
async fn a_stall_after_two_calls_is_nudged_again_and_the_turn_goes_on() {
    let (dir, model) = stalling(
        4,
        vec![
            stall_turn(1),
            call_turn("r0", "read", &read_args("n0.md")),
            call_turn("r1", "read", &read_args("n1.md")),
            stall_turn(2),
            call_turn("r2", "read", &read_args("n2.md")),
            call_turn("r3", "read", &read_args("n3.md")),
            text_turn("All notes read."),
        ],
    );
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(note_ctx(&dir), RunRequest::prompt("read the notes"))
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("All notes read.".into()));
    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 7);
    let choices: Vec<_> = requests.iter().map(|request| request.tool_choice).collect();
    assert_eq!(
        choices,
        [
            ToolChoice::Auto,
            ToolChoice::Required,
            ToolChoice::Auto,
            ToolChoice::Auto,
            ToolChoice::Required,
            ToolChoice::Auto,
            ToolChoice::Auto
        ],
        "each retry after a stall requires a call"
    );
    assert_eq!(stall_nudges(&requests[6]), 2);
    let nudge = "Your last reply made no tool call, so nothing ran. Make the tool call now.";
    assert!(requests[6]
        .messages
        .iter()
        .any(|message| message.role == Role::User
            && message.text_content().starts_with("<lulu_notice kind=\"")
            && message.text_content().contains(nudge)));
}

/// Stall, nudge, ONE call, stall: the turn ends incomplete. The one call is the
/// one the nudge's retry requires of the model, so it is no progress: a model
/// that only stalls would otherwise get every nudge there is. It ends after
/// three requests.
#[tokio::test]
async fn a_stall_after_only_the_call_the_nudge_forced_ends_the_turn_incomplete() {
    let (dir, model) = stalling(
        2,
        vec![
            stall_turn(1),
            call_turn("r0", "read", &read_args("n0.md")),
            stall_turn(2),
            text_turn("never requested"),
        ],
    );
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(note_ctx(&dir), RunRequest::prompt("read the notes"))
        .await
        .expect("the run ends");

    assert_eq!(
        result.end,
        RunEnd::Incomplete(TurnIncomplete {
            reason: IncompleteReason::Stalled,
            promised: "Let me read the next note (2):".into(),
            recovery_spent: false,
        })
    );
    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 3, "the fourth turn was never requested");
    assert_eq!(stall_nudges(&requests[2]), 1);
}

/// A model that recovers and stalls again every time is nudged three times
/// and the fourth stall ends the turn, however many calls it made between.
/// Ten requests.
#[tokio::test]
async fn a_fourth_stall_ends_the_turn_whatever_ran_between() {
    let (dir, model) = stalling(
        6,
        vec![
            stall_turn(1),
            call_turn("r0", "read", &read_args("n0.md")),
            call_turn("r1", "read", &read_args("n1.md")),
            stall_turn(2),
            call_turn("r2", "read", &read_args("n2.md")),
            call_turn("r3", "read", &read_args("n3.md")),
            stall_turn(3),
            call_turn("r4", "read", &read_args("n4.md")),
            call_turn("r5", "read", &read_args("n5.md")),
            stall_turn(4),
            text_turn("never requested"),
        ],
    );
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(note_ctx(&dir), RunRequest::prompt("read the notes"))
        .await
        .expect("the run ends");

    assert!(
        matches!(
            &result.end,
            RunEnd::Incomplete(TurnIncomplete {
                reason: IncompleteReason::Stalled,
                ..
            })
        ),
        "{:?}",
        result.end
    );
    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 10);
    assert_eq!(stall_nudges(&requests[9]), 3, "three nudges, not four");
}

/// A call that was refused is no progress: a model that stalls, is nudged,
/// repeats a call that was refused, and stalls again is not nudged again.
#[tokio::test]
async fn a_refused_call_is_no_progress_for_the_stall_guard() {
    let (dir, model) = stalling(
        1,
        vec![
            call_turn("r0", "read", &read_args("n0.md")),
            stall_turn(1),
            call_turn("r1", "read", &read_args("n0.md")),
            stall_turn(2),
            text_turn("never requested"),
        ],
    );

    let result = runner(model, &dir)
        .run_request(note_ctx(&dir), RunRequest::prompt("read the notes"))
        .await
        .expect("the run ends");

    // The first nudge was free (no stall before it); the refused repeat
    // between the stalls ran nothing, so the second stall ends the turn.
    assert!(
        matches!(
            &result.end,
            RunEnd::Incomplete(TurnIncomplete {
                reason: IncompleteReason::Stalled,
                ..
            })
        ),
        "{:?}",
        result.end
    );
    let refusal = result_of(&result.new_messages, "r1");
    assert!(repeated(&refusal), "{refusal}");
}

/// An empty reply is nudged to make the tool call it needs or to answer, and
/// the retry does not require a call: the nudge offers the answer too.
#[tokio::test]
async fn an_empty_reply_is_nudged_to_call_or_answer_and_the_retry_may_answer() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        vec![StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        }],
        text_turn("It says alpha-marker."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what is in notes.md?"))
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("It says alpha-marker.".into()));
    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].tool_choice, ToolChoice::Auto);
    let last = requests[1].messages.last().expect("a message");
    assert_eq!(
        last.text_content(),
        notice(
            crate::NudgeKind::EmptyReply,
            "Your last reply was empty. Make the tool call you need, or give your final answer now."
        )
    );
}
