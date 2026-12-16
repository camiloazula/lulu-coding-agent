//! A `wait` or a `stop` step, tied to the `bash` step that started the job it
//! is about (`turn::job`), and named after the job's command when the run
//! could not name it as the call started.

use serde_json::{json, Value};

use super::support::{done, text_delta, turn, Held};
use crate::turn::job::{links, JobLink};
use crate::turn::trace::CallRef;
use crate::turn::{Block, Progress, ToolStatus};
use crate::AgentEvent;

fn call(id: &str) -> CallRef {
    CallRef::new(0, id)
}

fn step(id: &str, name: &str, args: Value, result: Option<Value>) -> (CallRef, Block) {
    (
        call(id),
        Block::ToolCall {
            call_id: id.to_string(),
            name: name.to_string(),
            label: capabilities_core::tool_label(name, &args),
            args,
            status: if result.is_some() {
                ToolStatus::Done
            } else {
                ToolStatus::Running
            },
            result: result.map(|result| result.to_string()),
            progress: Progress::default(),
            elapsed_ms: None,
        },
    )
}

/// A `bash` call that left `command` running as job `job`.
fn started(id: &str, command: &str, job: u32) -> (CallRef, Block) {
    step(
        id,
        "bash",
        json!({ "command": command, "background": true }),
        Some(json!({ "code": "ok", "data": { "job": job, "output": "" } })),
    )
}

/// A `bash` call that sent the command of the running job `job` again, and
/// was given the job's status.
fn repeated(id: &str, command: &str, job: u32) -> (CallRef, Block) {
    step(
        id,
        "bash",
        json!({ "command": command }),
        Some(json!({ "code": "ok", "data": { "job": job, "again": true, "output": "" } })),
    )
}

/// A `wait` that found job `job` still running.
fn waiting(id: &str, command: &str, job: u32) -> (CallRef, Block) {
    step(
        id,
        "wait",
        json!({}),
        Some(json!({
            "code": "ok",
            "data": { "job": job, "of_job": job, "command": command, "output": "" }
        })),
    )
}

/// A `wait` or a `stop` that gave the result of job `job`, which ended.
fn ended(id: &str, name: &str, command: &str, job: u32) -> (CallRef, Block) {
    step(
        id,
        name,
        json!({}),
        Some(json!({
            "code": "ok",
            "data": { "of_job": job, "command": command, "exit": 0, "output": "done" }
        })),
    )
}

fn about(links: &crate::turn::job::JobLinks, id: &str) -> (Option<String>, Option<CallRef>) {
    match links.of(&call(id)) {
        Some(JobLink::About {
            command,
            started_by,
        }) => (command.clone(), started_by.clone()),
        other => panic!("{id} is not about a job: {other:?}"),
    }
}

fn links_of(steps: &[(CallRef, Block)]) -> crate::turn::job::JobLinks {
    links(steps.iter().map(|(call, block)| (call.clone(), block)))
}

#[test]
fn a_wait_is_tied_to_the_run_that_started_its_job_and_the_run_to_its_waits() {
    let steps = [
        started("b1", "just verify", 1),
        waiting("w1", "just verify", 1),
        ended("w2", "wait", "just verify", 1),
    ];
    let links = links_of(&steps);
    assert_eq!(
        links.of(&call("b1")),
        Some(&JobLink::Started {
            job: 1,
            waited_by: vec![call("w1"), call("w2")]
        })
    );
    assert_eq!(
        about(&links, "w1"),
        (Some("just verify".to_string()), Some(call("b1")))
    );
    assert_eq!(about(&links, "w2").1, Some(call("b1")));
}

#[test]
fn a_step_with_no_result_yet_is_the_nearest_jobs_and_a_record_without_numbers_too() {
    let steps = [
        started("b1", "cargo test --workspace\n", 1),
        // Running: no result.
        step("w1", "wait", json!({}), None),
        // A record from before `of_job`: an ended job has no number at all.
        step(
            "w2",
            "stop",
            json!({}),
            Some(json!({ "code": "ok", "data": { "output": "x" } })),
        ),
    ];
    let links = links_of(&steps);
    assert_eq!(
        about(&links, "w1"),
        (Some("cargo test --workspace".to_string()), Some(call("b1"))),
        "the command is the run's, in full, when the step has none"
    );
    assert_eq!(about(&links, "w2").1, Some(call("b1")));
}

#[test]
fn jobs_are_told_apart_by_their_number_and_a_command_sent_again_is_the_same_job() {
    let steps = [
        started("b1", "npm start", 1),
        // The same command sent again while the job runs: its status.
        repeated("b2", "npm start | tail -n 5", 1),
        ended("w1", "stop", "npm start", 1),
        started("b3", "just verify", 2),
        waiting("w2", "just verify", 2),
        // The session came back in a new process: the numbers begin at 1.
        started("b4", "cargo build", 1),
        step("w3", "wait", json!({}), None),
    ];
    let links = links_of(&steps);
    assert_eq!(about(&links, "w1").1, Some(call("b1")), "the first of them");
    assert_eq!(about(&links, "w2").1, Some(call("b3")));
    assert_eq!(about(&links, "w3").1, Some(call("b4")));
    for run in ["b1", "b2"] {
        assert_eq!(
            links.of(&call(run)),
            Some(&JobLink::Started {
                job: 1,
                waited_by: vec![call("w1")]
            })
        );
    }
    assert_eq!(
        links.of(&call("b4")),
        Some(&JobLink::Started {
            job: 1,
            waited_by: vec![call("w3")]
        })
    );
}

