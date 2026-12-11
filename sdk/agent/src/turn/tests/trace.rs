//! The trace: recorded events in on a held clock, typed nodes, cells and
//! edges out (`docs/design/frontends.md`, "The trace of a conversation", and
//! `docs/design/app.md` §16, "The layout").

use std::path::Path;
use std::time::Duration;

use super::support::{
    ask_bash, done, end_ok, request_end, request_start, start_bash, start_read, stopped,
    text_delta, thinking, wall, Held,
};
use crate::question::{Choice, Prompt};
use crate::turn::trace::{
    CallRef, Cell, EdgeKind, Lane, NodeId, NodeKind, NodeStatus, Outcome, StepRef, TraceEdge,
    TraceNode, TraceTurn,
};
use crate::turn::Block;
use crate::AgentEvent;

fn idle() -> AgentEvent {
    AgentEvent::TurnIdle
}

fn totals(input: u32, output: u32) -> AgentEvent {
    AgentEvent::Done {
        input_tokens: input,
        output_tokens: output,
    }
}

/// The node of `turn` that `pick` says, the only one.
fn only(turn: &TraceTurn, pick: impl Fn(&TraceNode) -> bool) -> &TraceNode {
    let found: Vec<&TraceNode> = turn.nodes.iter().filter(|node| pick(node)).collect();
    assert_eq!(found.len(), 1, "{:#?}", turn.nodes);
    found[0]
}

fn request(turn: &TraceTurn, n: u32) -> &TraceNode {
    only(
        turn,
        |node| matches!(&node.kind, NodeKind::Request(facts) if facts.n == n),
    )
}

fn call<'a>(turn: &'a TraceTurn, call_id: &str) -> &'a TraceNode {
    only(
        turn,
        |node| matches!(&node.kind, NodeKind::Tool(facts) if facts.call.id == call_id),
    )
}

/// The turn's Prompt node, the only one: its first request is the
/// conversation's.
fn prompt(turn: &TraceTurn) -> &TraceNode {
    only(turn, |node| matches!(node.kind, NodeKind::Prompt(_)))
}

fn you(turn: &TraceTurn) -> &TraceNode {
    only(turn, |node| matches!(node.kind, NodeKind::You))
}

fn end(turn: &TraceTurn) -> &TraceNode {
    only(turn, |node| matches!(node.kind, NodeKind::End(_)))
}

fn edge(from: NodeId, to: NodeId, kind: EdgeKind) -> TraceEdge {
    TraceEdge { from, to, kind }
}

fn spine(row: usize) -> Cell {
    Cell {
        row,
        lane: Lane::Spine,
    }
}

/// A question answered and the model answering: the turn's plain shape.
#[test]
fn a_plain_answer_is_your_message_a_request_and_the_end() {
    let mut held = Held::new();
    held.begin(0, "explain this\nplease");
    held.on(10, &request_start(1));
    held.on(300, &text_delta("Here is how.\nIt works so."));
    held.on(900, &request_end(1, 1_200, 40, 600, 290));
    held.on(950, &totals(1_200, 40));
    held.on(1_000, &idle());

    let trace = held.trace(5_000);
    let [turn] = trace.turns.as_slice() else {
        panic!("one turn: {trace:#?}");
    };
    assert_eq!(turn.n, 1);
    assert_eq!(turn.began, wall());
    assert_eq!(
        turn.elapsed_ms, 1_000,
        "it ended: the clock reads no further"
    );
    assert_eq!((turn.tokens_in, turn.tokens_out), (1_200, 40));
    assert_eq!(turn.outcome, Outcome::Done);
    assert!(!turn.saved);

    let you = you(turn);
    assert_eq!(you.label, "explain this");
    assert_eq!(you.cell, spine(0));
    let model = request(turn, 1);
    assert_eq!(model.label, "nemotron");
    assert_eq!((model.began_ms, model.elapsed_ms), (10, 890));
    assert_eq!(model.status, NodeStatus::Done);
    // What it was sent sits just before it: the conversation's first.
    let sent = prompt(turn);
    assert_eq!(sent.cell, spine(1));
    assert_eq!(sent.label, "Initial system prompt");
    assert_eq!((sent.began_ms, sent.elapsed_ms), (10, 0));
    assert_eq!(model.cell, spine(2));
    assert_eq!(model.request, Some(1));
    let NodeKind::Request(facts) = &model.kind else {
        unreachable!()
    };
    assert_eq!(facts.text, "Here is how.");
    assert!(facts.answer, "the only request's text is the answer");
    assert_eq!(facts.cache_read_percent, Some(50));
    assert_eq!(facts.first_token_ms, Some(290));
    assert_eq!(facts.stop, Some(model::StopReason::EndTurn));

    // Its text rides inside it, beside the spine.
    let text = only(turn, |node| matches!(node.kind, NodeKind::Text { .. }));
    assert!(matches!(text.kind, NodeKind::Text { answer: true }));
    assert_eq!(text.inside, Some(model.id));
    assert_eq!(
        text.cell,
        Cell {
            row: 2,
            lane: Lane::Beside { at: 0 }
        }
    );
    assert_eq!(text.step, None, "text is no step of the detail view");

    let end = end(turn);
    assert!(matches!(end.kind, NodeKind::End(Outcome::Done)));
    assert_eq!(end.cell, spine(3));
    assert_eq!(end.began_ms, 1_000);
    assert_eq!(end.label, "1s · 1.2k in · 40 out");
    assert_eq!(
        turn.edges,
        [
            edge(you.id, sent.id, EdgeKind::Next),
            edge(sent.id, model.id, EdgeKind::Next),
            edge(model.id, end.id, EdgeKind::Next),
        ]
    );
}

