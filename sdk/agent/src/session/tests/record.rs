//! What a turn did is kept with its session (trace PR 4): the session layer
//! writes each saved turn's record as its `TurnIdle` goes out, under the run
//! its messages carry, and a frontend that opens the session reads it back
//! into the trace its own reducer drew.

use super::*;
use crate::turn::trace::{NodeKind, Recorded, Trace};
use crate::turn::{Transcript, UserMessage};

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

/// A turn whose conversation is not saved (no session named) keeps no
/// record, and a session with no memory capability writes none.
#[tokio::test]
async fn a_turn_not_saved_keeps_no_record() {
    let workspace = WorkspaceGuard::new("trace-unsaved");
    let (agent, store) = workspace.agent_with_memory("an answer", 128_000);
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let mut frontend = Transcript::new();
    chat(&op_tx, &mut event_rx, &mut frontend, "", "nowhere").await;
    assert!(store.list_sessions(10).await.is_empty());
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}
