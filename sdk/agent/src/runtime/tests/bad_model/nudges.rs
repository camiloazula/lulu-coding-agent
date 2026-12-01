//! Each guard's nudge is said by the site that sends it (trace PR 3): the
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
        .run_with_events(ctx, "what is in notes.md?", &[], Some(tx))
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

/// The gathering notice is said once, after the calls of the request that
/// spent two thirds of the budget.
#[tokio::test]
async fn the_gathering_notice_is_said_once() {
    let files: Vec<(String, String)> = (0..30)
        .map(|i| (format!("f{i}.md"), format!("content-{i}\n")))
        .collect();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_str()))
        .collect();
    let (dir, ctx) = workspace(&refs);
    let mut turns: Vec<_> = (0..30)
        .map(|i| call_turn(&format!("r{i}"), "read", &read_args(&format!("f{i}.md"))))
        .collect();
    turns.push(text_turn("Here is what I found."));
    let (tx, rx) = mpsc::channel(4096);
    runner(ScriptedModel::new(turns), &dir)
        .run_with_events(ctx, "summarise every file", &[], Some(tx))
        .await
        .expect("the run ends");
    let nudges: Vec<String> = said(rx)
        .into_iter()
        .filter(|line| !line.starts_with("start"))
        .collect();
    assert_eq!(nudges, [format!("Gathering: {} []", budget_notice_text())]);
}