/// A request that makes one call: the call on the spine under it, joined
/// to the request that reads its result. Each request keeps its own usage,
/// first token and thought.
#[test]
fn one_call_sits_on_the_spine_between_its_request_and_the_next() {
    let mut held = Held::new();
    held.begin(0, "read it");
    held.on(10, &request_start(1));
    held.on(100, &thinking("I should read the file."));
    held.on(600, &text_delta("Let me look."));
    held.on(700, &request_end(1, 1_000, 20, 0, 90));
    held.on(1_000, &start_read("c1", "src/lib.rs"));
    held.on(1_100, &end_ok("c1"));
    held.on(1_110, &request_start(2));
    held.on(1_400, &text_delta("It holds the reducer."));
    held.on(1_900, &request_end(2, 1_300, 30, 1_000, 250));
    held.on(1_950, &done());
    held.on(2_000, &idle());

    let trace = held.trace(2_000);
    let turn = &trace.turns[0];
    let first = request(turn, 1);
    let read = call(turn, "c1");
    let second = request(turn, 2);
    let end = end(turn);

    let NodeKind::Tool(facts) = &read.kind else {
        unreachable!()
    };
    assert_eq!(read.label, "Read src/lib.rs", "its label, never `read`");
    assert_eq!(
        facts.family,
        crate::present::Step::Call(Some(capabilities_core::ToolIdentity::Read))
    );
    assert_eq!((read.began_ms, read.elapsed_ms), (1_000, 100));
    assert_eq!(read.status, NodeStatus::Done);
    assert_eq!(read.request, Some(1), "the reply that made it");
    assert_eq!(read.cell, spine(3), "right under its request");
    assert_eq!(read.step, Some(StepRef::Call(CallRef::new(0, "c1"))));
    assert_eq!(
        second.cell,
        spine(4),
        "sent as the first was: no Prompt node"
    );
    assert_eq!(end.cell, spine(5));

    // Usage and first token land on the request they belong to.
    let (NodeKind::Request(one), NodeKind::Request(two)) = (&first.kind, &second.kind) else {
        unreachable!()
    };
    assert_eq!(
        (one.usage.input_tokens, one.usage.output_tokens),
        (1_000, 20)
    );
    assert_eq!(one.cache_read_percent, Some(0));
    assert_eq!(one.first_token_ms, Some(90));
    assert_eq!(one.thought_ms, 500, "thinking from 100 to the text at 600");
    assert_eq!(one.text, "Let me look.");
    assert!(!one.answer, "a request that made a call is not the answer");
    assert_eq!(
        (two.usage.input_tokens, two.usage.cache_read_tokens),
        (1_300, 1_000)
    );
    assert_eq!(two.cache_read_percent, Some(76));
    assert_eq!(two.first_token_ms, Some(250));
    assert_eq!(two.thought_ms, 0);
    assert!(two.answer);

    // The thought rides in the first request: no card of its own, no stop
    // of the walk; the request's card marks it with its time, and its words
    // are read whole on the request's Thinking tab.
    let thought = only(turn, |node| matches!(node.kind, NodeKind::Thinking));
    assert_eq!(thought.inside, Some(first.id));
    assert!(matches!(thought.cell.lane, Lane::Beside { .. }));
    assert_eq!(thought.request, Some(1));
    assert_eq!(thought.label, "I should read the file.");
    assert_eq!((thought.began_ms, thought.elapsed_ms), (100, 500));
    assert_eq!(turn.opens(thought), None, "read on its request's page");
    assert!(turn.walk().iter().all(|stop| stop.node != thought.id));
    assert_eq!(turn.words(first).thought.as_deref(), Some("500ms"));
    assert_eq!(turn.words(second).thought, None, "it did not think");
    assert_eq!(
        held.t.request_thought(0, 1).as_deref(),
        Some("I should read the file.")
    );
    assert_eq!(held.t.request_thought(0, 2), None);

    assert_eq!(
        turn.edges,
        [
            edge(you(turn).id, prompt(turn).id, EdgeKind::Next),
            edge(prompt(turn).id, first.id, EdgeKind::Next),
            edge(first.id, read.id, EdgeKind::Call),
            edge(read.id, second.id, EdgeKind::Result),
            edge(second.id, end.id, EdgeKind::Next),
        ]
    );
}

/// Three calls of one reply run side by side in one row, fanned out of
/// their request and joined by the next.
#[test]
fn a_fan_of_three_calls_shares_a_row_and_joins_the_next_request() {
    let mut held = Held::new();
    held.begin(0, "look around");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    for (at, id) in [(1_000, "a"), (1_001, "b"), (1_002, "c")] {
        held.on(at, &start_read(id, &format!("{id}.rs")));
    }
    held.on(1_200, &end_ok("b"));
    held.on(1_300, &end_ok("a"));
    held.on(1_500, &end_ok("c"));
    held.on(1_510, &request_start(2));
    held.on(1_700, &text_delta("Done."));

    let trace = held.trace(1_800);
    let turn = &trace.turns[0];
    assert_eq!(turn.outcome, Outcome::Running);
    let (first, second) = (request(turn, 1), request(turn, 2));
    let calls: Vec<&TraceNode> = ["a", "b", "c"].iter().map(|id| call(turn, id)).collect();
    for (at, node) in calls.iter().enumerate() {
        assert_eq!(
            node.cell,
            Cell {
                row: 3,
                lane: Lane::Fan { at, of: 3 }
            }
        );
        assert!(turn
            .edges
            .contains(&edge(first.id, node.id, EdgeKind::Call)));
        assert!(turn
            .edges
            .contains(&edge(node.id, second.id, EdgeKind::Result)));
    }
    assert_eq!(calls[2].elapsed_ms, 498);
    assert_eq!(second.cell, spine(4));
    assert_eq!(second.status, NodeStatus::Running);
    assert_eq!(second.elapsed_ms, 290, "running: timed to now");
    assert_eq!(turn.edges.len(), 2 + 3 + 3, "and no end yet");
}

