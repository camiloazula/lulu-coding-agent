//! What a turn did is kept with its session: the session layer
//! writes each saved turn's record as its `TurnIdle` goes out, under the run
//! its messages carry, and a frontend that opens the session reads it back
//! into the trace its own reducer drew.

use super::*;
use crate::turn::trace::{NodeKind, Recorded, Trace};
use crate::turn::{Transcript, UserMessage};
use crate::ApprovalAnswer;

async fn reserve(op_tx: &mpsc::Sender<AgentOp>, cwd: &std::path::Path) -> String {
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::ReserveSessionId {
            cwd: cwd.to_string_lossy().to_string(),
            reply: reply_tx,
        })
        .await
        .unwrap();
    reply_rx.await.unwrap().expect("memory reserves an id")
}

/// Send `text` in `session_id` and fold every event into `frontend` until
/// the turn's `TurnIdle`, as a frontend does.
async fn chat(
    op_tx: &mpsc::Sender<AgentOp>,
    event_rx: &mut mpsc::Receiver<AgentEvent>,
    frontend: &mut Transcript,
    session_id: &str,
    text: &str,
) {
    frontend.begin(Some(UserMessage {
        text: text.to_string(),
        verb_len: None,
    }));
    op_tx
        .send(AgentOp::Chat {
            session_id: session_id.to_string(),
            text: text.to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let event = event_rx.recv().await.expect("agent closed early");
            frontend.apply(&event);
            if matches!(event, AgentEvent::TurnIdle) {
                return;
            }
        }
    })
    .await
    .expect("the turn settles");
}

/// A trace's shape: each turn's nodes by kind, label and status, its edges,
/// with no time in it (the record keeps the session layer's clock, a
/// frontend reads its own).
fn shape(trace: &Trace) -> Vec<String> {
    trace
        .turns
        .iter()
        .map(|turn| {
            let nodes: Vec<String> = turn
                .nodes
                .iter()
                .map(|node| {
                    let kind = match &node.kind {
                        NodeKind::Request(_) => "Request".to_string(),
                        NodeKind::Prompt(_) => "Prompt".to_string(),
                        // How long a call waited on you is the wall clock's,
                        // the frontend's and the record's apart by a tick.
                        NodeKind::Tool(facts) => {
                            let mut facts = facts.clone();
                            facts.waited_ms = 0;
                            format!("{:?}", NodeKind::Tool(facts))
                        }
                        other => format!("{other:?}"),
                    };
                    // The end's label is the turn's time.
                    let label = if matches!(node.kind, NodeKind::End(_)) {
                        ""
                    } else {
                        node.label.as_str()
                    };
                    format!("{kind} {label} {:?} {:?}", node.status, node.cell)
                })
                .collect();
            format!(
                "{} {:?} {nodes:?} {}",
                turn.saved,
                turn.outcome,
                turn.edges.len()
            )
        })
        .collect()
}

#[tokio::test]
async fn a_saved_turn_keeps_its_trace_and_reads_back_as_the_frontend_drew_it() {
    let workspace = WorkspaceGuard::new("trace-record");
    let (agent, store) = workspace.agent_with_memory("an answer", 128_000);
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let id = reserve(&op_tx, workspace.path()).await;
    let mut frontend = Transcript::new();
    for question in ["first question", "second question"] {
        chat(&op_tx, &mut event_rx, &mut frontend, &id, question).await;
    }
    let file = store.load_trace(&id).await;
    let recorded = Recorded::read(&file);
    let messages = store.load_transcript(&id).await.unwrap();
    let runs: Vec<String> = messages
        .iter()
        .filter(|message| message.role == model::Role::User)
        .map(|message| message.run_id.as_deref().unwrap().to_string())
        .collect();
    assert_eq!(runs.len(), 2);
    assert!(runs.iter().all(|run| recorded.holds(run)), "{file:?}");
    let mut back = Transcript::new();
    for (pair, run) in messages.chunks(2).zip(&runs) {
        assert!(back.replay_recorded(
            pair[0].text_content(),
            pair[1].text_content(),
            run,
            &recorded
        ));
    }
    assert_eq!(shape(&back.trace()), shape(&frontend.trace()));
    assert_eq!(back.turns()[1].steps, frontend.turns()[1].steps);
    assert!(back.turns().iter().all(|turn| turn.elapsed_ms.is_some()));

    // A headless `/clear` deletes the session, its record with it.
    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::Slash {
            session_id: id.clone(),
            verb: "clear".into(),
            arg: String::new(),
            reply: reply_tx,
        })
        .await
        .unwrap();
    reply_rx.await.unwrap().unwrap();
    assert!(store.load_trace(&id).await.lines.is_empty());
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// The `.trace` files under `dir`, however deep.
fn records_under(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut found = Vec::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(at) = open.pop() {
        for entry in std::fs::read_dir(&at).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                open.push(path);
            } else if path.extension().is_some_and(|ext| ext == "trace") {
                found.push(path);
            }
        }
    }
    found
}

