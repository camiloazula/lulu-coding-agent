//! The walk: one reading order over the trace (`trace::walk`), every stop
//! with the node drawn for it and what the detail view opens.

use super::support::{
    ask_bash, done, draft_rejected, end_ok, request_end, request_start, start_bash, start_read,
    text_delta, thinking, Held,
};
use crate::turn::trace::{stop_place, CallRef, NodeKind, Opens, StepRef, Stop, TraceTurn};
use crate::AgentEvent;

fn idle() -> AgentEvent {
    AgentEvent::TurnIdle
}

/// Each stop of `turn`'s walk in a word or two: what it is, by its node.
fn read(turn: &TraceTurn) -> Vec<String> {
    turn.walk().iter().map(|stop| said(turn, stop)).collect()
}

fn said(turn: &TraceTurn, stop: &Stop) -> String {
    let node = turn.node(stop.node).expect("a node of the turn");
    let call_of = |id| match turn.node(id).map(|node| &node.kind) {
        Some(NodeKind::Tool(facts)) => facts.call.id.clone(),
        _ => String::from("?"),
    };
    match &node.kind {
        NodeKind::You => "you".to_string(),
        NodeKind::Prompt(_) => "prompt".to_string(),
        NodeKind::Request(facts) => format!("request {}", facts.n),
        NodeKind::Thinking => "thought".to_string(),
        NodeKind::Text { .. } => "answer".to_string(),
        NodeKind::Draft { .. } => "draft".to_string(),
        NodeKind::Tool(facts) => format!("call {}", facts.call.id),
        NodeKind::Fold { .. } => "fold".to_string(),
        NodeKind::Waiting { held, .. } => format!("wait {}", call_of(*held)),
        NodeKind::Hook => "hook".to_string(),
        NodeKind::Context(_) => "cut".to_string(),
        NodeKind::Nudge(_) => "nudge".to_string(),
        NodeKind::Setting(change) => change.word(),
        NodeKind::Unplaced(_) => "unplaced".to_string(),
        NodeKind::End(_) => "end".to_string(),
    }
}

/// The stop of `turn` that `word` says (as [`said`] reads it).
fn stop<'a>(turn: &TraceTurn, walk: &'a [Stop], word: &str) -> &'a Stop {
    walk.iter()
        .find(|stop| said(turn, stop) == word)
        .unwrap_or_else(|| panic!("{word}: {walk:#?}"))
}

/// A plain answer: your message, the request (its text is read on its
/// page), the end; the conversation's first request has its Prompt node
/// just before it, a page of its own.
#[test]
fn a_plain_answer_is_three_stops_and_its_prompt() {
    let mut held = Held::new();
    held.begin(0, "explain this");
    held.on(10, &request_start(1));
    held.on(300, &text_delta("Here is how."));
    held.on(900, &request_end(1, 1_200, 40, 600, 290));
    held.on(950, &done());
    held.on(1_000, &idle());
    let trace = held.trace(1_000);
    let turn = &trace.turns[0];
    assert_eq!(read(turn), ["you", "prompt", "request 1", "end"]);
    let walk = turn.walk();
    assert!(walk.iter().all(|stop| stop.turn == 0 && !stop.rides()));
    assert_eq!(walk[0].opens, Opens::Page);
    assert_eq!(walk[1].opens, Opens::Page, "the Prompt node opens its page");
    assert_eq!(walk[2].opens, Opens::Page);
    assert_eq!(walk[3].opens, Opens::Turn, "the end opens the turn's page");
}