/// More than five calls of one reply are one fold on the spine, which
/// holds them; the edges go to the fold.
#[test]
fn more_than_five_calls_fold_into_one_node() {
    let mut held = Held::new();
    held.begin(0, "read them all");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    let ids = ["1", "2", "3", "4", "5", "6"];
    for (at, id) in (1_000..).zip(ids) {
        held.on(at, &start_read(id, &format!("{id}.rs")));
    }
    for (at, id) in (2_000..).step_by(100).zip(ids) {
        held.on(at, &end_ok(id));
    }
    held.on(2_600, &request_start(2));

    let trace = held.trace(2_700);
    let turn = &trace.turns[0];
    let fold = only(turn, |node| matches!(node.kind, NodeKind::Fold { .. }));
    let NodeKind::Fold { calls } = &fold.kind else {
        unreachable!()
    };
    assert_eq!(fold.label, "6 files");
    assert_eq!(fold.cell, spine(3));
    assert_eq!((fold.began_ms, fold.elapsed_ms), (1_000, 1_500));
    assert_eq!(fold.status, NodeStatus::Done);
    assert_eq!(calls.len(), 6);
    for (at, id) in ids.iter().enumerate() {
        let node = call(turn, id);
        assert_eq!(calls[at], node.id);
        assert_eq!(node.inside, Some(fold.id));
        assert_eq!(
            node.cell,
            Cell {
                row: 3,
                lane: Lane::Fan { at, of: 6 }
            }
        );
        assert!(turn
            .edges
            .iter()
            .all(|edge| edge.from != node.id && edge.to != node.id));
    }
    let (first, second) = (request(turn, 1), request(turn, 2));
    assert!(turn
        .edges
        .contains(&edge(first.id, fold.id, EdgeKind::Call)));
    assert!(turn
        .edges
        .contains(&edge(fold.id, second.id, EdgeKind::Result)));
}

/// The time a call waits on your answer is a node of its own on the edge
/// into the call, and not the call's time.
#[test]
fn an_approval_wait_is_taken_out_of_its_calls_time() {
    let mut held = Held::new();
    held.begin(0, "run the tests");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    held.on(1_000, &start_bash("c1"));
    held.on(1_010, &ask_bash("c1"));

    // While it waits, the call and the wait say so.
    let waiting = held.trace(2_000);
    let turn = &waiting.turns[0];
    assert_eq!(call(turn, "c1").status, NodeStatus::Waiting);
    let wait = only(turn, |node| matches!(node.kind, NodeKind::Waiting { .. }));
    assert_eq!(wait.status, NodeStatus::Waiting);
    assert_eq!(wait.elapsed_ms, 990);

    let at = held.at(4_010);
    held.t
        .answered_at("c1", crate::ApprovalAnswer::AllowOnce, at);
    held.on(4_510, &end_ok("c1"));
    let trace = held.trace(4_600);
    let turn = &trace.turns[0];
    let run = call(turn, "c1");
    let NodeKind::Tool(facts) = &run.kind else {
        unreachable!()
    };
    assert_eq!(
        (run.began_ms, run.elapsed_ms),
        (4_010, 500),
        "it ran from the answer to its end"
    );
    assert_eq!(facts.waited_ms, 3_000);
    assert_eq!(run.status, NodeStatus::Done);
    let wait = only(turn, |node| matches!(node.kind, NodeKind::Waiting { .. }));
    assert!(matches!(wait.kind, NodeKind::Waiting { held, .. } if held == run.id));
    assert_eq!((wait.began_ms, wait.elapsed_ms), (1_010, 3_000));
    assert_eq!(wait.status, NodeStatus::Done, "allowed");
    assert_eq!(
        wait.cell,
        Cell {
            row: run.cell.row,
            lane: Lane::OnEdge
        }
    );
    assert_eq!(wait.label, run.label);
    assert!(turn
        .edges
        .iter()
        .all(|edge| edge.from != wait.id && edge.to != wait.id));
}

/// Every frontend answers through the question, which tells the reducer;
/// a deny ends the wait as denied and the call with it.
#[test]
fn the_questions_answer_ends_the_wait() {
    let mut held = Held::new();
    held.begin(0, "run the tests");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    held.on(1_000, &start_bash("c1"));
    held.on(1_010, &ask_bash("c1"));
    let prompt = Prompt::new(
        7,
        "bash".to_string(),
        serde_json::json!({ "command": "echo hi" }),
        None,
        Path::new("."),
    )
    .with_call_id("c1".to_string());
    prompt.settle(Choice::Deny, &mut held.t);
    held.on(1_500, &stopped());

    let trace = held.trace(1_500);
    let turn = &trace.turns[0];
    let wait = only(turn, |node| matches!(node.kind, NodeKind::Waiting { .. }));
    assert_eq!(wait.status, NodeStatus::Denied);
    assert_eq!(call(turn, "c1").status, NodeStatus::Denied);
    assert_eq!(turn.outcome, Outcome::Cancelled);
}

/// A turn you stop ends there: the request it stopped and the call still
/// running are stopped, and the end says so.
#[test]
fn a_cancelled_turn_stops_what_ran() {
    let mut held = Held::new();
    held.begin(0, "read it");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    held.on(1_000, &start_read("c1", "src/lib.rs"));
    held.on(2_000, &stopped());
    held.on(2_050, &idle());

    let trace = held.trace(9_000);
    let turn = &trace.turns[0];
    assert_eq!(turn.outcome, Outcome::Cancelled);
    assert_eq!(turn.elapsed_ms, 2_000);
    let read = call(turn, "c1");
    assert_eq!(read.status, NodeStatus::Stopped);
    assert_eq!(read.elapsed_ms, 1_000);
    let end = end(turn);
    assert!(matches!(end.kind, NodeKind::End(Outcome::Cancelled)));
    assert_eq!(end.status, NodeStatus::Stopped);
    assert_eq!(end.label, crate::present::STOPPED_BY_YOU);
    assert!(turn
        .edges
        .contains(&edge(read.id, end.id, EdgeKind::Result)));

    // Stopped mid-request, the request has no end of its own.
    let mut held = Held::new();
    held.begin(0, "think");
    held.on(10, &request_start(1));
    held.on(500, &stopped());
    let trace = held.trace(9_000);
    let model = request(&trace.turns[0], 1);
    assert_eq!(model.status, NodeStatus::Stopped);
    assert_eq!(model.elapsed_ms, 490);
}

