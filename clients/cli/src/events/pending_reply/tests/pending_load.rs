//! Pending-reply tests of a load in flight: messages sent or kept, a failed load, a load let go.

use super::*;
use crate::events::senders::LoopSenders;

/// A message submitted while a `/resume` load is pending is queued, not
/// sent, and goes out under the session it loaded once the load lands;
/// meanwhile the screen shows that session's settings, not the old one's.
#[tokio::test]
async fn a_message_during_a_pending_load_is_sent_under_the_loaded_session() {
    use capability_permission::Mode;

    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let mut app = loading_from_a_bypass_session(&op_tx, &pending_tx).await;
    let _load = op_rx.recv().await;
    let default_profile = test_app().profile();

    assert_eq!(submit_text(&mut app, "hello"), SubmitRoute::Queue);
    assert!(!crate::events::can_dispatch_queued_turn(&app), "held");
    assert_eq!(app.permission_mode(), Mode::Auto, "the loading session's");
    assert_ne!(app.profile(), default_profile, "the loading session's");

    deliver_load(&mut app, Ok(None)).await;
    assert!(crate::events::can_dispatch_queued_turn(&app));
    assert_eq!(app.permission_mode(), Mode::Auto);
    assert_ne!(app.profile(), default_profile);

    let message = app.turn.pending_user_msgs.pop_front().expect("queued");
    let (local_tx, _local_rx) = mpsc::unbounded_channel();
    crate::events::submit::submit_input(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx).with_local(&local_tx),
        message.text,
        message.images,
    )
    .await;
    assert!(matches!(
        op_rx.recv().await,
        Some(AgentOp::Chat { session_id, .. }) if session_id == "3fa2c1"
    ));
}

/// A load that fails sends none of the messages queued for it: they
/// would run under the old session, which the screen no longer named.
/// Their text goes back in the input, and the old session's settings
/// show again.
#[tokio::test]
async fn a_failed_load_sends_none_of_its_queued_messages() {
    use capability_permission::Mode;

    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let mut app = loading_from_a_bypass_session(&op_tx, &pending_tx).await;
    let _load = op_rx.recv().await;
    submit_text(&mut app, "delete the build dir");
    submit_text(&mut app, "then rebuild");

    deliver_load(&mut app, Err("no such session".to_string())).await;
    assert!(app.turn.pending_user_msgs.is_empty(), "nothing to send");
    assert_eq!(
        app.composer.input_buf,
        "delete the build dir\n\nthen rebuild"
    );
    assert!(app.conversation.transcript.pending_blocks.iter().any(|block| matches!(
        block,
        crate::turn::TurnBlock::Error { text }
            if text == "The 2 queued messages were not sent: the session did not load; they are back in the input."
    )));
    assert_eq!(app.session_id.as_deref(), Some("old"));
    assert_eq!(app.permission_mode(), Mode::Bypass);
    assert_eq!(app.profile(), test_app().profile(), "the old session's");
    assert!(op_rx.try_recv().is_err(), "no turn was sent");
}

/// A queued message returned by a failed load keeps its image: the chip
/// in the input names it again, so the next submit sends it.
#[tokio::test]
async fn a_failed_load_returns_a_queued_messages_image() {
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let mut app = loading_from_a_bypass_session(&op_tx, &pending_tx).await;
    let _load = op_rx.recv().await;
    let image = agent::Part::Image {
        media_type: "image/png".into(),
        data: "AAAA".into(),
    };
    app.turn
        .pending_user_msgs
        .push_back(crate::app::PendingMsg {
            text: "what is wrong here [Image #3]".to_string(),
            images: vec![image.clone()],
        });

    deliver_load(&mut app, Err("no such session".to_string())).await;
    let text = app.composer.input_buf.clone();
    assert_eq!(text, "what is wrong here [Image #3]");
    assert!(matches!(
        app.take_attachments_for(&text).as_slice(),
        [agent::Part::Image { data, .. }] if &**data == "AAAA"
    ));
}

/// With other text in the input, a failed load's queued message goes to
/// the input history, and its image stays with it: `↑` brings the text
/// back with its chip, and the next submit sends the image.
#[tokio::test]
async fn a_failed_loads_image_stays_with_its_history_entry() {
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let mut app = loading_from_a_bypass_session(&op_tx, &pending_tx).await;
    let _load = op_rx.recv().await;
    let image = agent::Part::Image {
        media_type: "image/png".into(),
        data: "AAAA".into(),
    };
    app.turn
        .pending_user_msgs
        .push_back(crate::app::PendingMsg {
            text: "what is wrong here [Image #3]".to_string(),
            images: vec![image],
        });
    app.composer.input_buf = "something else".to_string();

    deliver_load(&mut app, Err("no such session".to_string())).await;
    assert_eq!(app.composer.input_buf, "something else", "the draft stays");
    assert!(app.composer.attachments.is_empty());
    let error = last_error(&app);
    assert_eq!(
        error,
        "The queued message was not sent: the session did not load, and its images are kept with its history entry (↑)."
    );

    app.history_up();
    assert_eq!(app.composer.input_buf, "what is wrong here [Image #3]");
    let text = app.composer.input_buf.clone();
    assert!(matches!(
        app.take_attachments_for(&text).as_slice(),
        [agent::Part::Image { data, .. }] if &**data == "AAAA"
    ));
}

