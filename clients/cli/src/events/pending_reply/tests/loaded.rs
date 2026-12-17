//! Pending-reply tests of an aside's answer and of a loaded session: its notice, turns and queue.

use super::*;
use crate::events::senders::LoopSenders;

/// An aside's answer lands on its card by id, with no pending slot
/// involved: one held by a model change neither blocks it nor is
/// touched by it, and the stale-reply check never sees it.
#[tokio::test]
async fn an_aside_answer_settles_its_card_beside_a_pending_operation() {
    use agent::aside::AsideStatus;

    let mut app = test_app();
    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::ModelChange)
        .unwrap();
    let id = app.open_aside("why?");
    // Both counters are at 1: the number alone cannot tell the two
    // apart, so the payload has to.
    assert_eq!(id, generation);

    deliver(
        &mut app,
        PendingReplyEvent::new(
            id,
            PendingReplyPayload::Aside {
                result: Ok("Because.".to_string()),
            },
        ),
    )
    .await;

    assert_eq!(
        app.aside.card().map(|aside| aside.status.clone()),
        Some(AsideStatus::Answered("Because.".to_string()))
    );
    assert_eq!(
        app.pending_reply.pending.map(|pending| pending.generation),
        Some(generation),
        "the model change is still pending"
    );
    assert!(
        !app.conversation
            .transcript
            .pending_blocks
            .iter()
            .any(|block| matches!(
                block,
                crate::turn::TurnBlock::System { .. } | crate::turn::TurnBlock::Error { .. }
            )),
        "no stale-reply notice"
    );
}

/// A loaded session closes the aside card: it was about the conversation
/// the TUI is leaving (§9.17).
#[tokio::test]
async fn a_loaded_session_closes_the_aside() {
    let mut app = test_app();
    app.open_aside("about the old one?");
    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::SessionLoad)
        .unwrap();

    deliver(
        &mut app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::SessionLoad {
                session_id: "3fa2c1".to_string(),
                prompts: Vec::new(),
                saved: crate::scrollback::resume::Saved::default(),
                result: Ok(Ok(None)),
            },
        ),
    )
    .await;

    assert_eq!(app.session_id.as_deref(), Some("3fa2c1"));
    assert!(!app.aside.is_open());
}

/// The agent takes an archived session out of the archive when it loads
/// it, and the reply carries the words: the TUI says them after the load
/// notice; a failed load says none.
#[tokio::test]
async fn a_loaded_archived_session_says_it_was_restored() {
    let mut app = test_app();
    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::SessionLoad)
        .unwrap();
    deliver_to(&mut app, generation, Err("gone".to_string())).await;
    let said = |app: &App| -> Vec<String> {
        app.conversation
            .transcript
            .pending_blocks
            .iter()
            .filter_map(|block| match block {
                crate::turn::TurnBlock::System { text } => Some(text.clone()),
                _ => None,
            })
            .collect()
    };
    assert!(!said(&app).iter().any(|text| text.starts_with("Restored")));

    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::SessionLoad)
        .unwrap();
    deliver_to(
        &mut app,
        generation,
        Ok(Some("Restored fix the bridge".to_string())),
    )
    .await;
    assert!(
        said(&app).contains(&"Restored fix the bridge".to_string()),
        "{:?}",
        said(&app)
    );
}

async fn deliver_to(app: &mut App, generation: u64, result: Result<Option<String>, String>) {
    deliver(
        app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::SessionLoad {
                session_id: "3fa2c1".to_string(),
                prompts: Vec::new(),
                saved: crate::scrollback::resume::Saved::default(),
                result: Ok(result.map_err(SessionOpError::Restore)),
            },
        ),
    )
    .await;
}