/// A call that ends in an error is a failed node; the turn goes on.
#[test]
fn a_failed_call_is_failed() {
    let mut held = Held::new();
    held.begin(0, "read it");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    held.on(1_000, &start_read("c1", "missing.rs"));
    held.on(
        1_050,
        &AgentEvent::ToolEnd {
            call_id: "c1".to_string(),
            result: r#"{"code":"error","error":"no such file"}"#.to_string(),
            held: None,
        },
    );
    let trace = held.trace(1_100);
    let read = call(&trace.turns[0], "c1");
    assert_eq!(read.status, NodeStatus::Failed);
    assert_eq!(read.elapsed_ms, 50);
}

/// A turn still running has no end, and what runs is timed to now.
#[test]
fn a_running_turn_is_timed_to_now() {
    let mut held = Held::new();
    held.begin(0, "think hard");
    held.on(100, &request_start(1));
    held.on(200, &thinking("Hmm, let me see."));

    let trace = held.trace(700);
    let turn = &trace.turns[0];
    assert_eq!(turn.outcome, Outcome::Running);
    assert_eq!(turn.elapsed_ms, 700);
    assert!(!turn
        .nodes
        .iter()
        .any(|node| matches!(node.kind, NodeKind::End(_))));
    let model = request(turn, 1);
    assert_eq!(model.status, NodeStatus::Running);
    assert_eq!(model.elapsed_ms, 600);
    let NodeKind::Request(facts) = &model.kind else {
        unreachable!()
    };
    assert_eq!(facts.thought_ms, 500);
    assert!(!facts.answer, "no answer before the turn is done");
    let thought = only(turn, |node| matches!(node.kind, NodeKind::Thinking));
    assert_eq!(thought.status, NodeStatus::Running);
    assert_eq!(thought.elapsed_ms, 500);
    assert!(thought.step.is_some(), "the streaming thought opens too");
}

/// A turn replayed from a saved session is your message and the answer,
/// and says it is saved.
#[test]
fn a_saved_turn_is_two_nodes() {
    let mut held = Held::new();
    held.t.replay_saved(
        "what is this?".to_string(),
        "A reducer.\nIt folds.".to_string(),
    );

    let trace = held.trace(0);
    let [turn] = trace.turns.as_slice() else {
        panic!("one turn: {trace:#?}");
    };
    assert!(turn.saved);
    assert_eq!(turn.outcome, Outcome::Done);
    assert_eq!(turn.elapsed_ms, 0);
    let [message, answer] = turn.nodes.as_slice() else {
        panic!("two nodes: {:#?}", turn.nodes);
    };
    assert!(matches!(message.kind, NodeKind::You));
    assert_eq!(message.label, "what is this?");
    assert!(matches!(answer.kind, NodeKind::Text { answer: true }));
    assert_eq!(answer.label, "A reducer.");
    assert_eq!((message.cell, answer.cell), (spine(0), spine(1)));
    assert_eq!(turn.edges, [edge(message.id, answer.id, EdgeKind::Next)]);

    // A live turn after it begins by the wall clock where it began.
    held.begin(5_000, "and then?");
    let trace = held.trace(5_000);
    assert_eq!(trace.turns[1].began, wall() + Duration::from_secs(5));
    assert!(!trace.turns[1].saved);
}

/// A slow hook and a cut sit aside the row they happened in, with no edge;
/// an in-turn compaction is one node from its start to its end.
#[test]
fn hooks_and_cuts_sit_aside_their_row() {
    let mut held = Held::new();
    held.begin(0, "read it");
    held.on(10, &request_start(1));
    held.on(
        400,
        &AgentEvent::PromptCut {
            expected: 9_000,
            reported: 4_000,
        },
    );
    held.on(500, &request_end(1, 4_000, 60, 0, 120));
    held.on(
        600,
        &AgentEvent::HookRunning {
            label: Some("Checking the call".to_string()),
        },
    );
    held.on(900, &AgentEvent::HookRunning { label: None });
    held.on(1_000, &start_read("c1", "src/lib.rs"));
    held.on(1_100, &end_ok("c1"));
    held.on(1_200, &AgentEvent::Compacting);
    held.on(
        1_800,
        &AgentEvent::Compacted {
            before: 40,
            after: 6,
            in_turn: true,
            summary: None,
        },
    );
    held.on(1_900, &request_start(2));

    let trace = held.trace(2_000);
    let turn = &trace.turns[0];
    let hook = only(turn, |node| matches!(node.kind, NodeKind::Hook));
    assert_eq!(hook.label, "Checking the call");
    assert_eq!((hook.began_ms, hook.elapsed_ms), (600, 300));
    assert_eq!(hook.request, Some(1));
    let contexts: Vec<&TraceNode> = turn
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, NodeKind::Context(_)))
        .collect();
    let [cut, compacted] = contexts.as_slice() else {
        panic!("a cut and a compaction: {contexts:#?}");
    };
    assert_eq!(cut.label, crate::present::prompt_cut(9_000, 4_000));
    // The cut and the hook happened in the request's row, before the call.
    let row = request(turn, 1).cell.row;
    assert_eq!(
        cut.cell,
        Cell {
            row,
            lane: Lane::Aside { at: 0 }
        }
    );
    assert_eq!(
        hook.cell,
        Cell {
            row,
            lane: Lane::Aside { at: 1 }
        }
    );
    assert_eq!(compacted.label, crate::present::compacted(40, 6));
    assert_eq!((compacted.began_ms, compacted.elapsed_ms), (1_200, 600));
    assert_eq!(compacted.cell.row, call(turn, "c1").cell.row);
    for aside in [hook, *cut, *compacted] {
        assert!(turn
            .edges
            .iter()
            .all(|edge| edge.from != aside.id && edge.to != aside.id));
    }
}

