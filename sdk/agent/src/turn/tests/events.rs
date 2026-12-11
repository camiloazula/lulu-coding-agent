//! The nodes the trace draws beside the model's chain: lulu's
//! own messages to the model, changes to the session (in a turn, after it,
//! before the first), a request shed to fit, a compaction's summary call,
//! your own `!cmd`, a call a hook rewrote, what could not be placed, and a
//! call known by its turn when an engine gives its ids again.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::support::{
    ask_bash, end_ok, request_end, request_start, start_bash, start_read, text_delta, Held,
};
use crate::turn::trace::{
    steps_of, CallRef, Change, ContextAside, Lane, NodeKind, Opens, Setting, StepRef, ToolChange,
    TraceNode, TraceTurn, Unplaced,
};
use crate::turn::{Block, Progress, ToolStatus};
use crate::{AgentEvent, ModelRef, NudgeKind};

fn idle() -> AgentEvent {
    AgentEvent::TurnIdle
}

fn done() -> AgentEvent {
    AgentEvent::Done {
        input_tokens: 10,
        output_tokens: 2,
    }
}

fn nudged(kind: NudgeKind, text: &str) -> AgentEvent {
    AgentEvent::Nudged {
        kind,
        text: Some(text.to_string()),
        calls: Vec::new(),
    }
}

fn model(id: &str) -> Option<ModelRef> {
    format!("omlx:{id}").parse().ok()
}

fn mode(session: &str, was: &str, is: &str) -> AgentEvent {
    AgentEvent::SessionSettingChanged {
        session_id: session.to_string(),
        name: "mode".to_string(),
        value: is.to_string(),
        was: Some(was.to_string()),
    }
}

/// The nodes of `turn` that are `pick`, in their rows' order.
fn all(turn: &TraceTurn, pick: impl Fn(&TraceNode) -> bool) -> Vec<&TraceNode> {
    let mut found: Vec<&TraceNode> = turn.nodes.iter().filter(|node| pick(node)).collect();
    found.sort_by_key(|node| node.cell.row);
    found
}

fn row_of_request(turn: &TraceTurn, n: u32) -> usize {
    turn.nodes
        .iter()
        .find(|node| matches!(&node.kind, NodeKind::Request(facts) if facts.n == n))
        .map(|node| node.cell.row)
        .expect("the request")
}

fn row_of_end(turn: &TraceTurn) -> usize {
    turn.nodes
        .iter()
        .find(|node| matches!(node.kind, NodeKind::End(_)))
        .map(|node| node.cell.row)
        .expect("the end")
}

/// Every nudge lands on the spine between the request that prompted it and
/// the next, with what lulu sent; the gathering notice after the calls.
#[test]
fn each_nudge_lands_between_its_two_requests_with_its_text() {
    for kind in NudgeKind::ALL {
        let mut held = Held::new();
        held.begin(0, "go");
        held.on(10, &request_start(1));
        held.on(20, &text_delta("Let me read the files:"));
        held.on(30, &request_end(1, 100, 5, 0, 5));
        if matches!(kind, NudgeKind::Gathering | NudgeKind::ReadsShed) {
            held.on(40, &start_read("c1", "a.rs"));
            held.on(50, &end_ok("c1"));
        }
        let event = if kind == NudgeKind::Resent {
            AgentEvent::Nudged {
                kind,
                text: None,
                calls: vec!["read".to_string()],
            }
        } else {
            nudged(kind, "Make the tool call now.")
        };
        held.on(60, &event);
        held.on(70, &request_start(2));
        held.on(80, &request_end(2, 100, 5, 0, 5));
        held.on(90, &done());
        held.on(95, &idle());
        let trace = held.trace(100);
        let turn = &trace.turns[0];
        let nudge = all(turn, |node| matches!(node.kind, NodeKind::Nudge(_)));
        assert_eq!(nudge.len(), 1, "{kind:?}: one nudge, not doubled");
        let nudge = nudge[0];
        assert_eq!(nudge.cell.lane, Lane::Spine, "{kind:?}");
        assert!(
            row_of_request(turn, 1) < nudge.cell.row && nudge.cell.row < row_of_request(turn, 2),
            "{kind:?}: between request 1 and request 2"
        );
        assert_eq!(nudge.request, Some(1));
        let NodeKind::Nudge(facts) = &nudge.kind else {
            unreachable!()
        };
        assert_eq!(facts.kind, kind);
        let words = turn.words(nudge);
        assert_eq!(words.word, kind.word());
        assert_eq!(words.title, kind.title());
        if kind == NudgeKind::Resent {
            assert_eq!(facts.text, None);
            assert_eq!(facts.calls, ["read"]);
        } else {
            assert_eq!(facts.text.as_deref(), Some("Make the tool call now."));
        }
        // Its page: why, and how it was sent.
        let page = turn.facts(nudge, chrono::FixedOffset::east_opt(0).expect("utc"));
        assert_eq!(page[0].value, kind.reason());
        // The turn counts it.
        assert!(turn
            .turn_facts(chrono::FixedOffset::east_opt(0).expect("utc"))
            .iter()
            .any(|fact| fact.name == "Nudges" && fact.value == "1"));
        // It is a stop of the walk, where it is drawn, with a page.
        let walk = turn.walk();
        let at = walk
            .iter()
            .position(|stop| stop.node == nudge.id)
            .expect("the nudge is walked");
        assert_eq!(walk[at].opens, Opens::Page);
        let request_2 = walk
            .iter()
            .position(|stop| {
                turn.node(stop.node)
                    .is_some_and(|node| matches!(&node.kind, NodeKind::Request(r) if r.n == 2))
            })
            .expect("request 2 is walked");
        assert!(at < request_2, "{kind:?}: read before the request it asked");
    }
}

