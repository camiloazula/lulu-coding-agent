//! Saved-turn tests of held calls in the record, and of a turn without a footer.

use super::*;

/// A turn with one call the run held back and one that failed with the same
/// words, recorded.
fn held_conversation(rec: &mut Rec) -> (Held, Vec<(&'static str, &'static str)>, u64) {
    let refusal = capabilities_core::error_envelope("repeated call: it was not run again.");
    let mut live = Held::new();
    live.begin(0, "read it");
    live.on(10, &super::super::support::request_start(1));
    live.on(500, &request_end(1, 900, 60, 0, 120));
    live.on(1_000, &start_read("held", "a.rs"));
    live.on(
        1_001,
        &AgentEvent::ToolEnd {
            call_id: "held".to_string(),
            result: refusal.clone(),
            held: Some(crate::Held::Repeated),
        },
    );
    live.on(1_100, &start_read("failed", "b.rs"));
    live.on(
        1_101,
        &AgentEvent::ToolEnd {
            call_id: "failed".to_string(),
            result: refusal,
            held: None,
        },
    );
    live.on(1_200, &text_delta("Done."));
    live.on(1_300, &done());
    live.on(1_301, &idle());
    rec.turn_ended(&live, 0, "r1");
    (live, vec![("read it", "r1")], 1_400)
}