/// A rejected draft is a card under the request that wrote it, and that
/// request's text is not the answer: the one asked again is.
#[test]
fn a_rejected_draft_is_not_the_answer() {
    let mut held = Held::new();
    held.begin(0, "explain");
    held.on(10, &request_start(1));
    held.on(100, &text_delta("A guess."));
    held.on(200, &request_end(1, 900, 10, 0, 50));
    held.on(210, &super::support::draft_rejected());
    held.on(300, &request_start(2));
    held.on(400, &text_delta("The answer."));
    held.on(500, &request_end(2, 950, 10, 0, 50));
    held.on(510, &done());
    held.on(520, &idle());

    let trace = held.trace(520);
    let turn = &trace.turns[0];
    let (first, second) = (request(turn, 1), request(turn, 2));
    let (NodeKind::Request(one), NodeKind::Request(two)) = (&first.kind, &second.kind) else {
        unreachable!()
    };
    assert!(!one.answer);
    assert!(two.answer);
    let draft = only(turn, |node| matches!(node.kind, NodeKind::Draft { .. }));
    assert_eq!((draft.inside, draft.request), (None, Some(1)));
    // The draft's text is the draft now, as its block is: the only text
    // left is the answer's.
    let text = only(turn, |node| matches!(node.kind, NodeKind::Text { .. }));
    assert_eq!(text.inside, Some(second.id));
    assert_eq!(text.label, "The answer.");
    assert_eq!(draft.began_ms, 100, "from where its text began");
    assert_eq!(draft.label, "unsupported claim");
    let blocks = held.t.turns();
    let Some(StepRef::Block { turn: 0, at }) = draft.step else {
        panic!("a draft opens its block: {:?}", draft.step);
    };
    assert!(matches!(blocks[0].blocks[at], Block::RejectedDraft { .. }));
    assert_eq!(
        turn.edges,
        [
            edge(you(turn).id, prompt(turn).id, EdgeKind::Next),
            edge(prompt(turn).id, first.id, EdgeKind::Next),
            edge(first.id, draft.id, EdgeKind::Next),
            edge(draft.id, second.id, EdgeKind::Next),
            edge(second.id, end(turn).id, EdgeKind::Next),
        ]
    );
}

/// Node ids stay the same as the turn grows, and no two nodes share one.
#[test]
fn node_ids_are_stable_and_unique() {
    let mut held = Held::new();
    held.begin(0, "read it");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    held.on(1_000, &start_read("c1", "a.rs"));
    let before = held.trace(1_000);
    held.on(1_100, &end_ok("c1"));
    held.on(1_200, &request_start(2));
    let after = held.trace(1_300);
    for node in &before.turns[0].nodes {
        assert!(after.turns[0].nodes.iter().any(|later| later.id == node.id
            && std::mem::discriminant(&later.kind) == std::mem::discriminant(&node.kind)));
    }
    let mut ids: Vec<NodeId> = after.turns[0].nodes.iter().map(|node| node.id).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), after.turns[0].nodes.len());
}

/// A question may come before its call's start: the call is heard of
/// there, starts with its start, and runs from the answer.
#[test]
fn a_question_before_its_calls_start_still_times_the_call() {
    let mut held = Held::new();
    held.begin(0, "run it");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    held.on(1_000, &ask_bash("c1"));
    held.on(1_200, &start_bash("c1"));
    let at = held.at(2_000);
    held.t
        .answered_at("c1", crate::ApprovalAnswer::AllowOnce, at);
    held.on(2_300, &end_ok("c1"));
    let trace = held.trace(2_300);
    let turn = &trace.turns[0];
    let run = call(turn, "c1");
    assert_eq!((run.began_ms, run.elapsed_ms), (2_000, 300));
    assert_eq!(run.label, "Run echo hi");
    let wait = only(turn, |node| matches!(node.kind, NodeKind::Waiting { .. }));
    assert_eq!((wait.began_ms, wait.elapsed_ms), (1_000, 1_000));
}

/// Every cut is a context node with its notice's words; a call renamed by
/// a gate takes its new words; calls made before any request hang from
/// your message; and a turn left open ends where the next begins.
#[test]
fn cuts_renames_and_calls_before_any_request() {
    let mut held = Held::new();
    held.begin(0, "go on");
    held.on(100, &start_read("c0", "a.rs"));
    held.on(
        110,
        &AgentEvent::ToolArgsRewritten {
            call_id: "c0".to_string(),
            label: capabilities_core::tool_label("read", &serde_json::json!({"path": "b.rs"})),
            args: serde_json::json!({"path": "b.rs"}),
        },
    );
    held.on(200, &end_ok("c0"));
    held.on(300, &request_start(1));
    held.on(
        400,
        &AgentEvent::ThinkingCut {
            thought: 2_500,
            limit: 2_000,
            recovery: crate::ThinkingRecovery::ReasoningOff,
        },
    );
    held.on(
        410,
        &AgentEvent::ThinkingRepeat {
            thought: 1_200,
            looped: 300,
            recovery: crate::ThinkingRecovery::ReasoningOff,
        },
    );
    held.on(
        420,
        &AgentEvent::RepeatCut {
            dropped: 600,
            bytes: 2_400,
        },
    );
    held.on(
        430,
        &AgentEvent::Compacted {
            before: 9,
            after: 3,
            in_turn: false,
            summary: None,
        },
    );
    held.begin(1_000, "next");

    let trace = held.t.trace();
    let turn = &trace.turns[0];
    assert_eq!(turn.elapsed_ms, 1_000, "ended where the next began");
    let read = call(turn, "c0");
    assert_eq!(read.label, "Read b.rs");
    assert_eq!(read.request, None);
    assert_eq!(read.cell, spine(1));
    assert!(turn
        .edges
        .contains(&edge(you(turn).id, read.id, EdgeKind::Call)));
    assert!(turn
        .edges
        .contains(&edge(read.id, prompt(turn).id, EdgeKind::Result)));
    assert!(turn
        .edges
        .contains(&edge(prompt(turn).id, request(turn, 1).id, EdgeKind::Next)));
    assert_eq!(
        request(turn, 1).status,
        NodeStatus::Failed,
        "its end never came"
    );
    let labels: Vec<&str> = turn
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, NodeKind::Context(_)))
        .map(|node| node.label.as_str())
        .collect();
    assert_eq!(
        labels,
        [
            crate::present::thinking_cut(2_500, 2_000, crate::ThinkingRecovery::ReasoningOff),
            crate::present::thinking_repeat(1_200, 300, crate::ThinkingRecovery::ReasoningOff),
            crate::present::repeat_cut(600),
            crate::present::compacted(9, 3),
        ]
    );
    assert_eq!(trace.turns.len(), 2);
}