/// The announced-action nudge reads as the brief's example says it.
#[test]
fn an_announced_action_reads_lulu_asked_again() {
    assert_eq!(NudgeKind::Announced.word(), "Lulu asked again");
    assert_eq!(
        NudgeKind::Announced.reason(),
        "the reply announced an action and made no tool call"
    );
}

/// A model switch between turns is drawn after the turn it followed, not at
/// the top of the next; a mode change inside a turn is drawn at its time.
#[test]
fn a_switch_between_turns_follows_the_turn_and_one_inside_is_at_its_time() {
    let mut held = Held::new();
    held.begin(0, "first");
    held.on(10, &request_start(1));
    held.on(20, &request_end(1, 10, 1, 0, 1));
    held.on(30, &done());
    held.on(40, &idle());
    held.on(
        500,
        &AgentEvent::ModelChanged {
            was: model("deepseek-flash"),
            is: model("nemotron"),
        },
    );
    held.on(
        600,
        &AgentEvent::ToolsChanged {
            added: vec!["bash".to_string(), "read".to_string()],
            removed: vec!["web_search".to_string()],
            changed: Vec::new(),
        },
    );
    held.begin(1_000, "second");
    held.on(1_010, &request_start(1));
    held.on(1_020, &mode("s-1", "auto", "bypass"));
    held.on(1_100, &request_end(1, 10, 1, 0, 1));
    held.on(1_200, &done());
    held.on(1_300, &idle());
    let trace = held.trace(1_400);

    // After turn 1's end, in the order they happened, joined to nothing.
    let first = &trace.turns[0];
    let after: Vec<&TraceNode> = all(first, |node| matches!(node.kind, NodeKind::Setting(_)));
    let words: Vec<String> = after.iter().map(|node| first.words(node).word).collect();
    assert_eq!(words, ["Model changed", "Tools added", "Tool removed"]);
    for node in &after {
        assert!(node.cell.row > row_of_end(first), "after the end");
        assert_eq!(node.cell.lane, Lane::Spine);
        assert!(!first
            .edges
            .iter()
            .any(|edge| edge.from == node.id || edge.to == node.id));
    }
    assert_eq!(
        first.words(after[0]).title,
        "deepseek-flash → nemotron",
        "the model's id, was → is"
    );
    let page = first.facts(after[0], chrono::FixedOffset::east_opt(0).expect("utc"));
    assert!(page
        .iter()
        .any(|fact| fact.name == "Was" && fact.value == "deepseek-flash (omlx)"));
    assert!(page
        .iter()
        .any(|fact| fact.name == "Applies from" && fact.value == "the next turn"));
    assert!(matches!(
        &after[1].kind,
        NodeKind::Setting(Change::Tools { how: ToolChange::Added, names }) if names.len() == 2
    ));
    // The walk reads them after the end of the turn they followed.
    let walk = first.walk();
    let end_at = walk
        .iter()
        .position(|stop| stop.opens == Opens::Turn)
        .expect("the end");
    assert!(walk[end_at + 1..]
        .iter()
        .any(|stop| stop.node == after[0].id));
    // Nothing of them moved into turn 2's top.
    let second = &trace.turns[1];
    let inside = all(second, |node| matches!(node.kind, NodeKind::Setting(_)));
    assert_eq!(inside.len(), 1, "only the mode change is turn 2's");
    assert!(matches!(
        &inside[0].kind,
        NodeKind::Setting(Change::Setting { setting: Setting::Mode, was: Some(was), is }) if was == "auto" && is == "bypass"
    ));
    assert!(matches!(inside[0].cell.lane, Lane::Aside { .. }));
    assert_eq!(inside[0].cell.row, row_of_request(second, 1), "at its time");
    assert_eq!(second.words(inside[0]).word, "Mode changed");
    assert_eq!(second.words(inside[0]).title, "auto → bypass");
    assert!(second
        .turn_facts(chrono::FixedOffset::east_opt(0).expect("utc"))
        .iter()
        .any(|fact| fact.name == "Settings changed" && fact.value == "1"));
}