/// A session resumed in a new process counts its jobs from 1 again: a run of
/// the same command that starts job 1 is a start of its own, though the job
/// before it, with the same number and command, was never seen to end.
#[test]
fn a_resumed_sessions_run_of_the_same_command_is_not_the_old_runs_repeat() {
    let steps = [
        started("b1", "just verify", 1),
        waiting("w1", "just verify", 1),
        // The process ended with the job running: no result ever said so.
        started("b2", "just verify", 1),
        waiting("w2", "just verify", 1),
    ];
    let links = links_of(&steps);
    assert_eq!(
        links.of(&call("b1")),
        Some(&JobLink::Started {
            job: 1,
            waited_by: vec![call("w1")]
        })
    );
    assert_eq!(
        links.of(&call("b2")),
        Some(&JobLink::Started {
            job: 1,
            waited_by: vec![call("w2")]
        })
    );
    assert_eq!(about(&links, "w1").1, Some(call("b1")));
    assert_eq!(about(&links, "w2").1, Some(call("b2")));
}

/// A saved result keeps only the head of a long command; the run's own
/// arguments hold it whole, and the step shows that.
#[test]
fn the_runs_whole_command_is_shown_and_not_the_results_cut_one() {
    let command = (1..=30)
        .map(|n| format!("echo line {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    let cut = (1..=20)
        .map(|n| format!("echo line {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    let steps = [
        started("b1", &command, 1),
        waiting("w1", &cut, 1),
        // No run in the conversation: the result's is all there is.
        ended("w2", "wait", &cut, 7),
    ];
    let links = links_of(&steps);
    assert_eq!(about(&links, "w1").0, Some(command));
    assert_eq!(about(&links, "w2").0, Some(cut));
}

#[test]
fn a_wait_with_no_job_and_a_wait_whose_run_is_not_here_are_tied_to_nothing() {
    let steps = [
        step(
            "w1",
            "wait",
            json!({}),
            Some(json!({ "code": "error", "summary": "no job is running" })),
        ),
        // Its run was in a turn the record does not hold.
        ended("w2", "wait", "make all", 4),
    ];
    let links = links_of(&steps);
    assert_eq!(about(&links, "w1"), (None, None));
    assert_eq!(about(&links, "w2"), (Some("make all".to_string()), None));
    // A `bash` call that started nothing is no run of a job.
    let plain = [step(
        "b1",
        "bash",
        json!({ "command": "ls" }),
        Some(json!({ "code": "ok", "data": { "exit": 0, "output": "" } })),
    )];
    assert!(links_of(&plain).is_empty());
}

/// A `wait` started before the label named the job (a record from then, a run
/// that had no board to ask) is named when its result says which command.
#[test]
fn a_waits_result_names_its_job_when_the_start_did_not() {
    let mut turn = turn();
    let args = json!({});
    turn.apply(&AgentEvent::ToolStart {
        name: "wait".to_string(),
        label: capabilities_core::tool_label("wait", &args),
        args,
        call_id: "w1".to_string(),
    });
    let label = |turn: &super::support::Turn| match turn.active_block.as_ref() {
        Some(Block::ToolCall { label, .. }) => label.text(),
        other => panic!("not a call: {other:?}"),
    };
    assert_eq!(label(&turn), "Wait for the background job");
    turn.apply(&AgentEvent::ToolEnd {
        call_id: "w1".to_string(),
        result: json!({
            "code": "ok",
            "data": { "of_job": 1, "command": "just verify", "exit": 0, "output": "" }
        })
        .to_string(),
        held: None,
    });
    let pending = turn.take_pending();
    let Some(Block::ToolCall { label, .. }) = pending.first().or(turn.active_block.as_ref()) else {
        panic!("a step")
    };
    assert_eq!(label.text(), "Wait for just verify");
}

/// A turn recorded before the label named the job reads back named.
#[test]
fn a_recorded_wait_reads_back_named_after_its_command() {
    let mut held = Held::new();
    held.begin(0, "verify");
    let args = json!({});
    held.on(
        1,
        &AgentEvent::ToolStart {
            name: "wait".to_string(),
            label: capabilities_core::tool_label("wait", &args),
            args,
            call_id: "w1".to_string(),
        },
    );
    held.on(
        2,
        &AgentEvent::ToolEnd {
            call_id: "w1".to_string(),
            result: json!({
                "code": "ok",
                "data": { "of_job": 1, "command": "just verify", "exit": 0, "output": "" }
            })
            .to_string(),
            held: None,
        },
    );
    held.on(3, &text_delta("Verified."));
    held.on(4, &done());
    held.on(5, &AgentEvent::TurnIdle);
    let mut writer = crate::turn::trace::RecordWriter::default();
    let lines = writer.turn_lines(&held.transcript, 0, "r1");
    let text: String = lines
        .iter()
        .map(|line| serde_json::to_string(line).unwrap() + "\n")
        .collect();
    // The record of a run that did not name the job: the label the call
    // started with.
    assert!(text.contains("for just verify"), "{text}");
    let text = text.replace("for just verify", "for the background job");
    let file = capabilities_core::TraceFile {
        lines: text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect(),
        skipped: 0,
    };
    let recorded = crate::turn::trace::Recorded::read(&file);
    let mut back = Held::new();
    assert!(back.transcript.replay_recorded(
        "verify".to_string(),
        "Verified.".to_string(),
        "r1",
        &recorded
    ));
    let view = back.transcript.turn_view(0).unwrap();
    let labels: Vec<String> = view
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::ToolCall { label, .. } => Some(label.text()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, ["Wait for just verify"]);
}
