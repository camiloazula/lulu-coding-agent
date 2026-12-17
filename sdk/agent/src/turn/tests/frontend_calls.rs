//! The methods of `Transcript` only a frontend's production code called,
//! each called once here, so a move that breaks one fails a test.
use std::time::{Duration, Instant};

use super::support::{
    end_ok, request_start, start_bash, stopped, text_delta, thinking, turn, Held,
};
use crate::turn::{Block, Started, ToolStatus};
use crate::AgentEvent;

#[test]
fn clear_reply_forgets_the_reply() {
    let mut app = turn();
    app.apply(&text_delta("Hello."));
    assert_eq!(app.reply(), "Hello.");
    app.clear_reply();
    assert_eq!(app.reply(), "");
    assert!(!app.reply_so_far.copy_continues);
    assert_eq!(app.reply_so_far.reply_turn, None);
}

#[test]
fn holds_text_is_answer_text_settled_or_streaming() {
    let mut app = turn();
    assert!(!app.holds_text());
    app.apply(&thinking("Hmm."));
    assert!(!app.holds_text());
    app.apply(&text_delta("  "));
    assert!(!app.holds_text());
    app.apply(&text_delta("Hello."));
    assert!(app.holds_text());
    app.apply(&start_bash("b"));
    assert!(app.holds_text(), "the text settled and waits");
    app.take_pending();
    assert!(!app.holds_text());
}

#[test]
fn ran_locally_at_puts_a_local_run_in_the_trace() {
    let mut held = Held::new();
    held.begin(0, "go");
    let before: usize = held.trace(5).turns[0].nodes.len();
    let block = Block::ToolCall {
        call_id: "own".to_string(),
        name: "bash".to_string(),
        label: capabilities_core::tool_label("bash", &serde_json::json!({"command": "ls"})),
        args: serde_json::json!({"command": "ls"}),
        status: ToolStatus::Done,
        result: Some("a\n".to_string()),
        progress: crate::turn::Progress::default(),
        elapsed_ms: Some(3),
    };
    let at = held.at(5);
    held.transcript.ran_locally_at(&block, at);
    assert_eq!(held.trace(6).turns[0].nodes.len(), before + 1);
}

#[test]
fn a_call_recorded_as_started_runs_from_when_it_is_said_to() {
    let mut app = turn();
    let label = capabilities_core::tool_label("bash", &serde_json::json!({"command": "ls"}));
    app.record_started(
        "own".to_string(),
        Started {
            name: "bash".to_string(),
            label,
            args: serde_json::json!({"command": "ls"}),
            at: Instant::now(),
        },
    );
    assert!(app.started("own").is_some());
    assert_eq!(app.running_ms("other"), None);
    let earlier = Instant::now().checked_sub(Duration::from_secs(5)).unwrap();
    app.set_started_at("own", earlier);
    app.set_started_at("other", earlier);
    assert!(app.running_ms("own").is_some_and(|ms| ms >= 5_000));
    assert!(app.started("other").is_none());
}

#[test]
fn take_final_hands_over_what_no_rejection_can_reach() {
    let mut app = turn();
    app.apply(&request_start(1));
    app.apply(&start_bash("b"));
    app.apply(&end_ok("b"));
    app.apply(&text_delta("Done it."));
    app.apply(&thinking("Then this."));
    app.apply(&text_delta(" And more."));
    let taken = app.take_final();
    assert!(
        matches!(taken.as_slice(), [Block::ToolCall { call_id, .. }] if call_id == "b"),
        "{taken:?}"
    );
    app.apply(&stopped());
    app.apply(&AgentEvent::TurnIdle);
    let rest = app.take_final();
    assert!(!rest.is_empty());
    assert!(app.pending_blocks.is_empty());
}

#[test]
fn take_notices_takes_the_notices_alone() {
    let mut app = turn();
    app.apply(&text_delta("Hello."));
    app.apply(&AgentEvent::PromptCut {
        expected: 9_000,
        reported: 4_000,
    });
    app.apply(&text_delta("More."));
    let notices = app.take_notices();
    assert_eq!(notices.len(), 1);
    assert!(app
        .pending_blocks
        .iter()
        .all(|block| !matches!(block, Block::System { .. })));
    assert!(!app.pending_blocks.is_empty());
}
