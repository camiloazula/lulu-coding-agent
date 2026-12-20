//! What the trace says of one node beyond its card: the caption, the facts
//! over a step, a request's and a turn's facts, where the time went, and
//! what a search finds (`docs/design/app.md` §16, "Reading a node" and "The
//! caption").

use chrono::FixedOffset;

use super::support::{
    ask_bash, end_ok, request_end, request_start, start_bash, start_read, text_delta, thinking,
    Held,
};
use crate::turn::trace::{
    CallRef, Caption, Fact, FactReader, FactTone, NodeKind, NodeStatus, Share, StepRef, TraceNode,
    TraceTurn, Track, CAPTION_FACTS,
};
use crate::AgentEvent;

fn utc() -> FixedOffset {
    FixedOffset::east_opt(0).unwrap()
}

fn idle() -> AgentEvent {
    AgentEvent::TurnIdle
}

fn totals(input: u32, output: u32) -> AgentEvent {
    AgentEvent::Done {
        input_tokens: input,
        output_tokens: output,
    }
}

fn find(turn: &TraceTurn, pick: impl Fn(&TraceNode) -> bool) -> &TraceNode {
    turn.nodes.iter().find(|node| pick(node)).expect("the node")
}

fn request(turn: &TraceTurn, n: u32) -> &TraceNode {
    find(
        turn,
        |node| matches!(&node.kind, NodeKind::Request(facts) if facts.n == n),
    )
}

fn call<'a>(turn: &'a TraceTurn, call_id: &str) -> &'a TraceNode {
    find(
        turn,
        |node| matches!(&node.kind, NodeKind::Tool(facts) if facts.call.id == call_id),
    )
}

/// The facts as `name: value` pairs, to compare whole.
fn said(facts: &[Fact]) -> Vec<(&'static str, String)> {
    facts
        .iter()
        .map(|fact| (fact.name, fact.value.clone()))
        .collect()
}

/// A turn: a request that thought and called two reads and a run (asked
/// about, allowed after 3 s), then a request that answered.
fn held_turn() -> Held {
    let mut held = Held::new();
    held.begin(0, "find the card\nand fix it");
    held.on(10, &request_start(1));
    held.on(20, &thinking("Where is it?"));
    held.on(1_220, &request_end(1, 12_400, 96, 9_000, 420));
    held.on(1_300, &start_read("a", "src/a.rs"));
    held.on(1_300, &start_read("b", "src/b.rs"));
    held.on(1_300, &start_bash("c"));
    held.on(1_310, &ask_bash("c"));
    held.on(
        1_400,
        &AgentEvent::ToolEnd {
            call_id: "a".to_string(),
            result: r#"{"code":"ok","data":{"lines":212}}"#.to_string(),
            held: None,
        },
    );
    held.on(1_500, &end_ok("b"));
    let at = held.at(4_310);
    held.transcript
        .answered_at("c", crate::ApprovalAnswer::AllowOnce, at);
    held.on(4_810, &end_ok("c"));
    held.on(4_900, &request_start(2));
    held.on(5_000, &text_delta("It is in a.rs.\nLine 41 says so."));
    held.on(5_900, &request_end(2, 13_100, 148, 0, 300));
    held.on(5_950, &totals(25_500, 244));
    held.on(6_000, &idle());
    held
}

