//! Trace tests of requests, calls, folds of calls, waits, hooks and cuts on the layout.

use super::*;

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
    assert_eq!(turn.outcome, TurnStatus::Done);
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
        NodeCell {
            row: 2,
            lane: Lane::Beside { at: 0 }
        }
    );
    assert_eq!(text.step, None, "text is no step of the detail view");

    let end = end(turn);
    assert!(matches!(end.kind, NodeKind::End(TurnStatus::Done)));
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
        crate::present::StepSource::Call(Some(capabilities_core::ToolIdentity::Read))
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
    assert_eq!(Opens::of(thought), None, "read on its request's page");
    assert!(WalkStop::all(turn)
        .iter()
        .all(|stop| stop.node != thought.id));
    assert_eq!(turn.words(first).thought.as_deref(), Some("500ms"));
    assert_eq!(turn.words(second).thought, None, "it did not think");
    assert_eq!(
        held.transcript.request_thought(0, 1).as_deref(),
        Some("I should read the file.")
    );
    assert_eq!(held.transcript.request_thought(0, 2), None);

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
    assert_eq!(turn.outcome, TurnStatus::Running);
    let (first, second) = (request(turn, 1), request(turn, 2));
    let calls: Vec<&TraceNode> = ["a", "b", "c"].iter().map(|id| call(turn, id)).collect();
    for (at, node) in calls.iter().enumerate() {
        assert_eq!(
            node.cell,
            NodeCell {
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
            NodeCell {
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
    held.transcript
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
        NodeCell {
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
    prompt.settle(ApprovalChoice::Deny, &mut held.transcript);
    held.on(1_500, &stopped());

    let trace = held.trace(1_500);
    let turn = &trace.turns[0];
    let wait = only(turn, |node| matches!(node.kind, NodeKind::Waiting { .. }));
    assert_eq!(wait.status, NodeStatus::Denied);
    assert_eq!(call(turn, "c1").status, NodeStatus::Denied);
    assert_eq!(turn.outcome, TurnStatus::Cancelled);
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
    assert_eq!(turn.outcome, TurnStatus::Cancelled);
    assert_eq!(turn.elapsed_ms, 2_000);
    let read = call(turn, "c1");
    assert_eq!(read.status, NodeStatus::Stopped);
    assert_eq!(read.elapsed_ms, 1_000);
    let end = end(turn);
    assert!(matches!(end.kind, NodeKind::End(TurnStatus::Cancelled)));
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
    assert_eq!(turn.outcome, TurnStatus::Running);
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
    held.transcript.replay_saved(
        "what is this?".to_string(),
        "A reducer.\nIt folds.".to_string(),
    );

    let trace = held.trace(0);
    let [turn] = trace.turns.as_slice() else {
        panic!("one turn: {trace:#?}");
    };
    assert!(turn.saved);
    assert_eq!(turn.outcome, TurnStatus::Done);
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
        NodeCell {
            row,
            lane: Lane::Aside { at: 0 }
        }
    );
    assert_eq!(
        hook.cell,
        NodeCell {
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
