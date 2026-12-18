//! Trace event tests of counted gaps, calls whose ids come again, rewrites, runs between turns.

use super::*;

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
    let page = TurnFacts {
        turn,
        offset: chrono::FixedOffset::east_opt(0).expect("utc"),
    }
    .of_node(gap[0]);
    assert!(page
        .iter()
        .any(|fact| fact.value == "a call's end with no start × 1"));
    assert_eq!(
        WalkStop::all(turn).last().map(|stop| stop.node),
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
    let walk = WalkStop::all(turn);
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
        held.transcript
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
    let views = held.transcript.turns();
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
    let page = TurnFacts {
        turn,
        offset: chrono::FixedOffset::east_opt(0).expect("utc"),
    }
    .of_node(call);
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
        let view = &one.transcript.turns()[0];
        (view.added, view.removed)
    };
    let first = alone(&[(&start("a.rs"), 20), (&edit("a", "b", "a\n", "b\n"), 30)]);
    let second = alone(&[
        (&start("a.rs"), 20),
        (&edit("b", "c\nd\ne", "b\n", "c\nd\ne\n"), 30),
    ]);
    let both = {
        let view = &held.transcript.turns()[0];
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
    held.transcript.window_run("revert-1");
    held.transcript.window_run("shell-2");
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
        .transcript
        .transcript_cells
        .iter()
        .map(|cell| &cell.block)
        .chain(held.transcript.pending_blocks.iter())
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
    assert_eq!(
        held.transcript.reply_so_far.last_response.trim_end(),
        answer
    );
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
