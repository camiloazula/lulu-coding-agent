//! `/sandbox` (§10): Settings › Capabilities on io, whose settings are the
//! sandbox's switches, or one of the forms that set a switch without the
//! sheet (`on`, `off`, `network off`, …). What each does and says is
//! `agent::commands::sandbox`'s, the same in every frontend; this module
//! writes the change through the TUI's writer and reloads the agent, as the
//! sheet's own flips do.

use agent::capability_rows::cap_id;
use agent::commands::sandbox::{self, Ask};
use agent::AgentOp;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::{self, PendingReplySender};
use crate::panels::SettingsTab;

use super::feedback::{error_msg, sys_msg};

/// `/sandbox` with whatever followed it.
pub(crate) async fn sandbox(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    arg: &str,
) {
    match sandbox::parse(arg) {
        Ask::Open => {
            let io = cap_id(agent::capabilities_core::sandbox::CAPABILITY);
            super::info::open(app, SettingsTab::Capabilities, Some(&io));
        }
        Ask::Set { key, on, said } => {
            let settings = &mut app.settings;
            agent::config_writer::apply_config_change(
                &mut settings.config,
                &mut settings.global_config,
                &settings.config_writer,
                |cfg| sandbox::apply(cfg, key, on),
            );
            let cfg = (*app.settings.config).clone();
            let _ = pending_reply::start_config_reload(
                app,
                op_tx,
                pending_tx,
                cfg,
                Some(said),
                None,
                Vec::new(),
            )
            .await;
        }
        Ask::Say(words) => sys_msg(app, words),
        Ask::Error(words) => error_msg(app, words),
    }
}
