//! Tests of the pending replies: what each reply does to the app when it lands.

use super::*;
use crate::app::App;
use crate::events::key_action::{submit_route, SubmitRoute};
use crate::events::senders::LoopSenders;
use agent::{AgentEvent, AgentOp};
use std::sync::Arc;

fn test_app() -> App {
    App::new(
        Some("openai:old".parse().unwrap()),
        Arc::new(crate::app::test_config()),
        Arc::new(crate::app::test_config()),
        None,
        Vec::new(),
    )
}

async fn deliver(app: &mut App, event: PendingReplyEvent) {
    let (op_tx, _op_rx) = mpsc::channel(8);
    let (pending_tx, _pending_rx) = mpsc::unbounded_channel();
    settle_pending_reply(app, event, &LoopSenders::for_test(&op_tx, &pending_tx)).await;
}

/// A session in bypass, a `/resume` load of `3fa2c1` started from it, and
/// the mode and the profile (not the default one) given to the loading
/// session while it loads.
async fn loading_from_a_bypass_session(
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
) -> App {
    use capability_permission::{Mode, MODE_SETTING};

    let mut app = test_app();
    app.session_id = Some("old".to_string());
    app.settings.session_permission_mode = Some(Mode::Bypass);
    let other = agent::config::Profile::ALL
        .into_iter()
        .find(|profile| *profile != app.profile())
        .expect("two profiles");
    start_session_load(
        &mut app,
        &LoopSenders::for_test(op_tx, pending_tx),
        "3fa2c1".to_string(),
    )
    .await;
    app.session_setting_changed("3fa2c1", MODE_SETTING, "auto");
    app.session_setting_changed("3fa2c1", agent::PROFILE_SETTING, other.as_str());
    app
}

/// Submit `text` as `enter` does: through the route a message takes.
fn submit_text(app: &mut App, text: &str) -> SubmitRoute {
    let route = submit_route(app, false);
    if route == SubmitRoute::Queue {
        app.turn
            .pending_user_msgs
            .push_back(crate::app::PendingMsg {
                text: text.to_string(),
                images: Vec::new(),
            });
    }
    route
}

async fn deliver_load(app: &mut App, result: Result<Option<String>, String>) {
    let generation = app
        .pending_reply
        .pending
        .expect("the load waits")
        .generation;
    deliver(
        app,
        PendingReplyEvent::new(
            generation,
            PendingReplyPayload::SessionLoad {
                session_id: "3fa2c1".to_string(),
                prompts: Vec::new(),
                saved: crate::scrollback::resume::Saved::default(),
                result: Ok(result.map_err(|words| restore_failed(&words))),
            },
        ),
    )
    .await;
}

/// Why an open failed when the session was archived and the store, saying
/// `words`, could not take it back out.
fn restore_failed(words: &str) -> SessionOpError {
    SessionOpError::Restore {
        error: agent::capabilities_core::MemoryError::Backend(words.to_string()),
    }
}

mod loaded;
mod pending_load;
mod replies;
