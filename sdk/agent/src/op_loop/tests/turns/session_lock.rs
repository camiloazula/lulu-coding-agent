//! Session turn tests of the lock one agent holds on the session it writes.

use super::*;

fn busy(result: &Result<bool, capabilities_core::MemoryError>) -> bool {
    matches!(result, Err(capabilities_core::MemoryError::Busy(_)))
}

/// One agent writes a session (`docs/design/sessions.md`, "One agent writes a
/// session"): the agent holds one lock, the session it last reserved, opened
/// or ran a turn in, and a session another lulu process holds is neither
/// opened nor run here, in one set of words.
#[tokio::test]
async fn a_session_open_elsewhere_is_neither_opened_nor_run_and_moving_on_lets_go() {
    let workspace = WorkspaceGuard::new("writer-lock");
    let (agent, _store) = workspace.agent_with_memory("finished", 128_000);
    // Another lulu process on the same store.
    let other = workspace.memory().session_memory();
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let first = reserve(&op_tx, workspace.path()).await;
    assert!(chat_until_idle(&op_tx, &mut event_rx, &first, "one")
        .await
        .is_some());
    assert!(
        busy(&other.hold_session(&first).await),
        "the agent holds it"
    );

    // Reserving another moves the lock: the first is free.
    let second = reserve(&op_tx, workspace.path()).await;
    chat_until_idle(&op_tx, &mut event_rx, &second, "two").await;
    assert_eq!(other.hold_session(&first).await, Ok(true));
    other.let_go_sessions(None);

    // Opening the first moves it back.
    assert_eq!(load(&op_tx, &first).await, Ok(None));
    assert!(busy(&other.hold_session(&first).await));
    assert_eq!(other.hold_session(&second).await, Ok(true));

    // The second is open elsewhere now: not opened, not run, and the agent
    // keeps the first.
    assert_eq!(
        load(&op_tx, &second).await,
        Err(crate::present::session_open_elsewhere().to_string())
    );
    op_tx
        .send(AgentOp::Chat {
            session_id: second.clone(),
            text: "two".to_string(),
            images: Vec::new(),
        })
        .await
        .unwrap();
    let events = until_idle(&mut event_rx).await;
    assert!(
        events.iter().any(|event| matches!(
            event,
            AgentEvent::Error { source: AgentErrorSource::Agent, message }
                if message == crate::present::session_open_elsewhere()
        )),
        "{events:?}"
    );
    assert!(busy(&other.hold_session(&first).await));

    // A new session lets go of every lock the agent held.
    op_tx.send(AgentOp::NewSession).await.unwrap();
    tokio::time::timeout(std::time::Duration::from_secs(5), async {
        while !matches!(event_rx.recv().await, Some(AgentEvent::SessionCleared)) {}
    })
    .await
    .expect("the session is cleared");
    assert_eq!(other.hold_session(&first).await, Ok(true));
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// A session archived while another lulu holds it (an editor's thread just
/// archived) is refused there and stays in the archive; once free, the open
/// restores it and says so.
#[tokio::test]
async fn an_archived_session_open_elsewhere_is_refused_and_stays_archived() {
    let workspace = WorkspaceGuard::new("archived-elsewhere");
    let (agent, store) = workspace.agent_with_memory("ok", 128_000);
    let other = workspace.memory().session_memory();
    let id = "20260101-archived-elsewhere";
    other
        .save_transcript(
            id,
            &[Message::user("fix the bridge")],
            "text-test-model",
            ".",
        )
        .await
        .unwrap();
    // Saving took its lock: the other process holds it.
    assert_eq!(other.hold_session(id).await, Ok(false));
    store.set_archived(id, true).await.unwrap();
    let (op_tx, _event_rx, agent_task) = agent.start();

    assert_eq!(
        load(&op_tx, id).await,
        Err(crate::present::session_open_elsewhere().to_string())
    );
    assert!(
        store.session_meta(id).await.unwrap().archived,
        "a refused open takes nothing out of the archive"
    );
    // Free again, the open restores it and says so.
    other.let_go_sessions(None);
    assert_eq!(
        load(&op_tx, id).await,
        Ok(Some("Restored fix the bridge".to_string()))
    );
    assert!(!store.session_meta(id).await.unwrap().archived);
    assert!(
        busy(&other.hold_session(id).await),
        "and the agent holds it"
    );
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

/// ACP's one agent serves several threads: the lock moves with the thread a
/// turn runs in, a second memory can open the thread it moved off, and an
/// archived thread is let go once the next id is taken. A `ResetSession`
/// takes and lets go of nothing.
#[tokio::test]
async fn the_lock_moves_with_the_thread_a_turn_runs_in() {
    let workspace = WorkspaceGuard::new("lock-moves");
    let (agent, store) = workspace.agent_with_memory("finished", 128_000);
    let other = workspace.memory().session_memory();
    let (op_tx, mut event_rx, agent_task) = agent.start();
    let left = reserve(&op_tx, workspace.path()).await;
    chat_until_idle(&op_tx, &mut event_rx, &left, "left one").await;
    let right = reserve(&op_tx, workspace.path()).await;
    chat_until_idle(&op_tx, &mut event_rx, &right, "right one").await;

    for (turn, (now, before)) in [(&left, &right), (&right, &left), (&left, &right)]
        .into_iter()
        .enumerate()
    {
        chat_until_idle(&op_tx, &mut event_rx, now, &format!("turn {turn}")).await;
        assert!(busy(&other.hold_session(now).await), "turn {turn} holds it");
        // The thread it moved off opens in another process, and is let go.
        assert_eq!(other.hold_session(before).await, Ok(true));
        other.let_go_sessions(None);
    }

    // A boundary for the thread the agent left takes nothing back.
    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::ResetSession {
            session_id: right.clone(),
            reply,
        })
        .await
        .unwrap();
    answer.await.unwrap();
    assert!(busy(&other.hold_session(&left).await), "still the left one");
    assert_eq!(other.hold_session(&right).await, Ok(true));
    other.let_go_sessions(None);

    // `/archive` in the left thread: the archive mark, then the thread's
    // next id. Taking it lets go of the archived session.
    assert!(matches!(
        crate::sessions::archive(store.as_ref(), &left, false).await,
        crate::sessions::SessionChange::Archived(_)
    ));
    assert!(busy(&other.hold_session(&left).await));
    let next = reserve(&op_tx, workspace.path()).await;
    assert_eq!(other.hold_session(&left).await, Ok(true));
    assert!(busy(&other.hold_session(&next).await));
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}