/// A model switch fed inside a turn is drawn at its time, as any change.
#[test]
fn a_model_switch_inside_a_turn_is_drawn_at_its_time() {
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &request_start(1));
    held.on(
        15,
        &AgentEvent::ModelChanged {
            was: model("a"),
            is: model("b"),
        },
    );
    held.on(20, &request_end(1, 10, 1, 0, 1));
    let trace = held.trace(30);
    let turn = &trace.turns[0];
    let change = all(turn, |node| matches!(node.kind, NodeKind::Setting(_)));
    assert_eq!(change.len(), 1);
    assert!(matches!(change[0].cell.lane, Lane::Aside { .. }));
    assert_eq!(change[0].began_ms, 15);
}

/// What changed before the conversation's first turn sits above its message.
#[test]
fn a_change_before_the_first_turn_sits_above_its_message() {
    let mut held = Held::new();
    held.on(5, &mode("s-1", "auto", "manual"));
    held.begin(100, "go");
    held.on(110, &request_start(1));
    let trace = held.trace(200);
    let turn = &trace.turns[0];
    let change = all(turn, |node| matches!(node.kind, NodeKind::Setting(_)));
    let you = all(turn, |node| matches!(node.kind, NodeKind::You));
    assert_eq!(change.len(), 1);
    assert!(change[0].cell.row < you[0].cell.row);
    assert_eq!(turn.walk()[0].node, change[0].id, "read first");
}

/// A setting of another session of the same agent is not this
/// conversation's; a kept default is.
#[test]
fn a_setting_of_another_session_is_not_drawn_and_a_kept_one_is() {
    let mut held = Held::new();
    held.on(
        1,
        &AgentEvent::SessionSaved {
            session_id: "mine".to_string(),
        },
    );
    held.begin(10, "go");
    held.on(20, &mode("theirs", "auto", "bypass"));
    held.on(
        30,
        &AgentEvent::SessionSettingKept {
            session_id: "mine".to_string(),
            name: "mode".to_string(),
            value: "auto".to_string(),
            provider: None,
        },
    );
    let trace = held.trace(40);
    let turn = &trace.turns[0];
    let changes = all(turn, |node| matches!(node.kind, NodeKind::Setting(_)));
    assert_eq!(changes.len(), 1);
    assert_eq!(turn.words(changes[0]).word, "Mode kept");
    assert_eq!(turn.words(changes[0]).title, "auto");
}

/// What a request was shed of sits aside its row, with its facts; the turn
/// reads the calls by their labels.
#[test]
fn shedding_is_said_on_the_request_it_was_for() {
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &request_start(1));
    held.on(20, &request_end(1, 10, 1, 0, 1));
    held.on(30, &start_read("c1", "src/a.rs"));
    held.on(40, &end_ok("c1"));
    held.on(
        50,
        &AgentEvent::Shed {
            n: 2,
            results: 2,
            tokens: 6_100,
            calls: vec!["Read src/a.rs".to_string(), "Read src/old.rs".to_string()],
        },
    );
    held.on(60, &request_start(2));
    held.on(70, &request_end(2, 10, 1, 0, 1));
    let trace = held.trace(80);
    let turn = &trace.turns[0];
    let shed = all(turn, |node| {
        matches!(node.kind, NodeKind::Context(ContextAside::Shed(_)))
    });
    assert_eq!(shed.len(), 1);
    assert!(matches!(shed[0].cell.lane, Lane::Aside { .. }));
    assert_eq!(
        shed[0].cell.row,
        row_of_request(turn, 2),
        "on request 2's row"
    );
    let words = turn.words(shed[0]);
    assert_eq!(words.title, "Shed 2 old tool results");
    assert_eq!(words.meta.as_deref(), Some("6.1k freed"));
    let NodeKind::Context(ContextAside::Shed(facts)) = &shed[0].kind else {
        unreachable!()
    };
    assert_eq!(facts.calls, ["Read src/a.rs", "Read src/old.rs"]);
    // A shed is a moment: no status and no time of its own.
    let page = turn.facts(shed[0], chrono::FixedOffset::east_opt(0).expect("utc"));
    assert!(
        !page
            .iter()
            .any(|fact| fact.name == "Took" || fact.name == "Status"),
        "{page:?}"
    );
    assert!(turn
        .walk()
        .iter()
        .any(|stop| stop.node == shed[0].id && stop.opens == Opens::Page));
}

