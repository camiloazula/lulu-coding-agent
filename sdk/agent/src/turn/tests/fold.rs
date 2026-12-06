//! Three reads in a row are one block (design spec §9.6).

use super::support::*;
use crate::turn::steps::fold_runs;
use crate::turn::{Block, Transcript, FOLD_AT};
use crate::AgentEvent;

fn start(turn: &mut Turn, id: &str, name: &str, args: serde_json::Value) {
    turn.apply(&AgentEvent::ToolStart {
        label: capabilities_core::tool_label(name, &args),
        call_id: id.to_string(),
        name: name.to_string(),
        args,
    });
}

fn end(turn: &mut Turn, id: &str) {
    turn.apply(&AgentEvent::ToolEnd {
        call_id: id.to_string(),
        result: r#"{"code":"ok","summary":"done"}"#.to_string(),
        held: None,
    });
}

fn read(turn: &mut Turn, path: &str) {
    start(turn, path, "read", serde_json::json!({ "path": path }));
    end(turn, path);
}

/// What a consumer that cannot redraw takes now: settled blocks, with the
/// run of reads held back while it may grow.
fn take(turn: &mut Turn) -> Vec<Block> {
    let pending = turn.take_pending();
    let released = turn.fold_settle(pending);
    for block in &released {
        turn.mark_taken(block.clone());
    }
    released
}

/// Reads wait while more may come; the third folds them, and the run is
/// released as one block when a step of another kind starts.
#[test]
fn three_reads_in_a_row_are_one_block() {
    let mut turn = turn();
    read(&mut turn, "a.rs");
    assert!(take(&mut turn).is_empty(), "held: another read may follow");
    assert_eq!(turn.held_view().len(), 1);

    read(&mut turn, "b.rs");
    start(
        &mut turn,
        "c.rs",
        "read",
        serde_json::json!({ "path": "c.rs" }),
    );
    assert!(take(&mut turn).is_empty(), "the read running now may join");
    end(&mut turn, "c.rs");
    assert!(take(&mut turn).is_empty());
    let held = turn.held_view();
    assert!(matches!(held.as_slice(), [Block::Steps { steps }] if steps.len() == FOLD_AT));

    start(
        &mut turn,
        "e",
        "edit",
        serde_json::json!({ "path": "d.rs" }),
    );
    let released = take(&mut turn);
    assert!(
        matches!(released.as_slice(), [Block::Steps { steps }] if steps.len() == 3),
        "{released:?}"
    );
    assert!(turn.held_steps.is_empty());
}

/// Two reads stay two blocks, released once the model starts to answer.
#[test]
fn fewer_than_three_stay_separate() {
    let mut turn = turn();
    read(&mut turn, "a.rs");
    read(&mut turn, "b.rs");
    assert!(take(&mut turn).is_empty());
    turn.apply(&text_delta("Both files agree."));
    let released = take(&mut turn);
    assert!(matches!(
        released.as_slice(),
        [Block::ToolCall { .. }, Block::ToolCall { .. }]
    ));
}

/// A search after reads ends the reads' run and starts its own; the end of
/// the turn releases what is held.
#[test]
fn another_verb_or_the_end_of_the_turn_releases_the_run() {
    let mut turn = turn();
    for path in ["a.rs", "b.rs", "c.rs"] {
        read(&mut turn, path);
    }
    start(
        &mut turn,
        "s",
        "text_search",
        serde_json::json!({ "pattern": "fn main" }),
    );
    end(&mut turn, "s");
    let released = take(&mut turn);
    assert!(matches!(released.as_slice(), [Block::Steps { steps }] if steps.len() == 3));
    assert_eq!(
        turn.held_steps.len(),
        1,
        "the search starts a run of its own"
    );

    turn.apply(&done());
    let released = take(&mut turn);
    assert!(matches!(
        released.as_slice(),
        [Block::ToolCall { .. }, Block::Stats { .. }]
    ));
    assert!(turn.held_view().is_empty());
}

/// A failed read is never folded away.
#[test]
fn a_failed_read_is_its_own_block() {
    let mut turn = turn();
    read(&mut turn, "a.rs");
    start(
        &mut turn,
        "b",
        "read",
        serde_json::json!({ "path": "gone.rs" }),
    );
    turn.apply(&AgentEvent::ToolEnd {
        call_id: "b".to_string(),
        result: r#"{"code":"error","error":"gone.rs: no such file"}"#.to_string(),
        held: None,
    });
    let released = take(&mut turn);
    assert!(
        matches!(
            released.as_slice(),
            [Block::ToolCall { .. }, Block::ToolCall { .. }]
        ),
        "{released:?}"
    );
}

/// A consumer that draws a finished turn folds it whole.
#[test]
fn a_finished_turn_folds_its_runs() {
    let mut turn = turn();
    for path in ["a.rs", "b.rs", "c.rs", "d.rs"] {
        read(&mut turn, path);
    }
    start(
        &mut turn,
        "s",
        "text_search",
        serde_json::json!({ "pattern": "x" }),
    );
    end(&mut turn, "s");
    turn.apply(&text_delta("done"));
    turn.apply(&done());
    let mut all = turn.pending_blocks.clone();
    all.extend(turn.active_block.clone());
    let folded = fold_runs(&all);
    assert!(
        matches!(
            folded.as_slice(),
            [Block::Steps { steps }, Block::ToolCall { .. }, Block::Text { .. }, Block::Stats { .. }]
                if steps.len() == 4
        ),
        "{folded:?}"
    );
    let _ = Transcript::new();
}

/// `fold_spans` says where `fold_runs` folds, so a frontend that wants the
/// places and not copies follows the one rule.
#[test]
fn the_spans_are_the_runs_fold_runs_folds() {
    use crate::turn::steps::fold_spans;
    let read = |id: &str| Block::ToolCall {
        call_id: id.to_string(),
        name: "read".to_string(),
        label: capabilities_core::tool_label("read", &serde_json::json!({ "path": id })),
        args: serde_json::json!({}),
        status: crate::turn::ToolStatus::Done,
        result: Some(r#"{"code":"ok","data":{"lines":1}}"#.to_string()),
        progress: crate::turn::Progress::default(),
        elapsed_ms: Some(1),
    };
    let text = Block::Text {
        text: "between".to_string(),
    };
    let blocks = vec![
        read("a"),
        read("b"),
        text,
        read("c"),
        read("d"),
        read("e"),
        read("f"),
    ];
    let refs: Vec<&Block> = blocks.iter().collect();
    let spans = fold_spans(&refs);
    assert_eq!(
        spans
            .iter()
            .map(|span| (span.start, span.end))
            .collect::<Vec<_>>(),
        [(3, 7)],
        "two reads do not fold, four do"
    );
    let folded = fold_runs(&blocks);
    assert_eq!(folded.len(), 4);
    assert!(matches!(&folded[3], Block::Steps { steps } if steps.len() == 4));
}