/// A reply of three calls with a thought before them and a wait on the
/// last: the request, its thought (drawn as the request), the calls left to
/// right, the wait just before the call it held, the next request, the end.
#[test]
fn a_fan_is_read_left_to_right_a_wait_before_its_call() {
    let mut held = Held::new();
    held.begin(0, "find it");
    held.on(10, &request_start(1));
    held.on(100, &thinking("Three places at once."));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    held.on(600, &start_read("a", "a.rs"));
    held.on(610, &start_read("b", "b.rs"));
    held.on(620, &start_bash("c"));
    held.on(650, &end_ok("a"));
    held.on(660, &end_ok("b"));
    held.on(700, &ask_bash("c"));
    let at = held.at(3_700);
    held.t
        .answered_at("c", crate::ApprovalAnswer::AllowOnce, at);
    held.on(3_800, &end_ok("c"));
    held.on(3_900, &request_start(2));
    held.on(4_000, &text_delta("It is in a.rs."));
    held.on(4_500, &request_end(2, 950, 10, 0, 50));
    held.on(4_600, &done());
    held.on(4_700, &idle());
    let trace = held.trace(4_700);
    let turn = &trace.turns[0];
    assert_eq!(
        read(turn),
        [
            "you",
            "prompt",
            "request 1",
            "thought",
            "call a",
            "call b",
            "wait c",
            "call c",
            "request 2",
            "end"
        ]
    );
    let walk = turn.walk();
    let thought = stop(turn, &walk, "thought");
    assert_eq!(
        thought.drawn_as, thought.node,
        "a thought is a card of its own"
    );
    assert!(!thought.rides());
    assert!(matches!(
        thought.opens,
        Opens::Step(StepRef::Block { turn: 0, .. })
    ));
    let (wait, run) = (stop(turn, &walk, "wait c"), stop(turn, &walk, "call c"));
    assert_eq!(wait.drawn_as, wait.node, "a wait is drawn on its edge");
    assert_eq!(wait.opens, Opens::Page, "a wait has a page of its own");
    assert_eq!(run.opens, Opens::Step(StepRef::Call(CallRef::new(0, "c"))));
    assert!(!run.rides());
}

/// Six calls fold: the fold is a stop, then each call it holds (drawn as
/// the fold), a wait on one just before it; no step twice.
#[test]
fn a_fold_is_a_stop_then_each_call_it_holds() {
    let mut held = Held::new();
    held.begin(0, "read them all");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    let ids = ["1", "2", "3", "4", "5"];
    for (at, id) in (1_000..).zip(ids) {
        held.on(at, &start_read(id, &format!("{id}.rs")));
    }
    held.on(1_010, &start_bash("6"));
    held.on(1_020, &ask_bash("6"));
    let at = held.at(2_000);
    held.t
        .answered_at("6", crate::ApprovalAnswer::AllowOnce, at);
    for (at, id) in (2_100..).step_by(100).zip(ids.into_iter().chain(["6"])) {
        held.on(at, &end_ok(id));
    }
    held.on(2_800, &request_start(2));
    let trace = held.trace(2_900);
    let turn = &trace.turns[0];
    assert_eq!(
        read(turn),
        [
            "you",
            "prompt",
            "request 1",
            "fold",
            "call 1",
            "call 2",
            "call 3",
            "call 4",
            "call 5",
            "wait 6",
            "call 6",
            "request 2"
        ]
    );
    let walk = turn.walk();
    let fold = stop(turn, &walk, "fold");
    assert_eq!(fold.opens, Opens::Page);
    assert!(!fold.rides());
    for id in ["1", "6"] {
        let call = stop(turn, &walk, &format!("call {id}"));
        assert_eq!(
            call.drawn_as, fold.node,
            "a folded call is drawn as its fold"
        );
        assert!(call.rides());
    }
    let wait = stop(turn, &walk, "wait 6");
    assert_eq!(wait.drawn_as, wait.node);
    let mut opened: Vec<&Opens> = walk.iter().map(|stop| &stop.opens).collect();
    let all = opened.len();
    opened.retain(|opens| matches!(opens, Opens::Step(_)));
    opened.dedup();
    assert_eq!(opened.len(), 6, "six steps, each once, of {all} stops");
}