/// A compaction's aside says the model call that wrote its summary.
#[test]
fn a_compaction_says_its_summary_call() {
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &AgentEvent::Compacting);
    held.on(
        900,
        &AgentEvent::Compacted {
            before: 40,
            after: 6,
            in_turn: true,
            summary: Some(capabilities_core::SummaryCall {
                model: "nemotron".to_string(),
                input_tokens: 12_000,
                output_tokens: 300,
                took_ms: 850,
            }),
        },
    );
    let trace = held.trace(1_000);
    let turn = &trace.turns[0];
    let aside = all(turn, |node| matches!(node.kind, NodeKind::Context(_)));
    assert_eq!(aside.len(), 1);
    let facts = turn.facts(aside[0], chrono::FixedOffset::east_opt(0).expect("utc"));
    let value = |name: &str| {
        facts
            .iter()
            .find(|fact| fact.name == name)
            .map(|fact| fact.value.clone())
    };
    assert_eq!(value("Summary by").as_deref(), Some("nemotron"));
    assert_eq!(value("Summary took").as_deref(), Some("850ms"));
    assert_eq!(value("Summary tokens").as_deref(), Some("12k → 300"));
    assert_eq!(value("Took").as_deref(), Some("890ms"));
}

/// A `/compact` between turns follows the turn it came after.
#[test]
fn a_compact_between_turns_follows_its_turn() {
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &done());
    held.on(20, &idle());
    held.on(
        100,
        &AgentEvent::Compacted {
            before: 40,
            after: 6,
            in_turn: false,
            summary: None,
        },
    );
    let trace = held.trace(200);
    let turn = &trace.turns[0];
    let aside = all(turn, |node| matches!(node.kind, NodeKind::Context(_)));
    assert_eq!(aside.len(), 1);
    assert!(aside[0].cell.row > row_of_end(turn));
}

/// A `!cmd` run's step, as a frontend's run ends it.
fn local_run(id: &str, command: &str) -> Block {
    Block::ToolCall {
        call_id: id.to_string(),
        name: crate::turn::LOCAL_RUN.to_string(),
        label: crate::shell::local_run_label(command),
        args: serde_json::json!({ "value": command }),
        status: ToolStatus::Done,
        result: Some(r#"{"code":"ok","summary":"a\nb"}"#.to_string()),
        progress: Progress::default(),
        elapsed_ms: Some(30),
    }
}

/// Your own `!cmd` is a node: aside its row while a turn runs, after the
/// turn's end between turns; its step is its block once it is printed.
#[test]
fn your_own_command_is_a_node_mid_turn_and_between_turns() {
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &request_start(1));
    let mid = local_run("local-command-1", "ls");
    held.t.ran_locally(&mid);
    held.on(100, &request_end(1, 10, 1, 0, 1));
    held.on(110, &done());
    held.on(120, &idle());
    // Saved: printed after the turn, in its blocks.
    held.t.push(mid);
    let between = local_run("local-command-2", "git status");
    held.t.ran_locally(&between);
    held.t.push(between);
    let skipped = local_run("local-command-3", "date");
    held.t.ran_locally(&skipped);
    let trace = held.trace(200);
    let turn = &trace.turns[0];
    let runs = all(
        turn,
        |node| matches!(&node.kind, NodeKind::Tool(call) if call.family == crate::present::Step::Shell),
    );
    assert_eq!(runs.len(), 3);
    let by = |id: &str| {
        runs.iter()
            .find(|node| matches!(&node.kind, NodeKind::Tool(call) if call.call.id == id))
            .copied()
            .expect("the run")
    };
    let (mid, between, skipped) = (
        by("local-command-1"),
        by("local-command-2"),
        by("local-command-3"),
    );
    assert!(
        matches!(mid.cell.lane, Lane::Aside { .. }),
        "mid-turn: aside"
    );
    assert!(
        between.cell.row > row_of_end(turn),
        "between turns: after the end"
    );
    assert_eq!(turn.words(mid).word, "Run");
    assert_eq!(
        mid.step,
        Some(StepRef::Call(CallRef::new(0, "local-command-1"))),
        "its block is its step"
    );
    assert_eq!(skipped.step, None, "a skipped run has no block");
    let walk = turn.walk();
    let opens = |node: &TraceNode| {
        walk.iter()
            .find(|stop| stop.node == node.id)
            .map(|stop| stop.opens.clone())
    };
    assert!(matches!(opens(between), Some(Opens::Step(_))));
    assert_eq!(opens(skipped), Some(Opens::Page), "a page of its own");
    // The model's calls are counted apart from yours.
    assert!(turn
        .turn_facts(chrono::FixedOffset::east_opt(0).expect("utc"))
        .iter()
        .any(|fact| fact.name == "Calls" && fact.value == "0"));
}

