//! A gate that rewrote a call's arguments: the step shows the ones that run.

use serde_json::{json, Value};

use super::support::*;
use crate::turn::{Block, Unstarted};
use crate::AgentEvent;

fn start_write(call_id: &str, path: &str) -> AgentEvent {
    let args = json!({ "path": path, "content": "todo" });
    AgentEvent::ToolStart {
        name: "write".to_string(),
        label: capabilities_core::tool_label("write", &args),
        args,
        call_id: call_id.to_string(),
    }
}

fn rewritten(call_id: &str, path: &str) -> (AgentEvent, Value) {
    let args = json!({ "path": path, "content": "todo" });
    let event = AgentEvent::ToolArgsRewritten {
        call_id: call_id.to_string(),
        label: capabilities_core::tool_label("write", &args),
        args: args.clone(),
    };
    (event, args)
}

/// The label and arguments of every step block of `call_id` the turn shows.
fn step_of<'a>(turn: &'a Turn, call_id: &str) -> Vec<(String, &'a Value)> {
    turn.pending_blocks
        .iter()
        .chain(turn.active_block.iter())
        .chain(turn.running_steps.iter())
        .filter_map(|block| match block {
            Block::ToolCall {
                call_id: id,
                label,
                args,
                ..
            } if id == call_id => Some((label.text(), args)),
            _ => None,
        })
        .collect()
}

/// The step, its start record and the settled step all name the call by the
/// rewritten arguments, whether it is the active block or one pushed out of
/// it by a step that started after it.
#[test]
fn a_rewrite_renames_the_running_step_and_what_it_settles_as() {
    for pushed_out in [false, true] {
        let mut app = turn();
        app.apply(&start_write("w1", "notes.txt"));
        if pushed_out {
            app.apply(&start_bash("b1"));
        }
        let (event, args) = rewritten("w1", "docs/notes.txt");
        let applied = app.apply(&event);
        assert!(applied.started.is_none(), "a rewrite starts no step");

        let started = app.started("w1").expect("still running");
        assert_eq!(started.args, args);
        assert!(started.label.text().contains("docs/notes.txt"));
        let shown = step_of(&app, "w1");
        assert_eq!(shown.len(), 1, "pushed out: {pushed_out}");
        assert!(shown[0].0.contains("docs/notes.txt"), "{}", shown[0].0);
        assert_eq!(shown[0].1, &args);

        app.apply(&AgentEvent::ToolEnd {
            call_id: "w1".to_string(),
            result: r#"{"ok":true}"#.to_string(),
            held: None,
        });
        let settled = step_of(&app, "w1");
        assert_eq!(settled.len(), 1, "pushed out: {pushed_out}");
        assert_eq!(settled[0].1, &args, "the settled step keeps the rewrite");
    }
}

/// A call its permission request announced before its start arrived is
/// renamed too: the question's step is the call that would run.
#[test]
fn a_rewrite_renames_an_announced_call() {
    let mut app = turn();
    let model_args = json!({ "path": "notes.txt", "content": "todo" });
    app.announce(
        "w1",
        Unstarted::new(
            "write".to_string(),
            capabilities_core::tool_label("write", &model_args),
            model_args,
        ),
    );
    let (event, args) = rewritten("w1", "docs/notes.txt");
    app.apply(&event);
    let announced = app.announced("w1").expect("announced");
    assert_eq!(announced.args, args);
    assert!(announced.label.text().contains("docs/notes.txt"));
}

/// A rewrite for a call that is not live (it ended, or it never started)
/// changes nothing the turn shows.
#[test]
fn a_rewrite_of_a_call_that_is_not_live_changes_nothing() {
    let mut app = turn();
    app.apply(&start_write("w1", "notes.txt"));
    app.apply(&AgentEvent::ToolEnd {
        call_id: "w1".to_string(),
        result: r#"{"ok":true}"#.to_string(),
        held: None,
    });
    let (event, _) = rewritten("w1", "docs/notes.txt");
    app.apply(&event);
    let (stray, _) = rewritten("never", "docs/x.txt");
    app.apply(&stray);
    let settled = step_of(&app, "w1");
    assert_eq!(settled.len(), 1);
    assert_eq!(settled[0].1["path"], "notes.txt");
    assert!(app.started("never").is_none());
    assert!(step_of(&app, "never").is_empty());
}

/// The question about a rewritten call can arrive before the rewrite (it
/// comes straight from the gate): it carries the arguments that would run and
/// their label, so the step is renamed from it, and the rewrite that follows
/// leaves it as it is.
#[test]
fn a_question_that_overtakes_the_rewrite_renames_the_step() {
    let mut app = turn();
    app.apply(&start_write("w1", "notes.txt"));
    let args = json!({ "path": "docs/notes.txt", "content": "todo" });
    app.apply(&AgentEvent::ApprovalRequest {
        approval_id: 1,
        tool_name: "write".to_string(),
        args: args.clone(),
        label: capabilities_core::tool_label("write", &args),
        call_id: "w1".to_string(),
        session_rule: None,
        findings: Vec::new(),
    });
    let shown = step_of(&app, "w1");
    assert_eq!(shown.len(), 1);
    assert!(shown[0].0.contains("docs/notes.txt"), "{}", shown[0].0);
    assert_eq!(shown[0].1, &args);
    let started = app.started("w1").expect("still running");
    assert!(started.label.text().contains("docs/notes.txt"));

    let (late, _) = rewritten("w1", "docs/notes.txt");
    app.apply(&late);
    let shown = step_of(&app, "w1");
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].1, &args);
}
