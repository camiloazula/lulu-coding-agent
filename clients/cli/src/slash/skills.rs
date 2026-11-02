//! `/skills` (§10): the Skills sheet, its filter holding what follows the
//! verb, or one of the forms that manage a skill without it: `new <name>
//! [--project]`, `remove <name>` (it asks first), `trust`, `untrust`, `on`
//! and `off <name>`. What each does and says is the skills capability's
//! (`capability_skills::ops`), the same in every frontend; this module writes
//! the config change through the TUI's writer and reloads the agent, as the
//! sheet's own flips do.

use agent::AgentOp;
use capability_skills::ops::{self, Command};
use capability_skills::sheet::{self, Change, Entry};
use tokio::sync::mpsc;

use crate::app::App;
use crate::events::pending_reply::{self, PendingReplySender};
use crate::panels;

use super::feedback::error_msg;

/// The skills the session's profile finds in its folders, with the config's
/// trust and switches.
fn found(app: &App) -> Vec<Entry> {
    sheet::entries(
        &app.settings.config,
        app.profile(),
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
    let outcome = match ops::parse(arg) {
        Command::Open(text) => {
            open(app, &text);
            return;
        }
        Command::Usage => Err(ops::USAGE.to_string()),
        Command::New { name, project } => {
            let workspace_dirs = app.settings.workspace_dirs.clone();
            ops::create(&name, project, &workspace_dirs, &found(app))
                .map(|created| (created.pin.clone().into_iter().collect(), created.words()))
        }
        Command::Remove(name) => {
            ask_to_remove(app, &name);
            return;
        }
        Command::Trust { name, trust } => {
            ops::trust(&name, trust, &found(app)).map(|(change, words)| (vec![change], words))
        }
        Command::Switch { name, on } => {
            ops::switch(&name, on, &found(app)).map(|(change, words)| (vec![change], words))
        }
    };
    match outcome {
        Ok((changes, words)) => apply_and_reload(app, op_tx, pending_tx, &changes, words).await,
        Err(words) => error_msg(app, words),
    }
}

/// `/skills remove <name>`: a destructive action always asks first (§9.11).
/// A name no listed skill has, or a skill in another agent's folder, is
/// refused now rather than after the question.
fn ask_to_remove(app: &mut App, name: &str) {
    let found = found(app);
    match sheet::find(&found, name) {
        None => error_msg(app, ops::unknown(name)),
        Some(entry) if !entry.removable() => {
            if let Err(words) = ops::remove(name, &found) {
                error_msg(app, words);
            }
        }
        Some(entry) => {
            app.confirmation = Some(crate::app::Confirmation {
                question: ops::remove_question(name),
                detail: entry.folder_label(),
                action: crate::app::question::Confirmed::RemoveSkill(name.to_string()),
            });
        }
    }
}

/// The question was answered yes: remove the skill, drop what the config
/// kept of it, reload.
pub(crate) async fn remove(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
    name: &str,
) {
    match ops::remove(name, &found(app)) {
        Ok(removed) => {
            let words = removed.words();
            apply_and_reload(app, op_tx, pending_tx, &removed.changes, words).await;
        }
        Err(words) => error_msg(app, words),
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