/// A loaded session leaves its notice, in the words of
/// `agent::present`.
#[tokio::test]
async fn a_loaded_session_leaves_its_notice() {
    let mut app = test_app();
    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::SessionLoad)
        .unwrap();

    deliver(
        &mut app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::SessionLoad {
                session_id: "3fa2c1".to_string(),
                prompts: Vec::new(),
                saved: crate::scrollback::resume::Saved::default(),
                result: Ok(Ok(None)),
            },
        ),
    )
    .await;

    let said = agent::present::session_loaded("3fa2c1");
    assert!(
        app.conversation
            .transcript
            .pending_blocks
            .iter()
            .any(|block| matches!(block, crate::turn::TurnBlock::System { text } if *text == said)),
        "{:?}",
        app.conversation.transcript.pending_blocks
    );
}

/// A loaded session replaces the conversation the reducer held: `/copy`,
/// `/copy N` and the detail view read the session loaded, not the one
/// left. A load that fails leaves the conversation as it was.
#[tokio::test]
async fn a_loaded_session_leaves_none_of_the_one_left_in_the_reducer() {
    let mut app = test_app();
    app.conversation
        .transcript
        .replay_saved("first?".to_string(), "One.".to_string());
    let transcript = &mut app.conversation.transcript;
    transcript.begin(Some(agent::turn::UserMessage {
        text: "second?".to_string(),
        verb_len: None,
    }));
    let args = serde_json::json!({ "command": "ls" });
    for event in [
        AgentEvent::ToolStart {
            name: "bash".to_string(),
            label: agent::capabilities_core::tool_label("bash", &args),
            args: args.clone(),
            call_id: "b1".to_string(),
        },
        AgentEvent::ToolEnd {
            call_id: "b1".to_string(),
            result: r#"{"code":"ok","data":{"stdout":"a.rs"}}"#.to_string(),
            held: None,
        },
        AgentEvent::TextDelta {
            data: "Two.".to_string(),
        },
        AgentEvent::TurnIdle,
    ] {
        transcript.apply(&event);
    }
    assert_eq!(app.conversation.transcript.answer_count(), 2);
    assert!(app.open_detail(), "the step the conversation left ran");

    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::SessionLoad)
        .unwrap();
    deliver_to(&mut app, generation, Err("gone".to_string())).await;
    assert_eq!(
        app.conversation.transcript.answer_count(),
        2,
        "a load that failed keeps the conversation"
    );

    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::SessionLoad)
        .unwrap();
    assert!(app.detail.is_some(), "a load that failed keeps the view");
    deliver_to(&mut app, generation, Ok(None)).await;
    assert!(app.detail.is_none(), "its steps are gone");
    assert!(!app.open_detail(), "and none is left to open");
    let transcript = &app.conversation.transcript;
    assert_eq!(transcript.reply(), "");
    assert_eq!(transcript.answer_count(), 0);
    assert!(transcript.turns().is_empty());
    assert!(matches!(
        agent::commands::plan::copy("2", transcript),
        agent::commands::plan::CopyAsk::Notice(_)
    ));
    assert!(matches!(
        agent::commands::plan::copy("", transcript),
        agent::commands::plan::CopyAsk::Notice(_)
    ));
}

