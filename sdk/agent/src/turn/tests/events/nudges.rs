//! Trace event tests of nudges, session changes, shedding, compaction and your own commands.

use super::*;

fn row_of_request(turn: &TraceTurn, n: u32) -> usize {
    turn.nodes
        .iter()
        .find(|node| matches!(&node.kind, NodeKind::Request(facts) if facts.n == n))
        .map(|node| node.cell.row)
        .expect("the request")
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
        let page = TurnFacts {
            turn,
            offset: chrono::FixedOffset::east_opt(0).expect("utc"),
        }
        .of_node(nudge);
        assert_eq!(page[0].value, kind.reason());
        // The turn counts it.
        assert!(TurnFacts {
            turn,
            offset: chrono::FixedOffset::east_opt(0).expect("utc")
        }
        .of_turn()
        .iter()
        .any(|fact| fact.name == "Nudges" && fact.value == "1"));
        // It is a stop of the walk, where it is drawn, with a page.
        let walk = WalkStop::all(turn);
        let at = walk
            .iter()
            .position(|stop| stop.node == nudge.id)
            .expect("the nudge is walked");
        assert_eq!(walk[at].opens, Opens::Page);
        let request_2 = walk
            .iter()
            .position(|stop| {
                turn.node(stop.node).is_some_and(
                    |node| matches!(&node.kind, NodeKind::Request(request) if request.n == 2),
                )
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
    let page = TurnFacts {
        turn: first,
        offset: chrono::FixedOffset::east_opt(0).expect("utc"),
    }
    .of_node(after[0]);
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
    let walk = WalkStop::all(first);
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
        NodeKind::Setting(Change::Setting { setting: SettingName::Mode, was: Some(was), is })
            if was == "auto" && is == "bypass"
    ));
    assert!(matches!(inside[0].cell.lane, Lane::Aside { .. }));
    assert_eq!(inside[0].cell.row, row_of_request(second, 1), "at its time");
    assert_eq!(second.words(inside[0]).word, "Mode changed");
    assert_eq!(second.words(inside[0]).title, "auto → bypass");
    assert!(TurnFacts {
        turn: second,
        offset: chrono::FixedOffset::east_opt(0).expect("utc")
    }
    .of_turn()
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
    assert_eq!(WalkStop::all(turn)[0].node, change[0].id, "read first");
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
    let page = TurnFacts {
        turn,
        offset: chrono::FixedOffset::east_opt(0).expect("utc"),
    }
    .of_node(shed[0]);
    assert!(
        !page
            .iter()
            .any(|fact| fact.name == "Took" || fact.name == "Status"),
        "{page:?}"
    );
    assert!(WalkStop::all(turn)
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
    let facts = TurnFacts {
        turn,
        offset: chrono::FixedOffset::east_opt(0).expect("utc"),
    }
    .of_node(aside[0]);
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
        label: crate::commands::shell::local_run_label(command),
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
    held.transcript.ran_locally(&mid);
    held.on(100, &request_end(1, 10, 1, 0, 1));
    held.on(110, &done());
    held.on(120, &idle());
    // Saved: printed after the turn, in its blocks.
    held.transcript.push(mid);
    let between = local_run("local-command-2", "git status");
    held.transcript.ran_locally(&between);
    held.transcript.push(between);
    let skipped = local_run("local-command-3", "date");
    held.transcript.ran_locally(&skipped);
    let trace = held.trace(200);
    let turn = &trace.turns[0];
    let runs = all(turn, |node| {
        matches!(
            &node.kind,
            NodeKind::Tool(call) if call.family == crate::present::StepSource::Shell
        )
    });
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
    let walk = WalkStop::all(turn);
    let opens = |node: &TraceNode| {
        walk.iter()
            .find(|stop| stop.node == node.id)
            .map(|stop| stop.opens.clone())
    };
    assert!(matches!(opens(between), Some(Opens::Step(_))));
    assert_eq!(opens(skipped), Some(Opens::Page), "a page of its own");
    // The model's calls are counted apart from yours.
    assert!(TurnFacts {
        turn,
        offset: chrono::FixedOffset::east_opt(0).expect("utc")
    }
    .of_turn()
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
    let page = TurnFacts {
        turn,
        offset: chrono::FixedOffset::east_opt(0).expect("utc"),
    }
    .of_node(call);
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
