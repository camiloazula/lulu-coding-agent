//! Pins of the slash commands the window runs itself, with no agent to
//! take what it cannot: the words each says, `/clear` between turns and
//! during one (where it asks first), and `/copy` with nothing to copy.

use agent::commands::Builtin;
use gpui::TestAppContext;

use super::pane_frames::two_steps;
use super::{session_of, Session, Time};
use crate::views::TrayFact;

/// What a command left: the last notice over the conversation, what the
/// tray says, the popover open, and whether the pane is.
#[derive(Debug, PartialEq, Eq)]
struct Outcome {
    notice: Option<String>,
    saying: Option<String>,
    popover: Option<TrayFact>,
    pane: bool,
}

/// Run `/verb arg` through the one dispatcher, and what it left.
fn slash(session: &Session, cx: &mut TestAppContext, verb: &str, arg: &str) -> Outcome {
    session.update(cx, |session_view, window, cx| {
        session_view.dispatch_slash(verb, arg, window, cx);
    });
    session.read(cx, |session_view, cx| Outcome {
        notice: session_view.notices.last().cloned(),
        saying: session_view.saying(cx),
        popover: session_view.open_popover_kind(),
        pane: session_view.pane_open(),
    })
}

/// An outcome that is one notice.
fn noticed(words: &str) -> Outcome {
    Outcome {
        notice: Some(words.to_string()),
        saying: None,
        popover: None,
        pane: false,
    }
}

#[gpui::test]
fn the_commands_that_need_an_agent_say_they_are_not_available(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    assert_eq!(
        slash(&session, cx, "title", "a name"),
        noticed("/title is not available here")
    );
    assert_eq!(
        slash(&session, cx, "archive", ""),
        noticed("/archive is not available here")
    );
    assert_eq!(
        slash(&session, cx, "deploy", "now"),
        noticed("/deploy is not available here"),
        "a verb no builtin has is the agent's (a skill)"
    );
    assert_eq!(
        slash(&session, cx, "aside", ""),
        noticed(agent::present::ASIDE_NEEDS_QUESTION)
    );
    assert_eq!(
        slash(&session, cx, "expand", ""),
        noticed("No step to open yet")
    );
}

/// Every builtin but `/expand` is the app's too: the dispatcher's word
/// for a command of the terminal's alone is never said today, and
/// `/expand`, the terminal's name for the pane, opens it.
#[test]
fn every_builtin_but_expand_is_the_apps() {
    let theirs: Vec<Builtin> = Builtin::ALL
        .into_iter()
        .filter(|builtin| !builtin.scope().in_app())
        .collect();
    assert_eq!(theirs, [Builtin::Expand]);
}

#[gpui::test]
fn retry_waits_for_the_turn_and_expand_opens_the_last_step(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    session.update(cx, |session_view, _, cx| session_view.begin_turn("go", cx));
    assert_eq!(
        slash(&session, cx, "retry", ""),
        noticed("/retry waits for the turn to end")
    );
    let session = session_of(cx, Time::Held, false);
    two_steps(&session, cx);
    let opened = slash(&session, cx, "expand", "");
    assert!(opened.pane, "the pane, on the last step");
    assert_eq!(
        session.read(cx, |session_view, _| session_view.pane_step()),
        session.read(cx, |session_view, _| session_view
            .transcript
            .steps()
            .last()
            .map(|(key, _)| key.clone()))
    );
}

#[gpui::test]
fn clear_between_turns_clears_and_during_one_asks_first(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    two_steps(&session, cx);
    let cleared = slash(&session, cx, "clear", "");
    assert_eq!(
        cleared.saying.as_deref(),
        Some(agent::present::CLEARED_AGENT_GONE),
        "with no agent the view is cleared all the same, and the tray says so"
    );
    assert_eq!((cleared.popover, cleared.notice), (None, None));
    assert!(session.read(cx, |session_view, _| session_view.is_empty()));
    // During a turn: the popover asks, and nothing is cleared yet.
    session.update(cx, |session_view, _, cx| session_view.begin_turn("go", cx));
    let asked = slash(&session, cx, "clear", "");
    assert_eq!(asked.popover, Some(TrayFact::Clear));
    assert!(session.read(cx, |session_view, _| session_view.conversation.running()));
}

#[gpui::test]
fn copy_with_nothing_to_copy_says_so(cx: &mut TestAppContext) {
    let session = session_of(cx, Time::Held, false);
    let copied = slash(&session, cx, "copy", "");
    assert_eq!((copied.notice, copied.popover), (None, None));
    let said = copied.saying.expect("the tray says why");
    assert_eq!(said, "Nothing to copy yet.");
    assert_eq!(
        Some(said),
        session.read(cx, super::super::SessionView::saying),
        "and keeps saying it"
    );
}

/// A turn whose `bash` call waits on a question.
fn asked(cx: &mut TestAppContext) -> Session {
    let session = session_of(cx, Time::Held, false);
    session.update(cx, |session_view, _, cx| session_view.begin_turn("go", cx));
    session.apply(
        cx,
        vec![
            agent::AgentEvent::ToolStart {
                name: "bash".to_string(),
                label: agent::ToolLabel {
                    verb: "Run".to_string(),
                    target: agent::model::LabelTarget::Text("rm -r target".to_string()),
                },
                args: serde_json::json!({ "command": "rm -r target" }),
                call_id: "c1".to_string(),
            },
            crate::views::test_support::question(3, "rm -r target"),
        ],
    );
    session
}

/// Press each of `strokes` on the question's card, and whether the
/// question still waits, with the call's state after.
fn answered_by(cx: &mut TestAppContext, strokes: &[&str]) -> (bool, String) {
    let session = asked(cx);
    for stroke in strokes {
        let event = gpui::KeyDownEvent {
            keystroke: gpui::Keystroke::parse(stroke).unwrap(),
            is_held: false,
            prefer_character_input: false,
        };
        session.update(cx, |session_view, window, cx| {
            session_view.question_key(&event, window, cx);
        });
    }
    session.read(cx, |session_view, _| {
        let status = session_view
            .conversation
            .turns()
            .last()
            .and_then(|turn| {
                turn.blocks.iter().find_map(|block| match block {
                    agent::turn::Block::ToolCall { status, .. } => Some(format!("{status:?}")),
                    _ => None,
                })
            })
            .unwrap_or_default();
        (session_view.conversation.question.is_some(), status)
    })
}

/// A letter answers with the choice it names, plain or with `⇧`; `⏎` with
/// the choice in focus; a held `⌘`, `⌃` or `⌥`, a letter of no choice, and
/// any other key leave the question waiting.
#[gpui::test]
fn the_question_card_answers_by_its_letters(cx: &mut TestAppContext) {
    let waiting = answered_by(cx, &[]);
    assert!(waiting.0);
    for strokes in [&["y"][..], &["shift-y"], &["enter"]] {
        let (asked, status) = answered_by(cx, strokes);
        assert!(!asked, "{strokes:?}");
        assert_eq!(status, ALLOWED, "{strokes:?}");
    }
    for strokes in [&["n"][..], &["down", "enter"]] {
        let (asked, status) = answered_by(cx, strokes);
        assert!(!asked, "{strokes:?}");
        assert_eq!(status, DENIED, "{strokes:?}");
    }
    for stroke in [
        "a", "q", "1", ";", "tab", "space", "f2", "cmd-y", "ctrl-n", "alt-y",
    ] {
        assert_eq!(answered_by(cx, &[stroke]), waiting, "{stroke}");
    }
}

/// The call's state once allowed, and once denied.
const ALLOWED: &str = "Running";
const DENIED: &str = "Error";