/// A request's caption: its took, tokens in and out, cache read and
/// thought; a call's: its status, took, result and what it waited on you;
/// your message's: when it was sent; the end's: the turn's time and
/// tokens. Never a payload, never more than four facts.
#[test]
fn a_caption_says_the_facts_that_tell_whether_to_open_it() {
    let held = held_turn();
    let trace = held.trace(7_000);
    let turn = &trace.turns[0];

    let first = Caption::of(turn, request(turn, 1), utc());
    assert_eq!(first.word, "Model");
    assert_eq!(first.title, "Called 3 tools");
    assert_eq!(
        said(&first.facts),
        [
            ("Took", "1.2s".to_string()),
            ("Tokens", "12k → 96".to_string()),
            ("Cache read", "72%".to_string()),
            ("Thought", "1.2s".to_string()),
        ]
    );
    let second = Caption::of(turn, request(turn, 2), utc());
    assert_eq!(second.title, "It is in a.rs.");
    assert_eq!(second.facts[2].value, "0%");

    let run: Caption = Caption::of(turn, call(turn, "c"), utc());
    assert_eq!(run.word, "Run");
    assert_eq!(
        said(&run.facts),
        [
            ("Status", "Done".to_string()),
            ("Took", "500ms".to_string()),
            ("Waited on you", "3s, allowed".to_string()),
        ]
    );
    assert_eq!(run.facts[2].tone, FactTone::Warn);
    // A read says its size; it never waited.
    let read = Caption::of(turn, call(turn, "a"), utc());
    let names: Vec<&str> = read.facts.iter().map(|fact| fact.name).collect();
    assert_eq!(names, ["Status", "Took", "Result"], "{:?}", read.facts);
    assert_eq!(read.facts[2].value, "212 lines");

    let you = Caption::of(
        turn,
        find(turn, |node| matches!(node.kind, NodeKind::You)),
        utc(),
    );
    assert_eq!(you.title, "find the card");
    assert_eq!(said(&you.facts), [("Sent", "15:44:49".to_string())]);
    let end = Caption::of(
        turn,
        find(turn, |node| matches!(node.kind, NodeKind::End(_))),
        utc(),
    );
    assert_eq!(
        said(&end.facts),
        [
            ("Took", "6s".to_string()),
            ("Tokens", "25k → 244".to_string()),
        ]
    );
    for node in &turn.nodes {
        assert!(Caption::of(turn, node, utc()).facts.len() <= CAPTION_FACTS);
    }
    let block = Caption::of_turn(turn);
    assert_eq!(block.word, "Turn 1");
    assert_eq!(block.title, "find the card");
    assert_eq!(
        said(&block.facts),
        [
            ("Status", "Done".to_string()),
            ("Took", "6s".to_string()),
            ("Tokens", "25k → 244".to_string()),
        ]
    );
}

/// The wall clock is read at the offset given: the same moment an hour on.
#[test]
fn started_is_the_wall_clock_at_the_offset() {
    let held = held_turn();
    let trace = held.trace(7_000);
    let turn = &trace.turns[0];
    let run = call(turn, "c");
    let started = |offset: FixedOffset| {
        FactReader::at(turn, offset)
            .node(run)
            .into_iter()
            .find(|fact| fact.name == "Started")
            .unwrap()
            .value
    };
    assert_eq!(
        started(utc()),
        "15:44:53",
        "it ran from the answer, 4.3s in"
    );
    assert_eq!(started(FixedOffset::east_opt(3_600).unwrap()), "16:44:53");
}

/// The facts over a step: its status, start, time, wait and answer, the
/// request it belongs to and its result; a thought's are its own.
#[test]
fn a_steps_facts_say_where_it_stands_in_its_turn() {
    let held = held_turn();
    let trace = held.trace(7_000);
    let turn = &trace.turns[0];
    let run = turn
        .node_of_step(&StepRef::Call(CallRef::new(0, "c")))
        .expect("the run, not its wait");
    assert!(matches!(run.kind, NodeKind::Tool(_)));
    let facts = FactReader::at(turn, utc()).node(run);
    assert_eq!(
        said(&facts),
        [
            ("Status", "Done".to_string()),
            ("Started", "15:44:53".to_string()),
            ("Took", "500ms".to_string()),
            ("Waited on you", "3s, allowed".to_string()),
            ("Request", "Request 1".to_string()),
        ]
    );
    let read = FactReader::at(turn, utc()).node(call(turn, "a"));
    assert_eq!(read.last().map(|fact| fact.name), Some("Result"));
    let thought = find(turn, |node| matches!(node.kind, NodeKind::Thinking));
    let step = thought.step.clone().expect("a thought is a step");
    assert_eq!(
        turn.node_of_step(&step).map(|node| node.id),
        Some(thought.id)
    );
    assert_eq!(
        said(&FactReader::at(turn, utc()).node(thought))[..2],
        [
            ("Status", "Done".to_string()),
            ("Started", "15:44:49".to_string()),
        ]
    );
    // A wait's facts say what it held.
    let wait = find(turn, |node| matches!(node.kind, NodeKind::Waiting { .. }));
    assert!(said(&FactReader::at(turn, utc()).node(wait))
        .contains(&("Waited on you", "3s, allowed".to_string())));
}