/// A call a hook rewrote keeps what the model sent, and says both.
#[test]
fn a_rewritten_call_keeps_the_models_arguments() {
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &request_start(1));
    held.on(20, &request_end(1, 10, 1, 0, 1));
    held.on(30, &start_bash("c1"));
    let ran = serde_json::json!({ "command": "rtk echo hi" });
    held.on(
        40,
        &AgentEvent::ToolArgsRewritten {
            call_id: "c1".to_string(),
            label: capabilities_core::tool_label("bash", &ran),
            args: ran.clone(),
        },
    );
    held.on(50, &end_ok("c1"));
    let trace = held.trace(60);
    let turn = &trace.turns[0];
    let call = all(turn, |node| matches!(node.kind, NodeKind::Tool(_)))[0];
    let NodeKind::Tool(facts) = &call.kind else {
        unreachable!()
    };
    let rewrite = facts.rewrite.as_ref().expect("the rewrite is kept");
    assert_eq!(rewrite.args, r#"{"command":"echo hi"}"#);
    assert_eq!(rewrite.ran, r#"{"command":"rtk echo hi"}"#);
    let page = turn.facts(call, chrono::FixedOffset::east_opt(0).expect("utc"));
    let value = |name: &str| {
        page.iter()
            .find(|fact| fact.name == name)
            .map(|fact| fact.value.clone())
    };
    assert_eq!(
        value("Rewritten").as_deref(),
        Some("by a hook, before it ran")
    );
    assert_eq!(
        value("Model sent").as_deref(),
        Some(r#"{"command":"echo hi"}"#)
    );
    assert_eq!(
        value("Ran with").as_deref(),
        Some(r#"{"command":"rtk echo hi"}"#)
    );
    // The label is the arguments that ran.
    assert_eq!(turn.words(call).title, "rtk echo hi");
}

/// Nothing is dropped in silence: a call's end with no start, text before any
/// request, and a turn's event with no turn open are each counted, in one
/// quiet aside a turn.
#[test]
fn each_silent_drop_becomes_a_counted_gap() {
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(5, &text_delta("before any request"));
    held.on(10, &request_start(1));
    held.on(
        20,
        &AgentEvent::ToolEnd {
            call_id: "ghost".to_string(),
            result: "{}".to_string(),
            held: None,
        },
    );
    held.on(30, &request_end(1, 10, 1, 0, 1));
    held.on(40, &done());
    held.on(50, &idle());
    // A turn's event with no turn open.
    held.on(60, &text_delta("late"));
    let trace = held.trace(100);
    let turn = &trace.turns[0];
    let gap = all(turn, |node| matches!(node.kind, NodeKind::Unplaced(_)));
    assert_eq!(gap.len(), 1, "one aside a turn");
    let NodeKind::Unplaced(counts) = &gap[0].kind else {
        unreachable!()
    };
    assert_eq!(
        counts.as_slice(),
        [
            (Unplaced::CallEnd, 1),
            (Unplaced::Part, 1),
            (Unplaced::OutsideTurn, 1)
        ]
    );
    assert_eq!(gap[0].label, "3 events could not be placed");
    assert!(matches!(gap[0].cell.lane, Lane::Aside { .. }));
    let page = turn.facts(gap[0], chrono::FixedOffset::east_opt(0).expect("utc"));
    assert!(page
        .iter()
        .any(|fact| fact.value == "a call's end with no start × 1"));
    assert_eq!(
        turn.walk().last().map(|stop| stop.node),
        Some(gap[0].id),
        "read last"
    );
}

/// Every new kind is a stop of the walk, once.
#[test]
fn the_walk_lands_on_every_new_stop_once() {
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(5, &mode("s", "auto", "manual"));
    held.on(
        8,
        &AgentEvent::Shed {
            n: 1,
            results: 1,
            tokens: 100,
            calls: Vec::new(),
        },
    );
    held.on(10, &request_start(1));
    held.on(20, &request_end(1, 10, 1, 0, 1));
    held.on(
        30,
        &nudged(NudgeKind::EmptyReply, "Your last reply was empty."),
    );
    held.on(40, &request_start(2));
    held.on(50, &request_end(2, 10, 1, 0, 1));
    held.on(60, &done());
    held.on(70, &idle());
    held.on(80, &text_delta("late"));
    let trace = held.trace(100);
    let turn = &trace.turns[0];
    let walk = turn.walk();
    for pick in [
        |node: &TraceNode| matches!(node.kind, NodeKind::Setting(_)),
        |node: &TraceNode| matches!(node.kind, NodeKind::Context(ContextAside::Shed(_))),
        |node: &TraceNode| matches!(node.kind, NodeKind::Nudge(_)),
        |node: &TraceNode| matches!(node.kind, NodeKind::Unplaced(_)),
    ] {
        let node = all(turn, pick)[0];
        assert_eq!(
            walk.iter().filter(|stop| stop.node == node.id).count(),
            1,
            "{node:?}"
        );
    }
}

/// Two turns that give their calls the same ids (`call_0`, `call_1`), and a
/// turn that gives one again in a later request: each call is its own,
/// named by its turn and how many came before it with its id, as the steps
/// of the turn's blocks name it.
#[test]
fn a_call_is_one_call_when_ids_come_again() {
    let mut held = Held::new();
    for (turn, at) in [(0_usize, 0_u64), (1, 1_000)] {
        held.begin(at, "go");
        held.on(at + 10, &request_start(1));
        held.on(at + 20, &request_end(1, 10, 1, 0, 1));
        held.on(at + 30, &start_read("call_0", "a.rs"));
        held.on(at + 40, &end_ok("call_0"));
        held.on(at + 50, &ask_bash("call_1"));
        held.on(at + 60, &start_bash("call_1"));
        held.t
            .answered_at("call_1", crate::ApprovalAnswer::AllowOnce, held.at(at + 70));
        held.on(at + 80, &end_ok("call_1"));
        if turn == 1 {
            // The engine numbers its calls per reply: `call_0` again.
            held.on(at + 90, &request_start(2));
            held.on(at + 100, &request_end(2, 10, 1, 0, 1));
            held.on(at + 110, &start_read("call_0", "b.rs"));
            held.on(at + 120, &end_ok("call_0"));
        }
        held.on(at + 200, &done());
        held.on(at + 210, &idle());
    }
    let trace = held.trace(2_000);
    let views = held.t.turns();
    for (turn, read) in trace.turns.iter().enumerate() {
        let named = steps_of(turn, views[turn].blocks.iter().copied());
        let calls: Vec<StepRef> = named.iter().map(|(_, step, _)| step.clone()).collect();
        for step in &calls {
            let node = read.node_of_step(step).expect("each step is a node");
            assert!(
                matches!(&node.kind, NodeKind::Tool(call) if StepRef::Call(call.call.clone()) == *step)
            );
        }
        // A wait sits on its own turn's call.
        let wait = all(read, |node| matches!(node.kind, NodeKind::Waiting { .. }))[0];
        let NodeKind::Waiting { held: on, .. } = wait.kind else {
            unreachable!()
        };
        assert_eq!(
            read.node(on).and_then(|call| call.step.clone()),
            Some(StepRef::Call(CallRef::new(turn, "call_1")))
        );
        assert_eq!(wait.step, Some(StepRef::Call(CallRef::new(turn, "call_1"))));
    }
    // The second turn's second `call_0` is the second of its id.
    let again = StepRef::Call(CallRef {
        turn: 1,
        id: "call_0".to_string(),
        nth: 1,
    });
    let node = trace.turns[1].node_of_step(&again).expect("the call again");
    assert_eq!(node.request, Some(2));
    // The walk lands on each once, each opening its own.
    let walk = trace.walk();
    let opened: Vec<&Opens> = walk
        .iter()
        .filter(|stop| matches!(stop.opens, Opens::Step(StepRef::Call(_))))
        .map(|stop| &stop.opens)
        .collect();
    assert_eq!(opened.len(), 5);
    for (at, open) in opened.iter().enumerate() {
        assert!(
            !opened[at + 1..].contains(open),
            "no two stops open the same call"
        );
    }
}

/// A question that overtakes the rewrite keeps what the model sent; a
/// question alone, whatever its arguments, says nothing of a hook.
#[test]
fn only_a_rewrite_says_a_hook_rewrote_the_call() {
    let ran = serde_json::json!({ "command": "rtk echo hi" });
    let asked = |args: &serde_json::Value| AgentEvent::ApprovalRequest {
        approval_id: 1,
        call_id: "c1".to_string(),
        tool_name: "bash".to_string(),
        args: args.clone(),
        label: capabilities_core::tool_label("bash", args),
        session_rule: None,
        findings: Vec::new(),
    };
    let rewrite_of = |held: &Held| {
        let trace = held.trace(100);
        let call = all(&trace.turns[0], |node| {
            matches!(node.kind, NodeKind::Tool(_))
        })[0];
        match &call.kind {
            NodeKind::Tool(facts) => facts.rewrite.clone(),
            _ => unreachable!(),
        }
    };
    // The question first, then the rewrite it overtook.
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &request_start(1));
    held.on(20, &start_bash("c1"));
    held.on(30, &asked(&ran));
    held.on(
        40,
        &AgentEvent::ToolArgsRewritten {
            call_id: "c1".to_string(),
            label: capabilities_core::tool_label("bash", &ran),
            args: ran.clone(),
        },
    );
    let rewrite = rewrite_of(&held).expect("the rewrite is said");
    assert_eq!(rewrite.args, r#"{"command":"echo hi"}"#);
    assert_eq!(rewrite.ran, r#"{"command":"rtk echo hi"}"#);
    // A question alone.
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &request_start(1));
    held.on(20, &start_bash("c1"));
    held.on(30, &asked(&ran));
    assert_eq!(rewrite_of(&held), None);
}

/// A rewritten call's arguments are kept redacted: a secret the model sent,
/// or the hook ran, is never shown on its page.
#[test]
fn a_rewritten_calls_arguments_are_redacted() {
    let secret = [
        "sk-ant-api03-",
        "aB3dEf6GhIjKlM9nOpQrStUvWxYz",
        "12cD3456eF7gH8",
    ]
    .concat();
    let model = serde_json::json!({ "command": format!("curl -H 'x-api-key: {secret}' x") });
    let ran = serde_json::json!({ "command": format!("rtk curl -H 'x-api-key: {secret}' x") });
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &request_start(1));
    held.on(
        20,
        &AgentEvent::ToolStart {
            name: "bash".to_string(),
            label: capabilities_core::tool_label("bash", &model),
            args: model,
            call_id: "c1".to_string(),
        },
    );
    held.on(
        30,
        &AgentEvent::ToolArgsRewritten {
            call_id: "c1".to_string(),
            label: capabilities_core::tool_label("bash", &ran),
            args: ran,
        },
    );
    let trace = held.trace(40);
    let turn = &trace.turns[0];
    let call = all(turn, |node| matches!(node.kind, NodeKind::Tool(_)))[0];
    let page = turn.facts(call, chrono::FixedOffset::east_opt(0).expect("utc"));
    let shown: Vec<&str> = page
        .iter()
        .filter(|fact| fact.name == "Model sent" || fact.name == "Ran with")
        .map(|fact| fact.value.as_str())
        .collect();
    assert_eq!(shown.len(), 2, "{page:?}");
    for value in shown {
        assert!(!value.contains(&secret), "{value}");
    }
}

/// Two edits a turn names `call_0`: each counts its own lines.
#[test]
fn two_edits_with_one_id_count_their_own_lines() {
    let dir = tempfile::tempdir().expect("a folder");
    let path = dir.path().join("a.rs");
    let edit = |old: &str, new: &str, before: &str, after: &str| {
        std::fs::write(&path, after).expect("written");
        AgentEvent::ToolEnd {
            call_id: "call_0".to_string(),
            result: serde_json::json!({
                "code": "ok",
                "summary": "edited",
                "data": {
                    "path": path.to_string_lossy(),
                    "old_str": old,
                    "new_str": new,
                    "before": before,
                    "after": after,
                }
            })
            .to_string(),
            held: None,
        }
    };
    let start = |path: &str| AgentEvent::ToolStart {
        name: "edit".to_string(),
        label: capabilities_core::tool_label("edit", &serde_json::json!({ "path": path })),
        args: serde_json::json!({ "path": path }),
        call_id: "call_0".to_string(),
    };
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &request_start(1));
    held.on(20, &start("a.rs"));
    held.on(30, &edit("a", "b", "a\n", "b\n"));
    held.on(40, &request_start(2));
    held.on(50, &start("a.rs"));
    held.on(60, &edit("b", "c\nd\ne", "b\n", "c\nd\ne\n"));
    let alone = |events: &[(&AgentEvent, u64)]| {
        let mut one = Held::new();
        one.begin(0, "go");
        one.on(10, &request_start(1));
        for (event, at) in events {
            one.on(*at, event);
        }
        let view = &one.t.turns()[0];
        (view.added, view.removed)
    };
    let first = alone(&[(&start("a.rs"), 20), (&edit("a", "b", "a\n", "b\n"), 30)]);
    let second = alone(&[
        (&start("a.rs"), 20),
        (&edit("b", "c\nd\ne", "b\n", "c\nd\ne\n"), 30),
    ]);
    let both = {
        let view = &held.t.turns()[0];
        (view.added, view.removed)
    };
    assert_ne!(first, second, "the two edits differ");
    assert_eq!(both, (first.0 + second.0, first.1 + second.1));
}

/// A revert and a commit the window runs between turns (its own events,
/// with no turn open) are your own runs after the turn, not unplaced.
#[test]
fn the_windows_own_runs_between_turns_are_nodes() {
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &request_start(1));
    held.on(20, &request_end(1, 10, 1, 0, 1));
    held.on(30, &done());
    held.on(40, &idle());
    held.t.window_run("revert-1");
    held.t.window_run("shell-2");
    held.on(
        100,
        &AgentEvent::ToolStart {
            name: "revert".to_string(),
            label: model::ToolLabel {
                verb: "Revert".to_string(),
                target: model::LabelTarget::Path("src/a.rs".to_string()),
            },
            args: serde_json::json!({ "path": "src/a.rs" }),
            call_id: "revert-1".to_string(),
        },
    );
    held.on(
        130,
        &AgentEvent::ToolEnd {
            call_id: "revert-1".to_string(),
            result: r#"{"code":"ok","summary":"restored"}"#.to_string(),
            held: None,
        },
    );
    held.on(200, &start_bash("shell-2"));
    held.on(260, &end_ok("shell-2"));
    let trace = held.trace(300);
    let turn = &trace.turns[0];
    let yours = all(
        turn,
        |node| matches!(&node.kind, NodeKind::Tool(call) if call.yours),
    );
    assert_eq!(yours.len(), 2);
    assert!(yours.iter().all(|node| node.cell.row > row_of_end(turn)));
    assert_eq!(yours[0].elapsed_ms, 30);
    assert!(all(turn, |node| matches!(node.kind, NodeKind::Unplaced(_))).is_empty());
}

