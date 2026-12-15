//! Live-settings tests of the effort: per session, in `/status`, and in a running turn.

use super::*;

/// Two sessions of one agent keep their own reasoning effort and thinking
/// switch: each request carries its session's level while thinking is on,
/// `Off` while it is off (the level kept and back when it is turned on),
/// and a level the model's provider does not accept (`off` among them,
/// which is not a level) is rejected.
#[tokio::test]
async fn two_sessions_in_one_agent_keep_their_own_effort() {
    let ((op_tx, mut event_rx, task, _runs), seen) = start_recording(
        "manual",
        vec![text("a"), text("b"), text("b off"), text("b again")],
        None,
    );
    assert_eq!(
        set_setting(&op_tx, "session-a", "effort", "HIGH").await,
        Ok("high".to_string())
    );
    assert!(
        set_setting(&op_tx, "session-b", "effort", "max")
            .await
            .is_err_and(|reason| reason.contains("xhigh")),
        "`max` is Anthropic's; the reason lists OpenAI's levels"
    );

    chat(&op_tx, "session-a").await;
    until(&mut event_rx, is_idle).await;
    chat(&op_tx, "session-b").await;
    until(&mut event_rx, is_idle).await;
    assert!(
        set_setting(&op_tx, "session-b", "effort", "off")
            .await
            .is_err(),
        "`off` is not an effort level"
    );
    assert_eq!(
        set_setting(&op_tx, "session-b", "thinking", "off").await,
        Ok("off".to_string())
    );
    chat(&op_tx, "session-b").await;
    until(&mut event_rx, is_idle).await;
    // `/effort` while thinking is off is stored; turning thinking on
    // restores it.
    set_setting(&op_tx, "session-b", "effort", "high")
        .await
        .unwrap();
    set_setting(&op_tx, "session-b", "thinking", "on")
        .await
        .unwrap();
    chat(&op_tx, "session-b").await;
    until(&mut event_rx, is_idle).await;

    assert_eq!(
        efforts(&seen),
        vec![
            Some(model::Reasoning::Effort("high".into())),
            Some(model::Reasoning::Effort("low".into())),
            Some(model::Reasoning::Off),
            Some(model::Reasoning::Effort("high".into())),
        ],
        "a's own level, b's default, b's thinking off, then b's stored level back"
    );
    stop(task).await;
}

/// The `reasoning` row of `session_id`'s `/status` snapshot.
async fn status_reasoning(op_tx: &mpsc::Sender<AgentOp>, session_id: &str) -> String {
    let (reply, report) = tokio::sync::oneshot::channel();
    op_tx
        .send(AgentOp::StatusSnapshot {
            session_id: session_id.to_string(),
            reply,
        })
        .await
        .unwrap();
    report
        .await
        .unwrap()
        .capabilities
        .into_iter()
        .find(|row| row.field == "reasoning")
        .map(|row| row.value)
        .expect("a model with a provider has a reasoning row")
}

/// `/status` shows the session's own reasoning effort, not the
/// configured default: the TUI's snapshot and the headless `/status` slash
/// ACP runs both read the session they name.
#[tokio::test]
async fn status_shows_the_sessions_own_effort() {
    let ((op_tx, _event_rx, task, _runs), _seen) = start_recording("manual", vec![], None);
    assert_eq!(
        set_setting(&op_tx, "session-a", "effort", "high").await,
        Ok("high".to_string())
    );

    // This engine has an off switch, so the row says thinking and effort in the
    // words every frontend uses.
    assert_eq!(
        status_reasoning(&op_tx, "session-a").await,
        "Thinking: on · Effort: high"
    );
    assert_eq!(
        status_reasoning(&op_tx, "session-b").await,
        "Thinking: on · Effort: low"
    );
    assert_eq!(
        status_reasoning(&op_tx, "").await,
        "Thinking: on · Effort: low"
    );
    assert_eq!(
        set_setting(&op_tx, "session-a", "thinking", "off").await,
        Ok("off".to_string())
    );
    assert_eq!(
        status_reasoning(&op_tx, "session-a").await,
        "Thinking: off",
        "the effort is kept but has none to show"
    );

    let slash_status = |session_id: &str| {
        let (reply, answer) = tokio::sync::oneshot::channel();
        let op = AgentOp::Slash {
            session_id: session_id.to_string(),
            verb: "status".to_string(),
            arg: String::new(),
            reply,
        };
        let op_tx = op_tx.clone();
        async move {
            op_tx.send(op).await.unwrap();
            match answer.await.unwrap() {
                Ok(capabilities_core::SlashOutcome::SysMsg(text)) => text,
                other => panic!("`/status` answers with a message, got {other:?}"),
            }
        }
    };
    assert!(slash_status("session-a")
        .await
        .contains("| reasoning | Thinking: off |"));
    assert!(slash_status("session-b")
        .await
        .contains("| reasoning | Thinking: on · Effort: low |"));
    stop(task).await;
}

/// A running turn switched to a new effort sends it on its
/// very next model request. The first request's write is held open while
/// the level changes; the request after it carries the new level.
#[tokio::test]
async fn a_running_turn_switched_to_a_new_effort_sends_it_on_its_next_request() {
    let release = Arc::new(Notify::new());
    let ((op_tx, mut event_rx, task, runs), seen) = start_recording(
        "bypass",
        vec![write_call("c1"), text("done")],
        Some(release.clone()),
    );
    chat(&op_tx, "s-1").await;
    until(
        &mut event_rx,
        |event| matches!(event, AgentEvent::ToolStart { call_id, .. } if call_id == "c1"),
    )
    .await;
    assert_eq!(
        set_setting(&op_tx, "s-1", "effort", "xhigh").await,
        Ok("xhigh".to_string())
    );
    let (changed, _) = until(&mut event_rx, |event| {
        matches!(event, AgentEvent::SessionSettingChanged { .. })
    })
    .await;
    assert!(matches!(
        changed,
        AgentEvent::SessionSettingChanged { session_id, name, value, .. }
            if session_id == "s-1" && name == "effort" && value == "xhigh"
    ));
    release.notify_one();
    until(&mut event_rx, is_idle).await;

    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert_eq!(
        efforts(&seen),
        vec![
            Some(model::Reasoning::Effort("low".into())),
            Some(model::Reasoning::Effort("xhigh".into())),
        ]
    );
    stop(task).await;
}
