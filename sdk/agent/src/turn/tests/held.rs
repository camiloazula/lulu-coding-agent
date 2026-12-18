//! A call the run itself refused to run (a guard, [`crate::Held`]) is its
//! own outcome beside `Denied`: not a failure, and its words for a person
//! are lulu's, never the guard's text for the model. The marker is typed, on
//! the call's end; no text is ever read for it.
use super::support::{request_end, request_start, start_read, turn, Held as Harness};
use crate::turn::trace::{BarTone, Caption, Lanes, NodeKind, NodeStatus, ToolFacts};
use crate::turn::{detail, steps, Block, ToolStatus};
use crate::{present, AgentEvent, Held};

/// The text the model reads for a guard's refusal: an error envelope, as a
/// failed call's.
fn refusal() -> String {
    capabilities_core::error_envelope(
        "repeated call: you already made this exact `read` call and nothing has changed since, \
         so it was not run again. Use its result, or make a different call.",
    )
}

fn end(call_id: &str, result: String, held: Option<Held>) -> AgentEvent {
    AgentEvent::ToolEnd {
        call_id: call_id.to_string(),
        result,
        held,
    }
}

/// The step `call_id` settled as, and what it says.
fn step_of(blocks: &[Block], call_id: &str) -> (ToolStatus, Option<String>) {
    blocks
        .iter()
        .find_map(|block| match block {
            Block::ToolCall {
                call_id: id,
                status,
                result,
                ..
            } if id == call_id => Some((*status, result.clone())),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no step {call_id}"))
}

/// The same refusal text ends a held call and a failed one: the marker, not
/// the text, tells them apart, and the text is the model's, untouched.
#[test]
fn a_held_call_settles_held_and_keeps_the_models_text() {
    let mut turn_now = turn();
    turn_now.apply(&start_read("c1", "a.rs"));
    turn_now.apply(&end("c1", refusal(), Some(Held::Repeated)));
    turn_now.apply(&start_read("c2", "a.rs"));
    turn_now.apply(&end("c2", refusal(), None));

    let blocks: Vec<Block> = turn_now.pending_blocks.clone();
    let (held, text) = step_of(&blocks, "c1");
    assert_eq!(held, ToolStatus::Held(Held::Repeated));
    assert_eq!(text.as_deref(), Some(refusal().as_str()));
    // No marker, no hold: a failure that reads the same stays one.
    let (failed, text) = step_of(&blocks, "c2");
    assert_eq!(failed, ToolStatus::Error);
    assert_eq!(text.as_deref(), Some(refusal().as_str()));
}

/// What a frontend draws of a held step: nothing red, a meta that says what
/// happened where a size and time would be, and one row of words for the
/// person in place of the guard's text.
#[test]
fn a_held_step_reads_as_a_notice_for_the_person() {
    for held in Held::ALL {
        let status = ToolStatus::Held(held);
        assert_eq!(
            steps::meta("read", status, Some(&refusal()), Some(3)),
            present::HELD_META
        );
        assert_eq!(
            steps::output("read", status, Some(&refusal())),
            vec![(held.notice().to_string(), false)],
            "one row, and it is no error row"
        );
        // The page of the step says the same, in a neutral tone.
        let block = Block::ToolCall {
            call_id: "c1".to_string(),
            name: "read".to_string(),
            label: capabilities_core::tool_label("read", &serde_json::json!({ "path": "a.rs" })),
            args: serde_json::json!({ "path": "a.rs" }),
            status,
            result: Some(refusal()),
            progress: crate::turn::Progress::default(),
            elapsed_ms: Some(3),
        };
        match detail::content(&block) {
            detail::Content::Pieces(pieces) => {
                assert_eq!(pieces.len(), 1);
                assert_eq!(pieces[0].text, held.notice());
                assert_ne!(pieces[0].tone, detail::PieceTone::Err);
            }
            other => panic!("pieces expected, got {other:?}"),
        }
    }
    // The failure that reads the same still shows the model's text, red.
    let rows = steps::output("read", ToolStatus::Error, Some(&refusal()));
    assert!(rows.iter().all(|(_, error)| *error), "{rows:?}");
}

/// The trace draws it as its own node status, with the kind and a reason
/// for the person; a failure that reads the same stays a failure.
#[test]
fn the_trace_says_held_and_why() {
    let mut harness = Harness::new();
    harness.begin(0, "read it");
    harness.on(10, &request_start(1));
    harness.on(500, &request_end(1, 900, 60, 0, 120));
    harness.on(1_000, &start_read("c1", "a.rs"));
    harness.on(1_001, &end("c1", refusal(), Some(Held::NoProgress)));
    harness.on(1_100, &start_read("c2", "b.rs"));
    harness.on(1_101, &end("c2", refusal(), None));
    harness.on(1_200, &super::support::done());
    harness.on(1_201, &AgentEvent::TurnIdle);

    let trace = harness.trace(1_300);
    let turn = &trace.turns[0];
    let node = |id: &str| {
        turn.nodes
            .iter()
            .find(|node| matches!(&node.kind, NodeKind::Tool(ToolFacts { call, .. }) if call.id == id))
            .unwrap_or_else(|| panic!("no node {id}"))
    };
    let held = node("c1");
    assert_eq!(held.status, NodeStatus::Held);
    assert!(matches!(
        &held.kind,
        NodeKind::Tool(facts) if facts.held == Some(Held::NoProgress)
    ));
    assert_eq!(NodeStatus::Held.words(), present::STEP_HELD);
    assert_eq!(node("c2").status, NodeStatus::Failed);

    let caption = Caption::of(turn, held, chrono::FixedOffset::east_opt(0).unwrap());
    let fact = |name: &str| {
        caption
            .facts
            .iter()
            .find(|fact| fact.name == name)
            .map(|fact| fact.value.clone())
    };
    assert_eq!(fact("Status").as_deref(), Some("Held by lulu"));
    assert_eq!(
        fact("Why").as_deref(),
        Some(Held::NoProgress.notice().as_ref())
    );

    // Its bar is the held tone, not the failure's.
    let lanes = Lanes::of(turn);
    let tones: Vec<BarTone> = lanes
        .bars
        .iter()
        .filter(|bar| bar.node == held.id)
        .map(|bar| bar.tone)
        .collect();
    assert_eq!(tones, vec![BarTone::Held]);
}