/// The record keeps the kind in a field of its own, beside a status that an
/// older build reads as the failure it was: written only for a call that was
/// held (so every record written before it, and every call that ran, is
/// byte for byte what it was), and read back as held.
#[test]
fn a_held_call_is_recorded_beside_its_status_and_reads_back_held() {
    let mut rec = Rec::default();
    let (live, turns, end) = held_conversation(&mut rec);

    let body = rec
        .lines
        .iter()
        .find_map(|line| match &line.entry {
            capabilities_core::TraceEntry::Turn { body, .. } => Some(body.clone()),
            _ => None,
        })
        .expect("the turn is recorded");
    let call = |id: &str| {
        body["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|block| block["call_id"] == id)
            .unwrap_or_else(|| panic!("no block for {id}"))
            .clone()
    };
    assert_eq!(call("held")["held"], "repeated");
    assert_eq!(call("held")["status"], "error");
    // A call that failed writes no such field, as before.
    assert!(call("failed").get("held").is_none(), "{}", call("failed"));
    let logged = |id: &str| {
        body["log"]["calls"]
            .as_array()
            .unwrap()
            .iter()
            .find(|call| call["call_id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(logged("held")["held"], "repeated");
    assert!(logged("failed").get("held").is_none());
    assert_eq!(body["schema"], super::super::super::trace::RECORD_SCHEMA);

    let back = replayed(&live, &turns, &rec.read());
    let status = |held: &Held, id: &str| {
        held.transcript
            .turn_view(0)
            .unwrap()
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::ToolCall {
                    call_id, status, ..
                } if call_id == id => Some(*status),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(
        status(&back, "held"),
        crate::turn::ToolStatus::Held(crate::Held::Repeated)
    );
    assert_eq!(status(&back, "failed"), crate::turn::ToolStatus::Error);
    let nodes = back.transcript.trace_at(back.at(end));
    let node = |id: &str| {
        nodes.turns[0]
            .nodes
            .iter()
            .find(|node| matches!(&node.kind, crate::turn::trace::NodeKind::Tool(tool_node) if tool_node.call.id == id))
            .unwrap()
            .status
    };
    assert_eq!(node("held"), crate::turn::trace::NodeStatus::Held);
    assert_eq!(node("failed"), crate::turn::trace::NodeStatus::Failed);
}

/// A record written before the field existed loads: the same turn without
/// it reads its refused call as the failure it was recorded as, and the
/// schema is still 1.
#[test]
fn a_record_without_the_held_field_still_loads() {
    let mut rec = Rec::default();
    let (live, turns, end) = held_conversation(&mut rec);
    for line in &mut rec.lines {
        if let capabilities_core::TraceEntry::Turn { body, .. } = &mut line.entry {
            for block in body["blocks"].as_array_mut().unwrap() {
                block.as_object_mut().unwrap().remove("held");
            }
            for call in body["log"]["calls"].as_array_mut().unwrap() {
                call.as_object_mut().unwrap().remove("held");
            }
        }
    }
    let back = replayed(&live, &turns, &rec.read());
    let view = back.transcript.turn_view(0).unwrap();
    let held = view
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::ToolCall {
                call_id, status, ..
            } if call_id == "held" => Some(*status),
            _ => None,
        })
        .unwrap();
    assert_eq!(held, crate::turn::ToolStatus::Error);
    assert_eq!(
        back.transcript.trace_at(back.at(end)).turns[0]
            .nodes
            .iter()
            .filter(|node| node.status == crate::turn::trace::NodeStatus::Failed)
            .count(),
        2
    );
    assert_eq!(super::super::super::trace::RECORD_SCHEMA, 1);
}

/// What a frontend that replays the model's own history asks of the record:
/// which calls were held, by id.
#[test]
fn the_record_names_the_calls_it_held() {
    let mut rec = Rec::default();
    let _ = held_conversation(&mut rec);
    let held = rec.read().held_calls();
    assert_eq!(
        held.into_iter().collect::<Vec<_>>(),
        [("held".to_string(), crate::Held::Repeated)],
        "the failed call is not in it"
    );
    assert!(Recorded::default().held_calls().is_empty());
}

/// A record a later build wrote, with a kind of guard this build does not
/// know: the call stays the failure it was recorded as, and the turn's other
/// steps still load.
#[test]
fn a_record_with_a_kind_of_hold_this_build_does_not_know_still_loads() {
    let mut rec = Rec::default();
    let (live, turns, end) = held_conversation(&mut rec);
    for line in &mut rec.lines {
        if let capabilities_core::TraceEntry::Turn { body, .. } = &mut line.entry {
            for block in body["blocks"].as_array_mut().unwrap() {
                if block.get("held").is_some() {
                    block["held"] = "a_fifth_kind".into();
                }
            }
            for call in body["log"]["calls"].as_array_mut().unwrap() {
                if call.get("held").is_some() {
                    call["held"] = "a_fifth_kind".into();
                }
            }
        }
    }
    assert!(rec.read().held_calls().is_empty());
    let back = replayed(&live, &turns, &rec.read());
    let view = back
        .transcript
        .turn_view(0)
        .expect("the turn is read, not dropped");
    let statuses: Vec<_> = view
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::ToolCall {
                call_id, status, ..
            } => Some((call_id.clone(), *status)),
            _ => None,
        })
        .collect();
    assert_eq!(
        statuses,
        [
            ("held".to_string(), crate::turn::ToolStatus::Error),
            ("failed".to_string(), crate::turn::ToolStatus::Error)
        ]
    );
    let failed = back.transcript.trace_at(back.at(end)).turns[0]
        .nodes
        .iter()
        .filter(|node| node.status == crate::turn::trace::NodeStatus::Failed)
        .count();
    assert_eq!(failed, 2);
}

/// A turn with no footer is over where it ended, and a record reads that
/// back: your `!cmd` printed after it is no more its work than it was live,
/// and a thought after its last step is.
#[test]
fn a_recorded_turn_without_a_footer_keeps_its_end() {
    let mut rec = Rec::default();
    let mut held = Held::new();
    // All at one instant: no time passed, no tokens counted, no footer.
    held.begin(0, "read it");
    held.on(0, &start_read("c1", "src/a.rs"));
    held.on(0, &end_ok("c1"));
    held.on(0, &thinking("that is the file"));
    held.on(0, &text_delta("It is a file."));
    held.on(
        0,
        &AgentEvent::Done {
            input_tokens: 0,
            output_tokens: 0,
        },
    );
    held.on(0, &idle());
    held.transcript.push(Block::ToolCall {
        call_id: "local-command-1".to_string(),
        name: crate::turn::LOCAL_RUN.to_string(),
        label: crate::commands::shell::local_run_label("git status"),
        args: serde_json::json!({ "value": "git status" }),
        status: crate::turn::ToolStatus::Done,
        result: Some(r#"{"code":"ok","summary":"clean"}"#.to_string()),
        progress: crate::turn::Progress::default(),
        elapsed_ms: Some(30),
    });
    rec.turn_ended(&held, 0, "ok");

    let back = replayed(&held, &[("read it", "ok")], &rec.read());
    for (what, held) in [("live", &held), ("read back", &back)] {
        let turns = held.transcript.turns();
        let view = &turns[0];
        assert!(
            !view
                .blocks
                .iter()
                .any(|block| matches!(block, Block::Stats { .. })),
            "{what}: no footer"
        );
        assert_eq!(
            view.body,
            view.blocks.len() - 1,
            "{what}: the run is past its end"
        );
        assert!(
            matches!(
                view.work_blocks(),
                [Block::ToolCall { .. }, Block::Thinking { .. }]
            ),
            "{what}: {:?}",
            view.work_blocks()
        );
        assert_eq!(view.answer(), "It is a file.", "{what}");
        assert_eq!(view.steps, 1, "{what}");
    }
}
