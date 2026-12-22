//! Trace tests of drafts and rejected streams, waits, and what a failed request or a frame says.

use super::*;

/// A rejected draft is a card under the request that wrote it, and that
/// request's text is not the answer: the one asked again is.
#[test]
fn a_rejected_draft_is_not_the_answer() {
    let mut held = Held::new();
    held.begin(0, "explain");
    held.on(10, &request_start(1));
    held.on(100, &text_delta("A guess."));
    held.on(200, &request_end(1, 900, 10, 0, 50));
    held.on(210, &super::super::support::draft_rejected());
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
    let blocks = held.transcript.turns();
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
    held.transcript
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

    let trace = held.transcript.trace();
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
    held.on(400, &super::super::support::stream_rejected("drafted bit"));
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
    let blocks = held.transcript.turns();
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
    held.transcript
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
    let ops = prompt.answer_at(ApprovalChoice::AllowOnce, &mut held.transcript, at);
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
        watch: None,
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
    held.transcript
        .replay_saved("what is this?".to_string(), "A reducer.".to_string());
    let trace = held.trace(0);
    assert_eq!(trace.turns[0].title(), "Turn 1");
    let answer = trace.turns[0].words(&trace.turns[0].nodes[1]);
    assert_eq!((answer.word.as_str(), answer.took), ("Answer", None));
}
