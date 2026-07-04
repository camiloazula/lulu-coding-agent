//! `/compact` slash command.

use engine::EngineOp;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::{self, PendingReplySender};

pub(crate) async fn compact(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    pending_tx: &PendingReplySender,
) {
    pending_reply::start_compact(app, op_tx, pending_tx).await;
}
