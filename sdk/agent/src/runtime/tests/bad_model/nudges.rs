//! Each guard's nudge is said by the site that sends it: the
//! real run, driven by a scripted model into each guard, sends
//! `RunEvent::Nudged` with the kind the guard is and the text the model is
//! sent, once, after the request it answered and before the next. The
//! nudges themselves are the guards', pinned by the rest of this suite.

use super::*;
use crate::NudgeKind;

/// What `events` said, in order: the requests' starts and the nudges, each
/// with its kind, its text and the calls it discarded.
fn said(mut events: mpsc::Receiver<RunEvent<String>>) -> Vec<String> {
    let mut out = Vec::new();
    while let Ok(event) = events.try_recv() {
        match event {
            RunEvent::RequestStart { n, .. } => out.push(format!("start {n}")),
            RunEvent::Nudged { kind, text, calls } => out.push(format!(
                "{kind:?}: {} {calls:?}",
                text.unwrap_or_else(|| "(nothing added)".to_string())
            )),
            _ => {}
        }
    }
    out
}

/// Run `model` on a notes workspace (the effort high, so a reply cut while
/// reasoning is asked again without it) and say what it sent.
async fn run_said(model: ScriptedModel) -> Vec<String> {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let effort = LiveSetting::new("effort", vec!["low", "high"], "high");
    let (tx, rx) = mpsc::channel(1024);
    runner_with_effort(model, &dir, Vec::new(), Some(effort))
        .run_request(ctx, RunRequest::prompt("what is in notes.md?").events(tx))
        .await
        .expect("the run ends");
    said(rx)
}

/// The nudge the run said for a first reply of `first`, then an answer.
async fn nudge_after(first: Vec<StreamEvent>) -> Vec<String> {
    run_said(ScriptedModel::new(vec![
        first,
        text_turn("notes.md says alpha-marker."),
    ]))
    .await
}

fn one(kind: NudgeKind, text: &str) -> Vec<String> {
    vec![
        "start 1".to_string(),
        format!("{kind:?}: {text} []"),
        "start 2".to_string(),
    ]
}

#[tokio::test]
async fn a_reply_cut_at_the_length_limit_says_length_continue() {
    let said = nudge_after(stop_turn("notes.md says alpha", StopReason::MaxTokens)).await;
    assert_eq!(
        said,
        one(NudgeKind::LengthContinue, finish::MAX_TOKENS_CONTINUE_NUDGE)
    );
}

#[tokio::test]
async fn a_reply_cut_while_reasoning_says_length_answer() {
    let said = nudge_after(vec![
        StreamEvent::ThinkingDelta("hmm, let me think".into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::MaxTokens),
        },
    ])
    .await;
    assert_eq!(
        said,
        one(NudgeKind::LengthAnswer, finish::MAX_TOKENS_ANSWER_NUDGE)
    );
}

