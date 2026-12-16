//! The words of one failing reply of each op that answers with an error, as
//! the op sends them: whatever type carries the failure, a frontend shows
//! these words.

use super::*;

/// What `op` built around a fresh reply sends back.
async fn ask<T>(
    op_tx: &mpsc::Sender<AgentOp>,
    op: impl FnOnce(tokio::sync::oneshot::Sender<T>) -> AgentOp,
) -> T {
    let (reply, answer) = tokio::sync::oneshot::channel();
    op_tx.send(op(reply)).await.unwrap();
    answer.await.unwrap()
}

#[tokio::test]
async fn an_agent_with_no_memory_says_so_when_asked_for_an_id_or_a_compaction() {
    let (op_tx, _event_rx, agent_task) = test_agent().start();
    let reserved = ask(&op_tx, |reply| AgentOp::ReserveSessionId {
        cwd: ".".to_string(),
        reply,
    })
    .await;
    let compacted = ask(&op_tx, |reply| AgentOp::Compact {
        session_id: "20260101-none".to_string(),
        reply,
    })
    .await;
    assert_eq!(
        reserved,
        Err("session memory is unavailable: no memory capability is loaded".to_string())
    );
    assert_eq!(
        compacted,
        Err("compaction is unavailable: no compaction capability is loaded".to_string())
    );
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

#[tokio::test]
async fn a_model_on_no_provider_is_refused() {
    let (op_tx, _event_rx, agent_task) = test_agent().start();
    let model: ModelRef = "nowhere:some-model".parse().unwrap();
    let set = ask(&op_tx, |reply| AgentOp::SetModel {
        model,
        cfg: None,
        session_id: String::new(),
        reply,
    })
    .await;
    assert_eq!(
        set,
        Err(r#"no provider named "nowhere" is configured (configured: )"#.to_string())
    );
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

#[tokio::test]
async fn an_unknown_verb_and_thinking_with_no_off_switch_are_refused() {
    let (op_tx, _event_rx, agent_task) = test_agent().start();
    let slash = ask(&op_tx, |reply| AgentOp::Slash {
        session_id: String::new(),
        verb: "nonsense".to_string(),
        arg: String::new(),
        reply,
    })
    .await;
    let setting = ask(&op_tx, |reply| AgentOp::SetSessionSetting {
        session_id: String::new(),
        name: crate::THINKING_SETTING.to_string(),
        value: "off".to_string(),
        reply,
    })
    .await;
    assert!(
        matches!(&slash, Err(words) if words == "Unknown command: /nonsense"),
        "{slash:?}"
    );
    assert_eq!(
        setting,
        Err(
            "This engine has no independent thinking switch: lulu has not detected it yet or \
             has no recorded off switch for it. Use /effort to set how much it reasons."
                .to_string()
        )
    );
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}

#[tokio::test]
async fn a_session_that_is_gone_or_open_elsewhere_is_not_loaded() {
    let workspace = WorkspaceGuard::new("failed-loads");
    let (agent, _store) = workspace.agent_with_memory("ok", 128_000);
    // Another lulu process on the same store saved it and holds it.
    let other = workspace.memory().session_memory();
    let held = "20260101-held-elsewhere";
    other
        .save_transcript(held, &[Message::user("hi")], "text-test-model", ".")
        .await
        .unwrap();
    other
        .hold_session(held)
        .await
        .expect("the other process holds it");
    let (op_tx, _event_rx, agent_task) = agent.start();
    let gone = ask(&op_tx, |reply| AgentOp::LoadSession {
        session_id: "20260101-never-saved".to_string(),
        reply,
    })
    .await;
    let elsewhere = ask(&op_tx, |reply| AgentOp::LoadSession {
        session_id: held.to_string(),
        reply,
    })
    .await;
    assert_eq!(
        gone,
        Err("session not found: 20260101-never-saved".to_string())
    );
    assert_eq!(
        elsewhere,
        Err("This session is open in another lulu window or editor.".to_string())
    );
    agent_task.request_shutdown();
    agent_task.await.unwrap();
}
