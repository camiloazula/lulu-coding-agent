//! `/context` slash command — opens the read-only context-window usage panel.
//!
//! Fetches a [`ContextBreakdown`](agent::ContextBreakdown) from the agent (it
//! owns the live history, system prompt, and tool schemas) and hands it to
//! [`ContextSheet`](crate::panels::context::ContextSheet), which
//! shows the usage breakdown below the input. The window itself is a
//! per-model setting changed from `/model` by opening the selected model's
//! settings (`context_window`).

use crate::app::App;
use crate::events::pending_reply::{self};
use crate::events::senders::LoopSenders;

pub(crate) async fn context(app: &mut App, senders: &LoopSenders) {
    pending_reply::start_context_report(app, senders).await;
}