/// A request's own facts: its model, how it ended, when, how long, its
/// tokens, its cache read, first token, thought and stop reason; what the
/// server did not report says so.
#[test]
fn a_requests_facts_say_how_its_stream_went() {
    let mut held = held_turn();
    let trace = held.trace(7_000);
    let turn = &trace.turns[0];
    assert_eq!(
        said(&FactReader::at(turn, utc()).request(request(turn, 1))),
        [
            ("Model", "nemotron".to_string()),
            ("Status", "Answered".to_string()),
            ("Started", "15:44:49".to_string()),
            ("Took", "1.2s".to_string()),
            ("Tokens in", "12k".to_string()),
            ("Tokens out", "96".to_string()),
            ("Cache read", "72%".to_string()),
            ("First token", "420ms".to_string()),
            ("Thought", "1.2s".to_string()),
            ("Stopped on", "End of reply".to_string()),
        ]
    );
    // A request that runs, then one ended with nothing reported.
    held.begin(8_000, "again");
    held.on(8_010, &request_start(1));
    let trace = held.trace(9_010);
    let turn = &trace.turns[1];
    let facts = FactReader::at(turn, utc()).request(request(turn, 1));
    assert_eq!(facts[1].value, "Running");
    assert_eq!(facts[3].value, "1s so far");
    assert!(facts.iter().all(|fact| fact.name != "Stopped on"));
    held.on(
        9_100,
        &AgentEvent::RequestEnd {
            n: 1,
            ending: crate::RequestEnding::Failed,
            cache_reported: false,
            usage_reported: false,
            usage: model::Usage::default(),
            first_token_ms: None,
            stop: None,
            broke: None,
            watch: None,
        },
    );
    let trace = held.trace(9_200);
    let turn = &trace.turns[1];
    let facts = FactReader::at(turn, utc()).request(request(turn, 1));
    assert_eq!(facts[1].value, "Failed");
    assert_eq!(facts[1].tone, FactTone::Err);
    for name in ["Tokens", "Cache read", "First token", "Stopped on"] {
        let fact = facts.iter().find(|fact| fact.name == name).expect(name);
        assert_eq!(
            (fact.value.as_str(), fact.tone),
            ("not reported", FactTone::Quiet),
            "{name}"
        );
    }
}

/// The turn's facts and where its time went: the model, the tools (side by
/// side counted once) and waiting on you, each a time and a share.
#[test]
fn a_turns_facts_say_where_the_time_went() {
    let held = held_turn();
    let trace = held.trace(7_000);
    let turn = &trace.turns[0];
    assert_eq!(
        said(&FactReader::at(turn, utc()).turn()),
        [
            ("Status", "Done".to_string()),
            ("Started", "15:44:49".to_string()),
            ("Took", "6s".to_string()),
            ("Tokens in", "25k".to_string()),
            ("Tokens out", "244".to_string()),
            ("Requests", "2".to_string()),
            ("Calls", "3".to_string()),
        ]
    );
    let end = find(turn, |node| matches!(node.kind, NodeKind::End(_)));
    assert_eq!(
        FactReader::at(turn, utc()).node(end),
        FactReader::at(turn, utc()).turn()
    );
    let shares = Share::all(turn);
    let of = |track: Track| *shares.iter().find(|share| share.track == track).unwrap();
    // The model: 10 to 1,220 and 4,900 to 5,900.
    assert_eq!(of(Track::Model).ms, 2_210);
    assert_eq!(of(Track::Model).percent, 36);
    // The reads (1,300 to 1,500, side by side) and the run (4,310 to 4,810).
    assert_eq!(of(Track::Tools).ms, 700);
    assert_eq!(of(Track::Waiting).ms, 3_000);
    assert_eq!(of(Track::Waiting).name(), "Waiting on you");
    assert_eq!(of(Track::Waiting).words(), "50% · 3s");
}

/// A search finds nodes by their type or title, ignoring case, in reading
/// order, each as the node it is drawn as: a thought as the request it
/// rides in.
#[test]
fn a_search_finds_nodes_as_they_are_drawn() {
    let held = held_turn();
    let trace = held.trace(7_000);
    let turn = &trace.turns[0];
    let reads = turn.find("READ");
    assert_eq!(reads, [call(turn, "a").id, call(turn, "b").id]);
    let thought = find(turn, |node| matches!(node.kind, NodeKind::Thinking));
    assert_eq!(
        turn.find("where is"),
        [thought.inside.expect("it rides in its request")],
        "the request it rides in"
    );
    assert_eq!(turn.find("run"), [call(turn, "c").id]);
    assert!(turn.find("  ").is_empty());
    assert!(turn.find("nothing like it").is_empty());
}

/// A request's text whole, and the message and the answer of a turn.
#[test]
fn a_requests_text_is_read_whole() {
    let held = held_turn();
    assert_eq!(held.transcript.request_text(0, 1), None, "it wrote nothing");
    assert_eq!(
        held.transcript.request_text(0, 2).as_deref(),
        Some("It is in a.rs.\nLine 41 says so.")
    );
    assert_eq!(
        held.transcript.message_of(0).as_deref(),
        Some("find the card\nand fix it")
    );
    assert_eq!(
        held.transcript.answer_of(0).as_deref(),
        Some("It is in a.rs.\nLine 41 says so.")
    );
    assert_eq!(held.transcript.request_text(3, 1), None, "no such turn");
}