/// A rejected draft rides in the request that wrote it, and is a step: the
/// request, its draft, the one asked again.
#[test]
fn a_rejected_draft_is_a_stop_after_its_request() {
    let mut held = Held::new();
    held.begin(0, "explain");
    held.on(10, &request_start(1));
    held.on(100, &text_delta("A guess."));
    held.on(200, &request_end(1, 900, 10, 0, 50));
    held.on(210, &draft_rejected());
    held.on(300, &request_start(2));
    held.on(400, &text_delta("The answer."));
    held.on(500, &request_end(2, 950, 10, 0, 50));
    held.on(510, &done());
    held.on(520, &idle());
    let trace = held.trace(520);
    let turn = &trace.turns[0];
    assert_eq!(
        read(turn),
        ["you", "prompt", "request 1", "draft", "request 2", "end"]
    );
    let walk = turn.walk();
    let draft = stop(turn, &walk, "draft");
    assert_eq!(draft.drawn_as, draft.node, "a draft is a card of its own");
    assert!(matches!(draft.opens, Opens::Step(StepRef::Block { .. })));
}

/// A slow hook and a cut come after the cards of the row they happened in,
/// before the next row; one in the last row comes before the end only when
/// it happened there.
#[test]
fn asides_are_read_after_their_rows_cards() {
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
    held.on(2_000, &request_end(2, 4_000, 60, 0, 120));
    held.on(2_100, &done());
    held.on(2_200, &idle());
    let trace = held.trace(2_200);
    let turn = &trace.turns[0];
    assert_eq!(
        read(turn),
        [
            "you",
            "prompt",
            "request 1",
            "cut",
            "hook",
            "call c1",
            "cut",
            "request 2",
            "end"
        ]
    );
    let walk = turn.walk();
    assert!(walk
        .iter()
        .filter(|stop| matches!(said(turn, stop).as_str(), "cut" | "hook"))
        .all(|stop| stop.opens == Opens::Page && !stop.rides()));
}

/// A saved turn is your message and the answer, each a page.
#[test]
fn a_saved_turn_is_its_two_nodes() {
    let mut held = Held::new();
    held.t
        .replay_saved("what is this?".to_string(), "A reducer.".to_string());
    let trace = held.trace(0);
    let turn = &trace.turns[0];
    assert_eq!(read(turn), ["you", "answer"]);
    assert!(turn.walk().iter().all(|stop| stop.opens == Opens::Page));
}

/// The walk of the conversation is each turn's, in turn order, each stop
/// with its turn; the place says the stop and the turn.
#[test]
fn turns_follow_each_other() {
    let mut held = Held::new();
    held.t
        .replay_saved("what is this?".to_string(), "A reducer.".to_string());
    held.begin(0, "and then?");
    held.on(10, &request_start(1));
    held.on(100, &start_read("a", "a.rs"));
    held.on(200, &end_ok("a"));
    held.on(300, &request_start(2));
    held.on(400, &request_end(2, 900, 10, 0, 50));
    held.on(500, &done());
    held.on(600, &idle());
    held.begin(1_000, "more");
    held.on(1_010, &request_start(1));
    let trace = held.trace(1_100);
    let walk = trace.walk();
    let turns: Vec<usize> = walk.iter().map(|stop| stop.turn).collect();
    // The second turn's first request is the conversation's first: its
    // Prompt node is a stop; the third's was sent the same, and has none.
    assert_eq!(turns, [0, 0, 1, 1, 1, 1, 1, 1, 2, 2]);
    let counted: usize = trace.turns.iter().map(|turn| turn.walk().len()).sum();
    assert_eq!(walk.len(), counted);
    assert_eq!(said(&trace.turns[1], &walk[3]), "prompt");
    assert_eq!(said(&trace.turns[1], &walk[5]), "call a");
    assert_eq!(stop_place(6, 10, 1), "7 of 10 · turn 2");
    assert_eq!(stop_place(0, 1, 0), "1 of 1 · turn 1");
}