/// A turn whose conversation is not saved (no session named) keeps no
/// record, and a session layer with no memory capability writes none.
#[tokio::test]
async fn a_turn_not_saved_keeps_no_record() {
    let workspace = WorkspaceGuard::new("trace-unsaved");
    let (agent, store) = workspace.agent_with_memory("an answer", 128_000);
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let mut frontend = Transcript::new();
    chat(&op_tx, &mut event_rx, &mut frontend, "", "nowhere").await;
    assert!(store.list_sessions(10).await.is_empty());
    assert!(records_under(workspace.path()).is_empty());
    agent_task.request_shutdown();
    agent_task.await.unwrap();

    let bare = WorkspaceGuard::new("trace-no-memory");
    let ((op_tx, mut event_rx, task, _), ..) =
        live_settings::start_with("bypass", vec![live_settings::text("ok")], None, None);
    let mut frontend = Transcript::new();
    chat(&op_tx, &mut event_rx, &mut frontend, "s-1", "no memory").await;
    live_settings::stop(task).await;
    assert!(records_under(bare.path()).is_empty());
}

/// Fold events into `frontend` as a frontend does, answering each question
/// with `reply` for its call (settling it in the frontend's reducer too),
/// until the turn's `TurnIdle`. Gives the kind of each event, in order.
async fn drive_turn(
    op_tx: &mpsc::Sender<AgentOp>,
    event_rx: &mut mpsc::Receiver<AgentEvent>,
    frontend: &mut Transcript,
    reply: impl Fn(&str) -> ApprovalAnswer,
) -> Vec<String> {
    let mut kinds = Vec::new();
    loop {
        let (event, before) = live_settings::until(event_rx, |_| true).await;
        assert!(before.is_empty());
        kinds.push(kind_of(&event));
        frontend.apply(&event);
        if let AgentEvent::ApprovalRequest {
            approval_id,
            call_id,
            tool_name,
            label,
            args,
            ..
        } = &event
        {
            let answer = reply(call_id);
            frontend.answer_question(
                call_id,
                answer,
                crate::turn::Unstarted::new(tool_name.clone(), label.clone(), args.clone()),
                std::time::Instant::now(),
            );
            live_settings::answer(op_tx, *approval_id, answer).await;
        }
        if matches!(event, AgentEvent::TurnIdle) {
            return kinds;
        }
    }
}

/// An event's kind: its variant's name.
fn kind_of(event: &AgentEvent) -> String {
    format!("{event:?}")
        .chars()
        .take_while(char::is_ascii_alphanumeric)
        .collect()
}

/// The session's turns read back from `store`, each by the run its
/// messages carry.
async fn read_back(store: &dyn capabilities_core::SessionMemory, id: &str) -> Transcript {
    let recorded = Recorded::read(&store.load_trace(id).await);
    let messages = store.load_transcript(id).await.unwrap();
    let mut back = Transcript::new();
    for pair in messages.chunks(2) {
        let run = pair[0].run_id.as_deref().unwrap_or_default().to_string();
        assert!(
            back.replay_recorded(
                pair[0].text_content(),
                pair[1].text_content(),
                &run,
                &recorded
            ),
            "turn {run} reads back"
        );
    }
    back
}

/// The real writer through a turn that asks: a call allowed, one denied,
/// then the answer; then a mode changed after the last turn, written at
/// once, so a session closed next keeps it. Read back, the trace is the one
/// the frontend drew.
#[tokio::test]
async fn questions_and_a_change_after_the_last_turn_read_back_as_drawn() {
    use live_settings::{bash_call, set_mode, start_with, stop, text};

    let workspace = WorkspaceGuard::new("trace-questions");
    let store = workspace.memory().handle();
    let ((op_tx, mut event_rx, task, _), ..) = start_with(
        "manual",
        vec![
            bash_call("c1", "cargo test"),
            bash_call("c2", "rm -rf target"),
            text("Done."),
        ],
        None,
        Some(&workspace),
    );
    let mut frontend = Transcript::new();
    frontend.follow(Some("s-1"), None);
    frontend.begin(Some(UserMessage {
        text: "save it".to_string(),
        verb_len: None,
    }));
    live_settings::chat(&op_tx, "s-1").await;
    let mut seen = drive_turn(&op_tx, &mut event_rx, &mut frontend, |call| {
        if call == "c1" {
            ApprovalAnswer::AllowOnce
        } else {
            ApprovalAnswer::Deny
        }
    })
    .await;
    set_mode(&op_tx, "s-1", "auto").await;
    let (changed, _) = live_settings::until(&mut event_rx, |event| {
        matches!(event, AgentEvent::SessionSettingChanged { .. })
    })
    .await;
    seen.push(kind_of(&changed));
    frontend.apply(&changed);
    stop(task).await;

    let file = store.load_trace("s-1").await;
    assert!(
        file.lines
            .iter()
            .any(|line| matches!(line.entry, capabilities_core::TraceEntry::After { .. })),
        "the change after the last turn is kept: {file:?}"
    );
    let back = read_back(store.as_ref(), "s-1").await;
    assert_eq!(
        shape(&back.trace()),
        shape(&frontend.trace()),
        "read back (left) and drawn (right); the events the sink saw: {seen:?}"
    );
    let kinds: Vec<String> = back.trace().turns[0]
        .nodes
        .iter()
        .map(|node| format!("{:?}", node.kind).chars().take(8).collect())
        .collect();
    assert!(
        kinds.iter().any(|kind| kind.starts_with("Waiting")),
        "{kinds:?}"
    );
    assert!(
        kinds.iter().any(|kind| kind.starts_with("Setting")),
        "{kinds:?}"
    );
}