/// A call's start and end with no turn open that the frontend did not say
/// are its own: counted among what could not be placed, never drawn as
/// yours.
#[test]
fn an_unmarked_start_with_no_turn_open_is_counted_not_yours() {
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &request_start(1));
    held.on(20, &request_end(1, 10, 1, 0, 1));
    held.on(30, &done());
    held.on(40, &idle());
    held.on(100, &start_bash("stray"));
    held.on(130, &end_ok("stray"));
    let trace = held.trace(200);
    let turn = &trace.turns[0];
    assert!(all(
        turn,
        |node| matches!(&node.kind, NodeKind::Tool(call) if call.yours)
    )
    .is_empty());
    let gap = all(turn, |node| matches!(node.kind, NodeKind::Unplaced(_)));
    let NodeKind::Unplaced(counts) = &gap[0].kind else {
        panic!("counted");
    };
    assert_eq!(counts.as_slice(), [(Unplaced::OutsideTurn, 2)]);
}

/// A note a capability adds under the accepted answer (`finish_note`) streams
/// as text after the last request has ended: it is the end of the answer, in
/// the one block and the one trace node, not a block of its own.
#[test]
fn text_after_the_last_request_extends_the_answer() {
    let note = "\n\nNote from lulu: this answer speaks of files read in full.";
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(10, &request_start(1));
    held.on(20, &text_delta("I read all the files in depth."));
    held.on(30, &request_end(1, 100, 5, 0, 5));
    held.on(35, &text_delta(note));
    held.on(40, &done());
    held.on(45, &idle());

    // The block is the answer and the note together, still one.
    let blocks: Vec<&Block> = held
        .t
        .transcript_cells
        .iter()
        .map(|cell| &cell.block)
        .chain(held.t.pending_blocks.iter())
        .collect();
    let texts: Vec<&str> = blocks
        .iter()
        .filter_map(|block| match block {
            Block::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let answer = format!("I read all the files in depth.{note}");
    assert_eq!(
        texts.iter().map(|text| text.trim_end()).collect::<Vec<_>>(),
        [answer.as_str()],
        "{blocks:?}"
    );
    // `/copy` takes the same answer.
    assert_eq!(held.t.last_response.trim_end(), answer);
    // The trace has one answer, the request's text, and no second part.
    let trace = held.trace(100);
    let turn = &trace.turns[0];
    let answers = all(turn, |node| {
        matches!(node.kind, NodeKind::Text { answer: true })
    });
    assert_eq!(answers.len(), 1);
    let texts = all(turn, |node| matches!(node.kind, NodeKind::Text { .. }));
    assert_eq!(texts.len(), 1, "one text node, not two");
}