/// Several queued messages with text in the input: the error says
/// "entries", and "some of their images" when only some could not be kept.
#[tokio::test]
async fn a_failed_load_says_which_images_it_kept() {
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let mut app = loading_from_a_bypass_session(&op_tx, &pending_tx).await;
    let _load = op_rx.recv().await;
    let image = || agent::Part::Image {
        media_type: "image/png".into(),
        data: "AAAA".into(),
    };
    app.turn
        .pending_user_msgs
        .push_back(crate::app::PendingMsg {
            text: "first [Image #1]".to_string(),
            images: vec![image()],
        });
    app.turn
        .pending_user_msgs
        .push_back(crate::app::PendingMsg {
            text: "second [Image #2]".to_string(),
            images: vec![image()],
        });
    app.composer.input_buf = "something else".to_string();
    deliver_load(&mut app, Err("no such session".to_string())).await;
    let error = last_error(&app);
    assert_eq!(
        error,
        "The 2 queued messages were not sent: the session did not load, and their images are kept with their history entries (↑)."
    );

    // One message whose chips and images do not pair up loses its images.
    app.turn
        .pending_user_msgs
        .push_back(crate::app::PendingMsg {
            text: "third [Image #3]".to_string(),
            images: vec![image()],
        });
    app.turn
        .pending_user_msgs
        .push_back(crate::app::PendingMsg {
            text: "fourth, two images [Image #4]".to_string(),
            images: vec![image(), image()],
        });
    complete::return_queued_messages(&mut app);
    assert_eq!(
        last_error(&app),
        "The 2 queued messages were not sent: the session did not load, and some of their images were lost."
    );
}

fn last_error(app: &App) -> String {
    app.conversation
        .transcript
        .pending_blocks
        .iter()
        .rev()
        .find_map(|block| match block {
            crate::turn::TurnBlock::Error { text } => Some(text.clone()),
            _ => None,
        })
        .expect("an error was said")
}