#[test]
fn a_status_says_itself_as_a_fact() {
    assert_eq!(NodeStatus::Waiting.fact(), "Waiting on you");
    assert_eq!(NodeStatus::Denied.fact(), "Denied");
    assert_eq!(
        crate::present::time_of_day(
            super::support::wall(),
            FixedOffset::west_opt(5 * 3_600).unwrap()
        ),
        "10:44:49"
    );
}

/// A request that runs says how long so far and its thought, and nothing
/// of what its end brings (tokens, cache read, first token, stop reason),
/// which may still come: no `not reported` while it runs.
#[test]
fn a_running_request_says_nothing_its_end_brings() {
    let mut held = Held::new();
    held.begin(0, "think");
    held.on(10, &request_start(1));
    held.on(20, &thinking("Hm."));
    let trace = held.trace(1_010);
    let turn = &trace.turns[0];
    let running = request(turn, 1);
    let names: Vec<&str> = FactReader::at(turn, utc())
        .request(running)
        .iter()
        .map(|fact| fact.name)
        .collect();
    assert_eq!(names, ["Model", "Status", "Started", "Took", "Thought"]);
    let caption = Caption::of(turn, running, utc());
    assert_eq!(
        said(&caption.facts),
        [
            ("Took", "1s so far".to_string()),
            ("Thought", "990ms".to_string()),
        ]
    );
}

/// A saved turn kept your message and the answer, not their times: its
/// times say so rather than the moment it was replayed.
#[test]
fn a_saved_turn_says_its_times_are_not_kept() {
    let mut held = Held::new();
    held.transcript
        .replay_saved("what is it?".to_string(), "A reducer.".to_string());
    let trace = held.trace(5_000);
    let turn = &trace.turns[0];
    assert!(turn.saved);
    let you = find(turn, |node| matches!(node.kind, NodeKind::You));
    let sent = &Caption::of(turn, you, utc()).facts[0];
    assert_eq!((sent.name, sent.value.as_str()), ("Sent", "not kept"));
    assert_eq!(sent.tone, FactTone::Quiet);
    assert_eq!(FactReader::at(turn, utc()).node(you)[0].value, "not kept");
    let facts = FactReader::at(turn, utc()).turn();
    assert!(facts.contains(&Fact {
        name: "Started",
        value: "not kept".to_string(),
        tone: FactTone::Quiet,
        items: Vec::new(),
    }));
    assert!(facts.contains(&Fact {
        name: "Took",
        value: "not kept".to_string(),
        tone: FactTone::Plain,
        items: Vec::new(),
    }));
    assert!(Share::all(turn).is_empty(), "no times, no shares");
}

/// A question on `c1` that names a rule an allow for this session would
/// cover, and the gate's findings, answered with `answer` at 3,000.
fn asked_and_answered(
    answer: crate::ApprovalAnswer,
    rule: Option<&str>,
    findings: Vec<model::RiskFinding>,
) -> Held {
    let mut held = Held::new();
    held.begin(0, "clean up");
    held.on(10, &request_start(1));
    held.on(500, &request_end(1, 900, 60, 0, 120));
    held.on(1_000, &start_bash("c1"));
    let AgentEvent::ApprovalRequest {
        approval_id,
        call_id,
        tool_name,
        args,
        label,
        ..
    } = ask_bash("c1")
    else {
        unreachable!()
    };
    held.on(
        1_000,
        &AgentEvent::ApprovalRequest {
            approval_id,
            call_id,
            tool_name,
            args,
            label,
            session_rule: rule.map(str::to_string),
            findings,
        },
    );
    let at = held.at(3_000);
    held.transcript.answered_at("c1", answer, at);
    if answer != crate::ApprovalAnswer::Deny {
        held.on(3_100, &end_ok("c1"));
    }
    held
}

fn finding(reason: &str, target: Option<&str>) -> model::RiskFinding {
    model::RiskFinding {
        rule: "delete".to_string(),
        reason: reason.to_string(),
        target: target.map(str::to_string),
        instead: None,
    }
}