fn text_nodes(turn: &TraceTurn) -> Vec<&TraceNode> {
    turn.nodes
        .iter()
        .filter(|node| matches!(node.kind, NodeKind::Text { .. }))
        .collect()
}

/// With a count, only this stream's text is the draft: the text an earlier
/// request wrote stands.
#[test]
fn a_rejected_stream_takes_only_its_own_text() {
    let mut held = Held::new();
    held.begin(0, "explain");
    held.on(10, &request_start(1));
    held.on(100, &text_delta("Kept part. "));
    held.on(200, &request_end(1, 900, 10, 0, 50));
    held.on(210, &request_start(2));
    held.on(300, &text_delta("drafted bit"));
    held.on(400, &super::support::stream_rejected("drafted bit"));
    held.on(410, &request_end(2, 900, 10, 0, 50));
    held.on(420, &request_start(3));
    held.on(500, &text_delta("final"));
    held.on(600, &request_end(3, 950, 10, 0, 50));
    held.on(610, &done());
    held.on(620, &idle());

    let trace = held.trace(620);
    let turn = &trace.turns[0];
    let labels: Vec<(&str, Option<NodeId>)> = text_nodes(turn)
        .iter()
        .map(|node| (node.label.as_str(), node.inside))
        .collect();
    assert_eq!(
        labels,
        [
            ("Kept part.", Some(request(turn, 1).id)),
            ("final", Some(request(turn, 3).id)),
        ]
    );
    let draft = only(turn, |node| matches!(node.kind, NodeKind::Draft { .. }));
    assert_eq!((draft.inside, draft.request), (None, Some(2)));
}

/// A reply continued past the length limit is one block in the turn and a
/// part of each request in the trace: each request holds the text it
/// streamed, timed within it, and a thought carried on opens the same block.
#[test]
fn a_continued_reply_is_a_part_of_each_request() {
    let mut held = Held::new();
    held.begin(0, "write it all");
    held.on(10, &request_start(1));
    held.on(100, &text_delta("The first half"));
    held.on(500, &request_end(1, 900, 2_000, 0, 50));
    held.on(510, &request_start(2));
    held.on(600, &text_delta(" and the rest."));
    held.on(900, &request_end(2, 950, 10, 0, 50));
    held.on(950, &done());
    held.on(1_000, &idle());

    let trace = held.trace(1_000);
    let turn = &trace.turns[0];
    let (first, second) = (request(turn, 1), request(turn, 2));
    let texts = text_nodes(turn);
    let [one, two] = texts.as_slice() else {
        panic!("a text part of each request: {texts:#?}");
    };
    assert_eq!(
        (one.inside, one.label.as_str()),
        (Some(first.id), "The first half")
    );
    assert_eq!((one.began_ms, one.elapsed_ms), (100, 410));
    assert_eq!(
        (two.inside, two.label.as_str()),
        (Some(second.id), "and the rest.")
    );
    assert_eq!((two.began_ms, two.elapsed_ms), (510, 440));
    assert!(matches!(two.kind, NodeKind::Text { answer: true }));
    let blocks = held.t.turns();
    let text_blocks = blocks[0]
        .blocks
        .iter()
        .filter(|block| matches!(block, Block::Text { .. }))
        .count();
    assert_eq!(text_blocks, 1, "the blocks are as they were");

    let mut held = Held::new();
    held.begin(0, "think it through");
    held.on(10, &request_start(1));
    held.on(100, &thinking("Step one"));
    held.on(500, &request_end(1, 900, 2_000, 0, 50));
    held.on(510, &request_start(2));
    held.on(600, &thinking(", step two."));
    let trace = held.trace(700);
    let thoughts: Vec<&TraceNode> = trace.turns[0]
        .nodes
        .iter()
        .filter(|node| matches!(node.kind, NodeKind::Thinking))
        .collect();
    let [one, two] = thoughts.as_slice() else {
        panic!("a thought part of each request: {thoughts:#?}");
    };
    assert!(one.step.is_some());
    assert_eq!(one.step, two.step, "one block, opened from either part");
}

/// One delta past the head's bound keeps no more than the bound, cut where
/// a character ends.
#[test]
fn an_oversized_delta_keeps_a_bounded_head() {
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &request_start(1));
    held.on(100, &text_delta(&"é".repeat(1_000)));
    let trace = held.trace(200);
    let turn = &trace.turns[0];
    let text = only(turn, |node| matches!(node.kind, NodeKind::Text { .. }));
    assert_eq!(text.label, "é".repeat(256));
    let NodeKind::Request(facts) = &request(turn, 1).kind else {
        unreachable!()
    };
    assert_eq!(facts.text, "é".repeat(256));
}

/// A hook that runs while a call waits on you sits in the call's row, not
/// in the request's above it: the row was under way from the question.
#[test]
fn a_hook_during_a_wait_sits_in_the_calls_row() {
    let mut held = Held::new();
    held.begin(0, "run it");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    held.on(1_000, &start_bash("c1"));
    held.on(1_000, &ask_bash("c1"));
    held.on(
        1_500,
        &AgentEvent::HookRunning {
            label: Some("Checking the call".to_string()),
        },
    );
    held.on(1_600, &AgentEvent::HookRunning { label: None });
    let at = held.at(4_000);
    held.t
        .answered_at("c1", crate::ApprovalAnswer::AllowOnce, at);
    held.on(4_500, &end_ok("c1"));
    let trace = held.trace(4_500);
    let turn = &trace.turns[0];
    let hook = only(turn, |node| matches!(node.kind, NodeKind::Hook));
    assert_eq!(hook.cell.row, call(turn, "c1").cell.row);
}