/// A load the screen let go of (`/clear` while it was pending) holds
/// nothing: a message waits for its reply as for any other operation.
#[tokio::test]
async fn a_load_let_go_of_holds_no_message() {
    let (op_tx, _op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    let mut app = loading_from_a_bypass_session(&op_tx, &pending_tx).await;
    app.invalidate_pending_agent_reply();
    assert_eq!(
        submit_text(&mut app, "hello"),
        SubmitRoute::Refuse(PendingAgentReplyKind::SessionLoad)
    );
    assert!(app.turn.pending_user_msgs.is_empty());
}

/// Mid-turn the agent defers a load but applies a setting at once, so
/// a setting changed then stays with the running session.
#[tokio::test]
async fn a_setting_mid_turn_stays_with_the_running_session() {
    use capability_permission::Mode;

    let mut app = test_app();
    app.session_id = Some("old".to_string());
    app.start_stream();
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    start_session_load(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "3fa2c1".to_string(),
    )
    .await;
    let _load = op_rx.recv().await;

    assert!(app.request_permission_mode(&op_tx, Mode::Manual).await);
    let Some(AgentOp::SetSessionSetting { session_id, .. }) = op_rx.recv().await else {
        panic!("a setting op");
    };
    assert_eq!(session_id, "old", "the running session");
}

/// `/resume` of the current session mid-turn, then a mode change: the
/// change is the running session's and shows at once; nothing is kept
/// for the load to replay.
#[tokio::test]
async fn a_mid_turn_change_shows_even_when_the_load_names_the_same_session() {
    use capability_permission::Mode;

    let mut app = test_app();
    app.session_id = Some("same".to_string());
    app.start_stream();
    let (op_tx, _op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    start_session_load(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "same".to_string(),
    )
    .await;
    app.session_setting_changed("same", capability_permission::MODE_SETTING, "manual");
    assert_eq!(app.settings.session_permission_mode, Some(Mode::Manual));
    assert!(app
        .pending_reply
        .loading
        .as_ref()
        .is_some_and(|loading| loading.settings.is_empty()));
}

/// `/resume` leaves a session: once the load lands the agent is asked to
/// end the session left (its state with it), which
/// the load itself does not. A load that fails leaves it alone.
#[tokio::test]
async fn resuming_ends_the_session_left_once_the_load_lands() {
    let mut app = test_app();
    app.session_id = Some("old".to_string());
    let (op_tx, mut op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    for (result, ended) in [
        (Err("no such session".to_string()), false),
        (Ok(None), true),
    ] {
        start_session_load(
            &mut app,
            &LoopSenders::for_test(&op_tx, &pending_tx),
            "3fa2c1".to_string(),
        )
        .await;
        assert!(matches!(
            op_rx.recv().await,
            Some(AgentOp::LoadSession { .. })
        ));
        let generation = app.pending_reply.pending.expect("pending").generation;
        let event = PendingReplyEvent::new(
            generation,
            PendingReplyPayload::SessionLoad {
                session_id: "3fa2c1".to_string(),
                prompts: Vec::new(),
                saved: crate::scrollback::resume::Saved::default(),
                result: Ok(result.map_err(SessionOpError::Restore)),
            },
        );
        settle_pending_reply(&mut app, event, &LoopSenders::for_test(&op_tx, &pending_tx)).await;
        let reset = op_rx.try_recv();
        if ended {
            assert!(
                matches!(&reset, Ok(AgentOp::ResetSession { session_id, .. }) if session_id == "old"),
                "the session left is ended: {:?}",
                reset.is_ok()
            );
        } else {
            assert!(reset.is_err(), "a failed load ends nothing");
        }
    }
    // Loading the session already in use ends nothing.
    start_session_load(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "3fa2c1".to_string(),
    )
    .await;
    let _load = op_rx.recv().await;
    let generation = app.pending_reply.pending.expect("pending").generation;
    let event = PendingReplyEvent::new(
        generation,
        PendingReplyPayload::SessionLoad {
            session_id: "3fa2c1".to_string(),
            prompts: Vec::new(),
            saved: crate::scrollback::resume::Saved::default(),
            result: Ok(Ok(None)),
        },
    );
    settle_pending_reply(&mut app, event, &LoopSenders::for_test(&op_tx, &pending_tx)).await;
    assert!(op_rx.try_recv().is_err());
}

/// A load whose reply no longer lands switches to nothing: `/clear`
/// (an invalidated wait) forgets it, and a late reply for another load
/// leaves the pending one's record alone.
#[tokio::test]
async fn a_load_that_no_longer_lands_is_forgotten() {
    let mut app = test_app();
    let (op_tx, _op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    start_session_load(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "a".to_string(),
    )
    .await;
    let stale = app.pending_reply.pending.expect("pending").generation;
    app.invalidate_pending_agent_reply();
    assert!(app.pending_reply.loading.is_none());

    // A second load, then the first's late reply.
    app.finish_agent_reply(stale, PendingAgentReplyKind::SessionLoad);
    start_session_load(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "b".to_string(),
    )
    .await;
    deliver(
        &mut app,
        PendingReplyEvent::new(
            stale,
            PendingReplyPayload::SessionLoad {
                session_id: "a".to_string(),
                prompts: Vec::new(),
                saved: crate::scrollback::resume::Saved::default(),
                result: Ok(Ok(None)),
            },
        ),
    )
    .await;
    assert_eq!(
        app.pending_reply
            .loading
            .as_ref()
            .map(|loading| loading.id.as_str()),
        Some("b")
    );
}

/// A load that fails after a setting was changed for it says the setting
/// did not apply: its notice had said "for this session".
#[tokio::test]
async fn a_failed_load_says_its_settings_did_not_apply() {
    let mut app = test_app();
    app.session_id = Some("old".to_string());
    let (op_tx, _op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    start_session_load(
        &mut app,
        &LoopSenders::for_test(&op_tx, &pending_tx),
        "3fa2c1".to_string(),
    )
    .await;
    app.session_setting_changed("3fa2c1", capability_permission::MODE_SETTING, "bypass");
    let generation = app.pending_reply.pending.expect("pending").generation;
    deliver(
        &mut app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::SessionLoad {
                session_id: "3fa2c1".to_string(),
                prompts: Vec::new(),
                saved: crate::scrollback::resume::Saved::default(),
                result: Ok(Err(SessionOpError::Restore("no such session".to_string()))),
            },
        ),
    )
    .await;
    assert_eq!(app.session_id.as_deref(), Some("old"));
    assert_eq!(app.settings.session_permission_mode, None);
    assert!(
        app.conversation
            .transcript
            .pending_blocks
            .iter()
            .any(|block| matches!(
                block,
                crate::turn::TurnBlock::Error { text } if text.contains("did not apply")
            )),
        "{:?}",
        app.conversation.transcript.pending_blocks
    );
}
