//! `/status` - workspace, model, and local configuration summary.

use crate::app::App;
use crate::panels::{ActivePanel, CommandResultPanel, CommandResultTone};
use engine::EngineOp;
use tokio::sync::mpsc;

pub(crate) async fn status(app: &mut App, op_tx: &mpsc::Sender<EngineOp>) {
    let (reply, response) = tokio::sync::oneshot::channel();
    if op_tx
        .send(EngineOp::StatusSnapshot { reply })
        .await
        .is_err()
    {
        show_error(app, "Status is unavailable because the engine stopped.");
        return;
    }
    let Ok(report) = response.await else {
        show_error(
            app,
            "Status is unavailable because the engine stopped responding.",
        );
        return;
    };

    let mut panel = CommandResultPanel::new("Status", CommandResultTone::Info)
        .with_section("Workspace", rows(report.workspace))
        .with_section("Model", rows(report.model));
    if !report.openai.is_empty() {
        panel = panel.with_section("OpenAI", rows(report.openai));
    }
    if !report.capabilities.is_empty() {
        panel = panel.with_section("Capabilities", rows(report.capabilities));
    }
    panel = panel.with_section("Checks", rows(report.checks));
    if report.warnings.is_empty() {
        panel = panel.with_note("No warnings - setup looks sound for this model.");
    } else {
        for warning in report.warnings {
            panel = panel.with_warning(warning);
        }
    }
    app.panel = ActivePanel::CommandResult(panel);
}

fn show_error(app: &mut App, message: &str) {
    app.panel = ActivePanel::CommandResult(
        CommandResultPanel::new("Status", CommandResultTone::Error).with_note(message),
    );
}

fn rows(rows: Vec<engine::StatusRow>) -> Vec<(String, String)> {
    rows.into_iter().map(|row| (row.field, row.value)).collect()
}