/// A loaded session prints its turns under the load's notice, and the
/// reducer holds them in place of the conversation left: `/copy` takes
/// the loaded session's last answer. A load that fails prints none.
#[tokio::test]
async fn a_loaded_session_prints_its_turns_under_its_notice() {
    let saved = || crate::scrollback::resume::Saved {
        messages: vec![
            agent::model::Message::user("first?"),
            agent::model::Message::assistant_text("One."),
            agent::model::Message::user("second?"),
            agent::model::Message::assistant_text("Two."),
        ],
        recorded: agent::turn::trace::Recorded::default(),
    };
    let mut app = test_app();
    app.conversation
        .transcript
        .replay_saved("left behind?".to_string(), "Gone.".to_string());
    let load = |result| PendingReplyPayload::SessionLoad {
        session_id: "3fa2c1".to_string(),
        prompts: Vec::new(),
        saved: saved(),
        result: Ok(result),
    };

    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::SessionLoad)
        .unwrap();
    deliver(
        &mut app,
        PendingReplyEvent::new(
            generation,
            load(Err(SessionOpError::Restore("gone".to_string()))),
        ),
    )
    .await;
    assert_eq!(
        app.conversation.transcript.answer_back(1).as_deref(),
        Some("Gone.")
    );

    let generation = app
        .begin_agent_reply(PendingAgentReplyKind::SessionLoad)
        .unwrap();
    deliver(&mut app, PendingReplyEvent::new(generation, load(Ok(None)))).await;
    let rows: Vec<String> = crate::scrollback::pending_lines(&mut app, 80)
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .collect();
    let notice = rows
        .iter()
        .position(|row| row.ends_with("Session loaded: 3fa2c1."))
        .unwrap_or_else(|| panic!("{rows:#?}"));
    let first = rows.iter().position(|row| row == "  ▌ first?").unwrap();
    let second = rows.iter().position(|row| row == "  ▌ second?").unwrap();
    assert!(notice < first && first < second, "{rows:#?}");
    assert!(!rows.iter().any(|row| row.contains("left behind")));
    let transcript = &app.conversation.transcript;
    assert_eq!(transcript.answer_back(1).as_deref(), Some("Two."));
    assert_eq!(transcript.answer_count(), 2);
}

/// A message queued while a load was pending is not part of the
/// conversation the load replaces: it goes out under the session loaded.
#[tokio::test]
async fn a_loaded_session_keeps_the_messages_queued_for_it() {
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let mut app = loading_from_a_bypass_session(&op_tx, &pending_tx).await;
    let _load = op_rx.recv().await;
    app.conversation
        .transcript
        .replay_saved("first?".to_string(), "One.".to_string());
    submit_text(&mut app, "hello");

    deliver_load(&mut app, Ok(None)).await;
    assert_eq!(app.conversation.transcript.answer_count(), 0);
    assert_eq!(app.turn.pending_user_msgs.len(), 1, "still queued");
}

/// A setting changed while a `/resume` load is pending lands on the
/// session being loaded: the op names it (no fresh id is reserved),
/// what the agent confirms for it is kept, and the loaded session shows
/// it once the load lands, not the configured default.
#[tokio::test]
async fn a_setting_during_a_pending_load_lands_on_the_loaded_session() {
    use capability_permission::Mode;

    let mut app = test_app();
    app.session_id = Some("old".to_string());
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    start_session_load(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "3fa2c1".to_string(),
    )
    .await;
    assert!(matches!(
        op_rx.recv().await,
        Some(AgentOp::LoadSession { session_id, .. }) if session_id == "3fa2c1"
    ));

    assert!(app.request_permission_mode(&op_tx, Mode::Bypass).await);
    let Some(AgentOp::SetSessionSetting {
        session_id, value, ..
    }) = op_rx.recv().await
    else {
        panic!("a setting op, and no reservation");
    };
    assert_eq!(session_id, "3fa2c1", "the session being loaded");
    assert_eq!(value, "bypass");
    // The agent confirms it for the loading session before the load's
    // reply is handled; the old session's view is untouched.
    app.session_setting_changed("3fa2c1", capability_permission::MODE_SETTING, "bypass");
    assert_eq!(app.settings.session_permission_mode, None);
    // What the screen shows follows the session the agent will use.
    assert_eq!(app.permission_mode(), Mode::Bypass);

    let generation = app
        .pending_reply
        .pending
        .expect("the load waits")
        .generation;
    deliver(
        &mut app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::SessionLoad {
                session_id: "3fa2c1".to_string(),
                prompts: Vec::new(),
                saved: crate::scrollback::resume::Saved::default(),
                result: Ok(Ok(None)),
            },
        ),
    )
    .await;

    assert_eq!(app.session_id.as_deref(), Some("3fa2c1"));
    assert_eq!(app.settings.session_permission_mode, Some(Mode::Bypass));
    assert!(app.pending_reply.loading.is_none());
}