/// A second launch on a saved session: what changes before its first turn
/// is written after the last turn the record holds, its ids taking new ones
/// when read back, and both launches' turns read back.
#[tokio::test]
async fn a_resumed_launch_places_what_came_before_its_first_turn_after_the_last() {
    use live_settings::{set_mode, start_with, stop, text};

    let workspace = WorkspaceGuard::new("trace-resumed");
    let store = workspace.memory().handle();
    for launch in 0..2 {
        let ((op_tx, mut event_rx, task, _), ..) =
            start_with("manual", vec![text("Done.")], None, Some(&workspace));
        if launch == 1 {
            let (reply, answer) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::LoadSession {
                    session_id: "s-1".to_string(),
                    reply,
                })
                .await
                .unwrap();
            answer.await.unwrap().unwrap();
            set_mode(&op_tx, "s-1", "auto").await;
        }
        live_settings::chat(&op_tx, "s-1").await;
        live_settings::until(&mut event_rx, live_settings::is_idle).await;
        stop(task).await;
    }
    let file = store.load_trace("s-1").await;
    let after = file
        .lines
        .iter()
        .find_map(|line| match &line.entry {
            capabilities_core::TraceEntry::After { body, .. } => Some(body.clone()),
            _ => None,
        })
        .expect("the change before the second launch's turn");
    assert_eq!(after["foreign"], serde_json::json!(true));
    let back = read_back(store.as_ref(), "s-1").await;
    let trace = back.trace();
    let first = &trace.turns[0];
    let setting = first
        .nodes
        .iter()
        .position(|node| matches!(node.kind, NodeKind::Setting(_)))
        .expect("drawn after the first turn");
    let end = first
        .nodes
        .iter()
        .position(|node| matches!(node.kind, NodeKind::End(_)))
        .unwrap();
    assert!(setting > end, "after its end");
    let mut ids: Vec<_> = trace
        .turns
        .iter()
        .flat_map(|turn| turn.nodes.iter().map(|node| node.id))
        .collect();
    let count = ids.len();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), count, "no two nodes share an id");
}

/// A turn stopped by esc while a call runs is saved with its marker and
/// keeps its record: the call stopped, the turn cancelled, as drawn.
#[tokio::test]
async fn a_cancelled_turn_keeps_its_record() {
    use live_settings::{start_with, stop, write_call};

    let workspace = WorkspaceGuard::new("trace-cancelled");
    let store = workspace.memory().handle();
    let release = Arc::new(tokio::sync::Notify::new());
    let ((op_tx, mut event_rx, task, _), ..) = start_with(
        "bypass",
        vec![write_call("c1")],
        Some(release.clone()),
        Some(&workspace),
    );
    let mut frontend = Transcript::new();
    frontend.begin(Some(UserMessage {
        text: "save it".to_string(),
        verb_len: None,
    }));
    live_settings::chat(&op_tx, "s-1").await;
    loop {
        let (event, _) = live_settings::until(&mut event_rx, |_| true).await;
        frontend.apply(&event);
        if matches!(event, AgentEvent::ToolStart { .. }) {
            op_tx.send(AgentOp::Cancel).await.unwrap();
        }
        if matches!(event, AgentEvent::TurnIdle) {
            break;
        }
    }
    release.notify_waiters();
    stop(task).await;
    let back = read_back(store.as_ref(), "s-1").await;
    assert_eq!(shape(&back.trace()), shape(&frontend.trace()));
    assert_eq!(
        back.trace().turns[0].outcome,
        crate::turn::trace::Outcome::Cancelled
    );
}