/// As a turn runs, what came stays where it was: each walk is the start of
/// the next, and a thought carried on into the next request is one stop.
#[test]
fn the_order_holds_as_a_running_turn_grows() {
    let mut held = Held::new();
    held.begin(0, "think it through");
    let mut walks = Vec::new();
    let beats: Vec<(u64, AgentEvent)> = vec![
        (10, request_start(1)),
        (100, thinking("Step one")),
        (500, request_end(1, 900, 2_000, 0, 50)),
        (510, request_start(2)),
        (600, thinking(", step two.")),
        (700, request_end(2, 900, 10, 0, 50)),
        (800, start_read("a", "a.rs")),
        (900, end_ok("a")),
        (1_000, request_start(3)),
        (1_100, text_delta("Done.")),
        (1_200, request_end(3, 900, 10, 0, 50)),
        (1_300, done()),
        (1_400, idle()),
    ];
    for (at, event) in &beats {
        held.on(*at, event);
        walks.push(held.trace(*at).turns[0].walk());
    }
    for pair in walks.windows(2) {
        let (before, after) = (&pair[0], &pair[1]);
        assert!(
            after.starts_with(before),
            "{before:#?} is the start of {after:#?}"
        );
    }
    let trace = held.trace(1_400);
    assert_eq!(
        read(&trace.turns[0]),
        [
            "you",
            "prompt",
            "request 1",
            "thought",
            "request 2",
            "call a",
            "request 3",
            "end"
        ]
    );
}

/// Whether `before`'s stops are, in their order, among `after`'s: each the
/// same node opening the same thing (a call that folded is drawn as its
/// fold now).
fn kept_in_order(before: &[Stop], after: &[Stop]) -> bool {
    let mut rest = after.iter();
    before
        .iter()
        .all(|stop| rest.any(|other| other.node == stop.node && other.opens == stop.opens))
}

/// Three ways a running turn's walk grows other than at its end: a sixth
/// call folds the reply (the fold's stop comes before its first call), a
/// wait comes on a call already read (before it), a draft is rejected
/// after its reply's calls were read (before them). What was there keeps
/// its order: only where a stop is counted from moves.
#[test]
fn what_came_keeps_its_order_when_a_stop_comes_before_it() {
    // A sixth call folds the reply.
    let mut held = Held::new();
    held.begin(0, "read them all");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    for (at, id) in (1_000..).zip(["1", "2", "3", "4", "5"]) {
        held.on(at, &start_read(id, &format!("{id}.rs")));
    }
    let five = held.trace(1_100).turns[0].walk();
    held.on(1_200, &start_read("6", "6.rs"));
    let trace = held.trace(1_300);
    let six = trace.turns[0].walk();
    assert!(!six.starts_with(&five));
    assert!(kept_in_order(&five, &six), "{five:#?} in {six:#?}");
    assert_eq!(
        read(&trace.turns[0])[..5],
        ["you", "prompt", "request 1", "fold", "call 1"]
    );

    // A wait comes on a call already read.
    let mut held = Held::new();
    held.begin(0, "run it");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    held.on(600, &start_bash("c"));
    let asked = held.trace(650).turns[0].walk();
    held.on(700, &ask_bash("c"));
    let trace = held.trace(800);
    let waiting = trace.turns[0].walk();
    assert!(!waiting.starts_with(&asked));
    assert!(kept_in_order(&asked, &waiting));
    assert_eq!(
        read(&trace.turns[0]),
        ["you", "prompt", "request 1", "wait c", "call c"]
    );

    // A draft is rejected after its reply's calls were read.
    let mut held = Held::new();
    held.begin(0, "explain");
    held.on(10, &request_start(1));
    held.on(100, &text_delta("A guess."));
    held.on(200, &request_end(1, 900, 10, 0, 50));
    held.on(300, &start_read("a", "a.rs"));
    let called = held.trace(350).turns[0].walk();
    held.on(400, &draft_rejected());
    let trace = held.trace(450);
    let rejected = trace.turns[0].walk();
    assert!(
        kept_in_order(&called, &rejected),
        "{called:#?} in {rejected:#?}"
    );
    let words = read(&trace.turns[0]);
    let (draft, call) = (
        words.iter().position(|word| word == "draft"),
        words.iter().position(|word| word == "call a"),
    );
    assert!(draft.is_some() && draft < call, "{words:?}");
    assert!(!rejected.starts_with(&called));
}