#[tokio::test]
async fn a_call_written_as_text_says_malformed_call() {
    let said = nudge_after(text_turn(r#"frobnicate{"path": "notes.md"}"#)).await;
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(
        said[1].starts_with(
            "MalformedCall: Your last message looks like a tool call written as text, so \
             nothing ran. Make it as a real tool call, with one of these tools:"
        ),
        "{said:?}"
    );
}

#[tokio::test]
async fn an_intent_line_says_announced() {
    let said = nudge_after(text_turn("Let me read notes.md now.")).await;
    assert_eq!(
        said,
        one(
            NudgeKind::Announced,
            "Your last reply made no tool call, so nothing ran. Make the tool call now."
        )
    );
}

#[tokio::test]
async fn a_reply_ending_on_a_colon_says_ends_with_colon() {
    let said = nudge_after(text_turn("Here is the file I will examine:")).await;
    assert_eq!(
        said,
        one(
            NudgeKind::EndsWithColon,
            "Your last reply made no tool call, so nothing ran. Make the tool call now."
        )
    );
}

#[tokio::test]
async fn a_run_of_blank_lines_says_blank_run() {
    let text = format!("Reading the notes{}and then", "\n".repeat(12));
    let said = nudge_after(text_turn(&text)).await;
    assert_eq!(
        said,
        one(
            NudgeKind::BlankRun,
            "Your last reply made no tool call, so nothing ran. Make the tool call now."
        )
    );
}

#[tokio::test]
async fn a_stop_to_call_a_tool_with_none_says_tool_use_without_call() {
    let said = nudge_after(stop_turn("", StopReason::ToolUse)).await;
    assert_eq!(
        said,
        one(
            NudgeKind::ToolUseWithoutCall,
            "Your last reply stopped to call a tool, but no tool call arrived, so nothing ran. \
             Make the tool call now."
        )
    );
}

#[tokio::test]
async fn an_empty_reply_says_empty_reply() {
    let said = nudge_after(stop_turn("", StopReason::EndTurn)).await;
    assert_eq!(said, one(NudgeKind::EmptyReply, finish::EMPTY_REPLY_NUDGE));
}

#[tokio::test]
async fn a_stream_broken_during_a_call_says_resent_with_the_call() {
    let said = run_said(
        ScriptedModel::new(vec![
            broken_call_turn("Let me read notes.md.", "r1", "read"),
            text_turn("notes.md says alpha-marker."),
        ])
        .truncating(&[0]),
    )
    .await;
    assert_eq!(
        said,
        [
            "start 1".to_string(),
            r#"Resent: (nothing added) ["read"]"#.to_string(),
            "start 2".to_string(),
        ]
    );
}

/// A reply cut while a call was being written says `CallCut`, with the words the
/// model reads, once the calls that arrived whole have run; nothing is said of
/// the call it discards but in the note (a resend names its calls, this does
/// not send the request again).
#[tokio::test]
async fn a_reply_cut_while_a_call_was_written_says_call_cut() {
    let said = run_said(ScriptedModel::new(vec![
        vec![
            StreamEvent::ToolCallStart {
                id: "r1".into(),
                name: "read".into(),
            },
            StreamEvent::ToolCallArgsDelta {
                id: "r1".into(),
                fragment: read_args("notes.md"),
            },
            StreamEvent::ToolCallEnd { id: "r1".into() },
            StreamEvent::ToolCallStart {
                id: "r2".into(),
                name: "read".into(),
            },
            StreamEvent::ToolCallArgsDelta {
                id: "r2".into(),
                fragment: r#"{"path": "no"#.into(),
            },
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::MaxTokens),
            },
        ],
        text_turn("notes.md says alpha-marker."),
    ]))
    .await;
    assert_eq!(
        said,
        one(
            NudgeKind::CallCut,
            "Your last reply was cut off at the length limit while it was writing a tool call, \
             and none of that call arrived. The calls before it ran: their results are above. \
             Make that call again if you still need it, and keep it short."
        )
    );
}

/// A thought that loops, on an engine whose thinking cannot be asked again
/// differently, says `ThinkingStopped`, with the words the model reads, and
/// the same request goes again.
#[tokio::test]
async fn a_thought_stopped_for_looping_says_thinking_stopped() {
    let paragraph =
        "Let me check the io tool files I haven't seen yet: read_file.rs, write_file.rs \
        and edit_file.rs.\n\n";
    let looping: Vec<StreamEvent> = (0..50)
        .map(|_| StreamEvent::ThinkingDelta(paragraph.to_string()))
        .collect();
    let said = run_said(ScriptedModel::new(vec![
        looping,
        text_turn("notes.md says alpha-marker."),
    ]))
    .await;
    assert_eq!(
        said,
        one(
            NudgeKind::ThinkingStopped,
            "Your last reply was stopped: its thinking repeated the same passage over and over, \
             and none of it was kept. Do not go over it again. Make the next tool call now, or \
             give your answer."
        )
    );
}

/// The gathering notice is said once, after the calls of the request that
/// made two thirds of the limit of calls with nothing new.
#[tokio::test]
async fn the_gathering_notice_is_said_once() {
    let (dir, ctx) = seen_workspace(&[]);
    let mut turns = stuck_turns("read", NO_PROGRESS_STOP as usize + 2);
    turns.push(text_turn("Here is what I found."));
    let (tx, rx) = mpsc::channel(4096);
    runner(ScriptedModel::new(turns), &dir)
        .run_request(ctx, RunRequest::prompt("summarise the file").events(tx))
        .await
        .expect("the run ends");
    let nudges: Vec<String> = said(rx)
        .into_iter()
        .filter(|line| !line.starts_with("start"))
        .collect();
    assert_eq!(nudges, [format!("Gathering: {} []", budget_notice_text())]);
}
