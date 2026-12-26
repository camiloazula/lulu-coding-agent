//! `/plugins`: the Plugins sheet, or one of the forms that manage a plugin:
//! `reload`, `on` and `off <name>`, `trust` and `untrust <name>`, and
//! `remove <name>`. A removal asks first, and a trust first lists what it
//! would pin, then asks. What each does and says is the plugins
//! capability's (`capability_plugins::ops`), the same in every frontend; this
//! module writes the config change through the TUI's writer and reloads the
//! agent, as the `/skills` forms do, so the plugin's hooks, skills and servers
//! follow in the same step.

use lulu_sdk::capabilities::plugins::ops::{
    self, Change, Place, PluginFormNext, Removal, TrustAsk,
};
use lulu_sdk::capabilities::plugins::Scope;

use crate::app::question::{Confirmation, Confirmed};
use crate::app::App;
use crate::events::pending_reply::{self};
use crate::events::senders::LoopSenders;
use crate::panels;

use super::feedback::{error_msg, sys_msg};

/// Where a form acts: the config the TUI holds, the session's profile and
/// the agent's workspace folders.
fn place(app: &App) -> Place<'_> {
    Place {
        config: &app.settings.config,
        home: agent::StorageDirs::lulu_home(),
        profile: app.profile(),
        workspace_dirs: &app.settings.workspace_dirs,
        skill_names: Some(&capability_skills::skill_names),
    }
}

/// `/plugins [text]`: the Plugins sheet, its filter holding `text`, so a
/// plugin's name lands on its row.
pub(crate) fn open(app: &mut App, text: &str) {
    let sheet = panels::PluginsSheet::new(
        &app.settings.config,
        app.profile(),
        app.settings.workspace_dirs.clone(),
    )
    .with_keys(app.settings.config_writer.server_keys().clone());
    app.panel = panels::ActivePanel::Plugins(sheet.filtered(text.trim()));
}

/// `/plugins` with whatever followed it.
pub(crate) async fn plugins(app: &mut App, senders: &LoopSenders, arg: &str) {
    let step = ops::run(ops::parse(arg), &place(app));
    follow(app, senders, step).await;
}

/// The question was answered yes: remove the plugin it named, if it is still
/// the one listed by that name in that folder.
pub(crate) async fn remove(app: &mut App, senders: &LoopSenders, removal: &Removal) {
    let step = removal.confirm(&place(app));
    follow(app, senders, step).await;
}

/// The trust question was answered yes: pin what was listed, if the folder
/// still holds it.
pub(crate) async fn trust(app: &mut App, senders: &LoopSenders, ask: &TrustAsk) {
    let step = ask.confirm(&place(app));
    follow(app, senders, step).await;
}

/// List in the conversation what trusting would pin, the question whole as
/// its last line, then ask on a card.
pub(crate) fn ask_to_trust(app: &mut App, ask: TrustAsk) {
    let mut listed: Vec<&str> = ask.lines.iter().map(|line| line.text.as_str()).collect();
    listed.push(&ask.question);
    sys_msg(app, listed.join("\n"));
    app.confirmation = Some(Confirmation {
        question: format!("Trust plugin {}", ask.name),
        detail: ops::folder_label(&ask.dir, Scope::Project),
        action: Confirmed::TrustPlugin(ask),
    });
}

/// Do what the plugins capability says comes next: show the list (the
/// agent's own `/plugins`), save and reload, ask before a removal (a
/// destructive action always asks) or a trust, or say why nothing was done.
async fn follow(app: &mut App, senders: &LoopSenders, step: PluginFormNext) {
    match step {
        PluginFormNext::Open(text) => open(app, &text),
        PluginFormNext::Save(saved) => {
            apply_and_reload(app, senders, &saved.changes, saved.words).await;
        }
        PluginFormNext::Ask(removal) => {
            app.confirmation = Some(Confirmation {
                question: removal.question.clone(),
                detail: removal.detail.clone(),
                action: Confirmed::RemovePlugin(removal),
            });
        }
        PluginFormNext::AskTrust(ask) => ask_to_trust(app, ask),
        PluginFormNext::Refuse(words) => error_msg(app, words),
    }
}

/// Write `changes` to the config the TUI holds and saves, then reload the
/// agent from it; `words` are said once the agent has it.
async fn apply_and_reload(app: &mut App, senders: &LoopSenders, changes: &[Change], words: String) {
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
    let _ =
        pending_reply::start_config_reload(app, senders, cfg, Some(words), None, Vec::new()).await;
}
