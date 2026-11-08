//! `/plugins`: the plugins' list, or one of the forms that manage a plugin:
//! `reload`, `on` and `off <name>`, `trust` and `untrust <name>`, and
//! `remove <name>` (it asks first). What each does and says is the plugins
//! capability's (`capability_plugins::ops`), the same in every frontend; this
//! module writes the config change through the TUI's writer and reloads the
//! agent, as the `/skills` forms do, so the plugin's hooks, skills and servers
//! follow in the same step.

use agent::AgentOp;
use lulu_sdk::capabilities::plugins::ops::{self, Change, Place, Removal, Step};
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::{self, PendingReplySender};

use super::feedback::error_msg;

/// Where a form acts: the config the TUI holds, the session's profile and
/// the agent's workspace folders.
fn place(app: &App) -> Place<'_> {
    Place {
        config: &app.settings.config,
        profile: app.profile(),
        workspace_dirs: &app.settings.workspace_dirs,
        skill_names: Some(capability_skills::skill_names),
    }
}

/// `/plugins` with whatever followed it.
pub(crate) async fn plugins(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    arg: &str,
) {
    let step = ops::run(ops::parse(arg), &place(app));
    follow(app, op_tx, pending_tx, step).await;
}

/// The question was answered yes: remove the plugin it named, if it is still
/// the one listed by that name in that folder.
pub(crate) async fn remove(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    removal: &Removal,
) {
    let step = removal.confirm(&place(app));
    follow(app, op_tx, pending_tx, step).await;
}

/// Do what the plugins capability says comes next: show the list (the
/// agent's own `/plugins`), save and reload, ask before a removal (a
/// destructive action always asks, §9.11), or say why nothing was done.
async fn follow(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    step: Step,
) {
    match step {
        Step::Open(text) => super::dispatch::run_agent_slash(app, op_tx, "plugins", &text).await,
        Step::Save(saved) => {
            apply_and_reload(app, op_tx, pending_tx, &saved.changes, saved.words).await;
        }
        Step::Ask(removal) => {
            app.confirmation = Some(crate::app::Confirmation {
                question: removal.question.clone(),
                detail: removal.detail.clone(),
                action: crate::app::question::Confirmed::RemovePlugin(removal),
            });
        }
        Step::Refuse(words) => error_msg(app, words),
    }
}

/// Write `changes` to the config the TUI holds and saves, then reload the
/// agent from it; `words` are said once the agent has it.
async fn apply_and_reload(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    changes: &[Change],
    words: String,
) {
    let settings = &mut app.settings;
    agent::config_writer::apply_config_change(
        &mut settings.config,
        &mut settings.global_config,
        &settings.config_writer,
        |cfg| {
            for change in changes {
                change.apply(cfg);
            }
        },
    );
    let cfg = (*app.settings.config).clone();
    let _ = pending_reply::start_config_reload(
        app,
        op_tx,
        pending_tx,
        cfg,
        Some(words),
        None,
        Vec::new(),
    )
    .await;
}