/// An allow through the question, on the frontend's own clock, ends the
/// wait there: the call runs from the answer.
#[test]
fn an_allow_through_the_question_ends_the_wait_on_its_clock() {
    let mut held = Held::new();
    held.begin(0, "run it");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    held.on(1_000, &start_bash("c1"));
    held.on(1_010, &ask_bash("c1"));
    let prompt = Prompt::new(
        7,
        "bash".to_string(),
        serde_json::json!({ "command": "echo hi" }),
        None,
        Path::new("."),
    )
    .with_call_id("c1".to_string());
    let at = held.at(3_010);
    let ops = prompt.answer_at(Choice::AllowOnce, &mut held.t, at);
    assert!(!ops.is_empty());
    held.on(3_510, &end_ok("c1"));

    let trace = held.trace(3_600);
    let turn = &trace.turns[0];
    let wait = only(turn, |node| matches!(node.kind, NodeKind::Waiting { .. }));
    assert_eq!((wait.elapsed_ms, wait.status), (2_000, NodeStatus::Done));
    let run = call(turn, "c1");
    assert_eq!((run.began_ms, run.elapsed_ms), (3_010, 500));
    assert_eq!(run.status, NodeStatus::Done);
}

/// How a request's stream ended is its node's status; a usage the server
/// did not close with has no cache share.
#[test]
fn a_failed_or_stopped_request_says_so() {
    let ended = |n, ending, cache_reported| AgentEvent::RequestEnd {
        n,
        ending,
        usage: model::Usage {
            input_tokens: 900,
            output_tokens: 10,
            cache_read_tokens: 0,
            cache_creation_tokens: 0,
        },
        cache_reported,
        usage_reported: true,
        first_token_ms: None,
        stop: None,
        broke: None,
    };
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &request_start(1));
    held.on(100, &ended(1, crate::RequestEnding::Failed, false));
    held.on(110, &request_start(2));
    held.on(200, &ended(2, crate::RequestEnding::Stopped, false));
    held.on(210, &request_start(3));
    held.on(300, &ended(3, crate::RequestEnding::Answered, true));
    let trace = held.trace(400);
    let turn = &trace.turns[0];
    let facts = |n| match &request(turn, n).kind {
        NodeKind::Request(facts) => facts.clone(),
        _ => unreachable!(),
    };
    assert_eq!(request(turn, 1).status, NodeStatus::Failed);
    assert_eq!(request(turn, 2).status, NodeStatus::Stopped);
    assert_eq!(request(turn, 3).status, NodeStatus::Done);
    assert_eq!(facts(1).ending, Some(crate::RequestEnding::Failed));
    assert_eq!(facts(2).cache_read_percent, None, "not known");
    assert_eq!(facts(3).cache_read_percent, Some(0));
}

/// A frame says its turn's number, time and tokens, `running` while it
/// runs; a card says its type, its title, what qualifies it and its time.
#[test]
fn a_frame_and_its_cards_say_what_ran() {
    let mut held = Held::new();
    held.begin(0, "read it\nplease");
    held.on(10, &request_start(1));
    held.on(100, &thinking("I should read the file."));
    held.on(600, &text_delta("Let me look."));
    held.on(700, &request_end(1, 12_400, 96, 0, 90));
    held.on(1_000, &start_read("c1", "src/lib.rs"));
    held.on(1_100, &end_ok("c1"));
    held.on(1_110, &request_start(2));

    let running = held.trace(1_500);
    assert_eq!(running.turns[0].title(), "Turn 1 · running · 12k → 96");

    held.on(1_400, &text_delta("It holds the reducer."));
    held.on(1_900, &request_end(2, 13_000, 30, 1_000, 250));
    held.on(1_950, &totals(25_400, 126));
    held.on(2_000, &idle());
    let trace = held.trace(2_000);
    let turn = &trace.turns[0];
    assert_eq!(turn.title(), "Turn 1 · 2s · 25k → 126");

    let words = |node: &TraceNode| turn.words(node);
    let you = words(you(turn));
    assert_eq!((you.word.as_str(), you.title.as_str()), ("You", "read it"));
    assert_eq!((you.meta, you.took), (None, None));
    let first = words(request(turn, 1));
    assert_eq!(first.word, "Model");
    assert_eq!(first.title, "Let me look.", "the text it wrote");
    assert_eq!(
        first.meta.as_deref(),
        Some("12k → 96"),
        "its tokens alone: the thought and the model are the caption's"
    );
    assert_eq!(first.took.as_deref(), Some("690ms"));
    let read = words(call(turn, "c1"));
    assert_eq!(
        (read.word.as_str(), read.title.as_str()),
        ("Read", "src/lib.rs"),
        "the verb and the target, never the tool's name"
    );
    assert_eq!(read.took.as_deref(), Some("100ms"));
    let end = words(end(turn));
    assert_eq!(end.word, "Done");
    assert_eq!(end.took, None);

    // A request that wrote nothing is named by its model; a saved turn's
    // frame has no time.
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &request_start(1));
    let trace = held.trace(50);
    let quiet = trace.turns[0].words(request(&trace.turns[0], 1));
    assert_eq!((quiet.title.as_str(), quiet.meta), ("No reply yet", None));
    let mut held = Held::new();
    held.t
        .replay_saved("what is this?".to_string(), "A reducer.".to_string());
    let trace = held.trace(0);
    assert_eq!(trace.turns[0].title(), "Turn 1");
    let answer = trace.turns[0].words(&trace.turns[0].nodes[1]);
    assert_eq!((answer.word.as_str(), answer.took), ("Answer", None));
}

/// A fold is named by the verb its calls share, else as calls.
#[test]
fn a_fold_is_named_by_the_verb_its_calls_share() {
    let mut held = Held::new();
    held.begin(0, "read them all");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    let ids = ["1", "2", "3", "4", "5", "6"];
    for (at, id) in (1_000..).zip(ids) {
        held.on(at, &start_read(id, &format!("{id}.rs")));
    }
    let trace = held.trace(1_200);
    let turn = &trace.turns[0];
    let fold = only(turn, |node| matches!(node.kind, NodeKind::Fold { .. }));
    let words = turn.words(fold);
    assert_eq!(
        (words.word.as_str(), words.title.as_str()),
        ("Read", "6 files")
    );

    let mut held = Held::new();
    held.begin(0, "mixed");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    for (at, id) in (1_000..).zip(ids) {
        if id == "6" {
            held.on(at, &start_bash(id));
        } else {
            held.on(at, &start_read(id, &format!("{id}.rs")));
        }
    }
    let trace = held.trace(1_200);
    let turn = &trace.turns[0];
    let fold = only(turn, |node| matches!(node.kind, NodeKind::Fold { .. }));
    assert_eq!(turn.words(fold).word, "Calls");
}

