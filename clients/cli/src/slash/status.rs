//! `/status` - workspace, model, and local configuration summary.

use crate::app::App;
use crate::panels::{ActivePanel, StatusSheet};
use agent::AgentOp;
use tokio::sync::mpsc;

pub(crate) async fn status(app: &mut App, op_tx: &mpsc::Sender<AgentOp>) {
    let (reply, response) = tokio::sync::oneshot::channel();
    let session_id = app.conversation_id();
    if op_tx
        .send(AgentOp::StatusSnapshot { session_id, reply })
        .await
        .is_err()
    {
        show_error(app, "Status is unavailable because the agent stopped.");
        return;
    }
    let Ok(report) = response.await else {
        show_error(
            app,
            "Status is unavailable because the agent stopped responding.",
        );
        return;
    };

    app.panel = ActivePanel::Status(StatusSheet::new(report));
}

fn show_error(app: &mut App, message: &str) {
    app.panel = ActivePanel::Status(StatusSheet::unavailable(message));
}
