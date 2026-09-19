//! `/context` slash command — opens the read-only context-window usage panel.
//!
//! Fetches a [`ContextBreakdown`](engine::ContextBreakdown) from the engine (it
//! owns the live history, system prompt, and tool schemas) and hands it to
//! [`ContextPanel`](crate::panels::context::ContextPanel), which
//! renders the usage breakdown beneath the input bar. The window itself is a
//! per-model setting changed from `/model` by opening the selected model's
//! settings (`context_window`).

use engine::EngineOp;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::{self, PendingReplySender};

pub(crate) async fn context(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    pending_tx: &PendingReplySender,
) {
    pending_reply::start_context_report(app, op_tx, pending_tx).await;
}