/// A request that wrote no text is named by what it did: the calls its reply
/// made.
#[test]
fn a_request_that_wrote_nothing_says_what_it_called() {
    let mut held = Held::new();
    held.begin(0, "look around");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    for (at, id) in [(1_000, "a"), (1_001, "b"), (1_002, "c")] {
        held.on(at, &start_read(id, &format!("{id}.rs")));
    }
    held.on(1_100, &request_start(2));
    held.on(1_200, &request_end(2, 900, 60, 0, 120));
    held.on(1_300, &start_read("d", "d.rs"));
    let trace = held.trace(1_400);
    let turn = &trace.turns[0];
    assert_eq!(turn.words(request(turn, 1)).title, "Called 3 tools");
    assert_eq!(turn.words(request(turn, 2)).title, "Called 1 tool");
    let wrote_nothing = {
        let mut held = Held::new();
        held.begin(0, "go");
        held.on(10, &request_start(1));
        held.on(20, &request_end(1, 900, 0, 0, 10));
        held.trace(30)
    };
    let turn = &wrote_nothing.turns[0];
    assert_eq!(turn.words(request(turn, 1)).title, "No reply");
}

/// One turn read alone is the turn the whole trace holds, so a reader may
/// keep the turns that ended and read again only the one that runs.
#[test]
fn one_turn_read_alone_is_the_same_turn() {
    let mut held = Held::new();
    held.begin(0, "first");
    held.on(10, &request_start(1));
    held.on(300, &text_delta("Done here."));
    held.on(400, &request_end(1, 900, 20, 0, 90));
    held.on(450, &totals(900, 20));
    held.on(500, &idle());
    held.begin(1_000, "second");
    held.on(1_010, &request_start(1));
    held.on(1_100, &start_read("c1", "src/lib.rs"));
    let at = held.at(1_500);
    let whole = held.t.trace_at(at);
    assert_eq!(held.t.turn_count(), 2);
    for (n, turn) in whole.turns.iter().enumerate() {
        let alone = held.t.trace_turn_at(n, at).expect("a turn");
        assert_eq!(format!("{alone:?}"), format!("{turn:?}"), "turn {n}");
    }
    assert!(held.t.trace_turn_at(2, at).is_none());
}

/// A status says itself in the words a step says it.
#[test]
fn a_status_says_itself_in_words() {
    assert_eq!(NodeStatus::Waiting.words(), crate::present::WAITING_ON_YOU);
    assert_eq!(NodeStatus::Denied.words(), crate::present::STEP_DENIED);
    assert_eq!(NodeStatus::Running.words(), "running");
    assert_eq!(NodeStatus::Failed.words(), "failed");
}

/// A fold says what went wrong among its calls on its card, so a failure
/// is not hidden in it; one where all went well says nothing more.
#[test]
fn a_fold_counts_its_failed_calls_on_its_card() {
    let mut held = Held::new();
    held.begin(0, "read them all");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    let ids = ["1", "2", "3", "4", "5", "6"];
    for (at, id) in (1_000..).zip(ids) {
        held.on(at, &start_read(id, &format!("{id}.rs")));
    }
    let clean = held.trace(1_500);
    let fold = only(&clean.turns[0], |node| {
        matches!(node.kind, NodeKind::Fold { .. })
    });
    assert_eq!(clean.turns[0].words(fold).meta, None, "nothing went wrong");
    for (at, id) in (2_000..).step_by(100).zip(ids) {
        let failed = matches!(id, "2" | "5");
        held.on(
            at,
            &if failed {
                AgentEvent::ToolEnd {
                    call_id: id.to_string(),
                    result: r#"{"code":"error","error":"not found"}"#.to_string(),
                    held: None,
                }
            } else {
                end_ok(id)
            },
        );
    }
    let trace = held.trace(2_700);
    let turn = &trace.turns[0];
    let fold = only(turn, |node| matches!(node.kind, NodeKind::Fold { .. }));
    assert_eq!(turn.words(fold).meta.as_deref(), Some("2 failed"));
}

/// A thought cut at the length limit before it had words marks the request
/// its words came in, not the one that ran out, and no thought is a card.
#[test]
fn a_thought_with_words_only_past_a_cut_marks_the_request_they_came_in() {
    let mut held = Held::new();
    held.begin(0, "think it over");
    held.on(10, &request_start(1));
    held.on(100, &thinking("  "));
    held.on(500, &request_end(1, 900, 2_000, 0, 50));
    held.on(510, &request_start(2));
    held.on(600, &thinking("Now it has words."));
    held.on(800, &text_delta("Done thinking."));
    held.on(900, &request_end(2, 950, 10, 0, 50));
    held.on(950, &done());
    held.on(1_000, &idle());

    let trace = held.trace(1_000);
    let turn = &trace.turns[0];
    assert!(
        turn.nodes
            .iter()
            .all(|node| !matches!(node.kind, NodeKind::Thinking) || node.inside.is_some()),
        "no thought is a card: {:#?}",
        turn.nodes
    );
    let (first, second) = (request(turn, 1), request(turn, 2));
    assert_eq!(turn.words(first).thought, None, "it had no words yet");
    assert_eq!(turn.words(second).thought.as_deref(), Some("290ms"));
    let walk = turn.walk();
    assert!(
        walk.iter().all(|stop| !matches!(
            stop.opens,
            crate::turn::trace::Opens::Step(StepRef::Block { .. })
        )),
        "no thought is a stop: {walk:#?}"
    );
    assert_eq!(
        held.t.request_thought(0, 2).as_deref(),
        Some("  Now it has words."),
        "the block it carried on, whole"
    );
}