/// How far an allow reached is said on the wait and on its call: once, for
/// this session with the rule it covers, or denied; a question with no rule
/// allowed for the session still says it was for the session.
#[test]
fn a_wait_says_how_far_its_allow_reached() {
    use crate::ApprovalAnswer::{AllowForSession, AllowOnce, Deny};
    for (answer, rule, waited, from_then_on) in [
        (AllowOnce, Some("cargo test"), "2s, allowed", None),
        (
            AllowForSession,
            Some("cargo test"),
            "2s, allowed for this session",
            Some("cargo test"),
        ),
        (AllowForSession, None, "2s, allowed for this session", None),
        (Deny, Some("cargo test"), "2s, denied", None),
    ] {
        let held = asked_and_answered(answer, rule, Vec::new());
        let trace = held.trace(4_000);
        let turn = &trace.turns[0];
        let wait = find(turn, |node| matches!(node.kind, NodeKind::Waiting { .. }));
        for node in [wait, call(turn, "c1")] {
            let facts = said(&FactReader::at(turn, utc()).node(node));
            assert!(
                facts.contains(&("Waited on you", waited.to_string())),
                "{answer:?}: {facts:?}"
            );
            let reach = facts
                .iter()
                .find(|(name, _)| *name == "Allowed from then on")
                .map(|(_, value)| value.as_str());
            assert_eq!(reach, from_then_on, "{answer:?}");
        }
    }
}

/// What made the gate ask is kept on the wait and said, a fact a reason in
/// `warn`, on the wait's caption and on its call's facts.
#[test]
fn a_wait_says_what_made_the_gate_ask() {
    let held = asked_and_answered(
        crate::ApprovalAnswer::AllowOnce,
        None,
        vec![
            finding("deletes your home directory", Some("~")),
            finding("runs as root", None),
        ],
    );
    let trace = held.trace(4_000);
    let turn = &trace.turns[0];
    let wait = find(turn, |node| matches!(node.kind, NodeKind::Waiting { .. }));
    let risks = |facts: Vec<Fact>| -> Vec<(String, FactTone)> {
        facts
            .into_iter()
            .filter(|fact| fact.name == "Risk")
            .map(|fact| (fact.value, fact.tone))
            .collect()
    };
    let expected = [
        (
            "deletes your home directory · ~".to_string(),
            FactTone::Warn,
        ),
        ("runs as root".to_string(), FactTone::Warn),
    ];
    assert_eq!(risks(FactReader::at(turn, utc()).node(wait)), expected);
    assert_eq!(
        risks(FactReader::at(turn, utc()).node(call(turn, "c1"))),
        expected
    );
    let caption = Caption::of(turn, wait, utc());
    assert_eq!(
        risks(caption.facts).first(),
        expected.first(),
        "the first reason fits the caption"
    );
}

/// A change of many tools names them by their server and counts them; its
/// fact is a list a row a tool, counted, which is all a caption says. A
/// short list stays on its line.
#[test]
fn a_long_list_is_counted_and_kept_whole() {
    use crate::turn::trace::{group_label, list_groups, Change, ToolChange};
    let names: Vec<String> = ["click", "fill", "hover", "drag"]
        .iter()
        .map(|tool| format!("mcp__lulu-chrome__chrome_{tool}"))
        .collect();
    let change = Change::Tools {
        how: ToolChange::Added,
        names: names.clone(),
    };
    assert_eq!(change.title(), "lulu-chrome · 4 tools");
    let added = &change.facts(false)[0];
    assert_eq!((added.name, added.value.as_str()), ("Added", "4 tools"));
    assert_eq!(added.items, names);

    let one = Change::Tools {
        how: ToolChange::Removed,
        names: vec!["web_search".to_string()],
    };
    assert_eq!(one.title(), "web_search");
    let removed = &one.facts(false)[0];
    assert_eq!(removed.value, "web_search");
    assert!(removed.items.is_empty(), "a short list stays on its line");

    let mixed = Change::Tools {
        how: ToolChange::Added,
        names: vec![
            "read".to_string(),
            names[0].clone(),
            "edit".to_string(),
            "bash".to_string(),
        ],
    };
    assert_eq!(mixed.title(), "4 tools", "no one server");

    let groups = list_groups(&mixed_names());
    assert_eq!(groups.len(), 2);
    assert_eq!(groups[0].prefix, "");
    assert_eq!(groups[0].rests, ["read", "edit"]);
    assert_eq!(groups[1].prefix, "mcp__lulu-playwright__browser__");
    assert_eq!(
        groups[1].label().as_deref(),
        Some("lulu-playwright · browser")
    );
    assert_eq!(group_label(""), None);
}

fn mixed_names() -> Vec<String> {
    [
        "read",
        "mcp__lulu-playwright__browser__click",
        "edit",
        "mcp__lulu-playwright__browser__type",
    ]
    .iter()
    .map(ToString::to_string)
    .collect()
}
