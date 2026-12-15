//! `/skills` (§10): the Skills sheet, its filter holding what follows the
//! verb, or one of the forms that manage a skill without it: `new <name>
//! [--project]`, `remove <name>` (it asks first), `trust`, `untrust`, `on`
//! and `off <name>`. What each does and says is the skills capability's
//! (`capability_skills::ops`), the same in every frontend; this module writes
//! the config change through the TUI's writer and reloads the agent, as the
//! sheet's own flips do.

use agent::AgentOp;
use capability_skills::ops::{self, Place, Removal, SkillFormNext};
use capability_skills::sheet::Change;
use capability_skills::PluginSkillRoot;
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::{self, PendingReplySender};
use crate::panels;

use super::feedback::error_msg;

/// Where a form acts: the config the TUI holds, the session's profile and
/// the agent's workspace folders.
fn place<'a>(app: &'a App, plugin_roots: &'a [PluginSkillRoot]) -> Place<'a> {
    Place {
        config: &app.settings.config,
        profile: app.profile(),
        workspace_dirs: &app.settings.workspace_dirs,
        plugin_roots,
    }
}

/// The plugins whose skills the session reads under its config.
fn roots(app: &App) -> Vec<PluginSkillRoot> {
    lulu_sdk::capabilities::plugins::session_skill_roots(
        &app.settings.config,
        &app.settings.workspace_dirs,
    )
}

/// `/skills [text]`: the Skills sheet, its filter holding `text` (§10), so
/// `/skills reload` lands on Reload and a skill's name on its row.
pub(crate) fn open(app: &mut App, text: &str) {
    let sheet = panels::SkillsSheet::new(
        &app.settings.config,
        app.profile(),
        app.settings.workspace_dirs.clone(),
    );
    app.panel = panels::ActivePanel::Skills(sheet.filtered(text.trim()));
}

/// `/skills` with whatever followed it.
pub(crate) async fn skills(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    arg: &str,
) {
    let plugin_roots = roots(app);
    let step = ops::run(ops::parse(arg), &place(app, &plugin_roots));
    follow(app, op_tx, pending_tx, step).await;
}

/// The question was answered yes: remove the skill it named, if it is still
/// the one listed by that name in that folder.
pub(crate) async fn remove(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    removal: &Removal,
) {
    let plugin_roots = roots(app);
    let step = removal.confirm(&place(app, &plugin_roots));
    follow(app, op_tx, pending_tx, step).await;
}

/// Do what the skills capability says comes next: open the sheet, save and
/// reload, ask before a removal (a destructive action always asks, §9.11),
/// or say why nothing was done.
async fn follow(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    step: SkillFormNext,
) {
    match step {
        SkillFormNext::Open(text) => open(app, &text),
        SkillFormNext::Save(saved) => {
            apply_and_reload(app, op_tx, pending_tx, &saved.changes, saved.words).await;
        }
        SkillFormNext::Ask(removal) => {
            app.confirmation = Some(crate::app::Confirmation {
                question: removal.question.clone(),
                detail: removal.detail.clone(),
                action: crate::app::question::Confirmed::RemoveSkill(removal),
            });
        }
        SkillFormNext::Refuse(words) => error_msg(app, words),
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
