//! Complete pending agent operations and commit acknowledged state.

use std::sync::Arc;

use agent::AgentOp;

use crate::app::{App, Attachment, PendingAgentReplyKind, PendingReplyResolution};
use crate::events::agent_reply;
use crate::events::senders::LoopSenders;
use crate::panels::{ActivePanel, ContextSheet};
use crate::slash::{error_msg, sys_msg};

use super::start::send_failed;
use super::{ConfigCommit, PendingReplyEvent, PendingReplyPayload, ReplyResult};

pub(crate) async fn settle_pending_reply(
    app: &mut App,
    event: PendingReplyEvent,
    senders: &LoopSenders,
) {
    complete(app, event, senders).await;
    // The slot may be free now: a reload skipped while the reply was pending is
    // sent.
    super::start::start_queued_reload(app, senders).await;
}

async fn complete(app: &mut App, event: PendingReplyEvent, senders: &LoopSenders) {
    let generation = event.generation();
    let Some(kind) = event.kind() else {
        // An aside is no pending operation: it takes no slot and blocks
        // nothing, so its answer lands on the card whatever else is waiting.
        if let PendingReplyPayload::Aside { result } = event.payload {
            app.settle_aside(generation, result);
        } else if let PendingReplyPayload::ServerKeys { said: Some(said) } = event.payload {
            if said.failed {
                error_msg(app, said.text);
            } else {
                sys_msg(app, said.text);
            }
        }
        return;
    };
    let payload = match event.payload {
        PendingReplyPayload::McpDiscovery { result } => {
            apply_mcp_discovery(app, generation, result, senders).await;
            return;
        }
        // Applied whatever became of the wait, so it is no stale reply.
        PendingReplyPayload::ProviderKey { job, result } => {
            super::key_write::finish_key_write(app, generation, *job, result, senders).await;
            return;
        }
        // The read is no reply of the agent's: it is applied, or read again.
        PendingReplyPayload::ConfigRead { saves, result } => {
            crate::events::config_reload::ship_config_read(
                app, generation, saves, *result, senders,
            )
            .await;
            return;
        }
        payload => payload,
    };
    let resolution = app.finish_agent_reply(generation, kind);
    if matches!(resolution, PendingReplyResolution::Stale) {
        // That load no longer lands: nothing is switching to it (a newer
        // load keeps its own record).
        if let PendingReplyPayload::SessionLoad { session_id, .. } = &payload {
            if app
                .pending_reply
                .loading
                .as_ref()
                .is_some_and(|loading| &loading.id == session_id)
            {
                app.pending_reply.loading = None;
            }
        }
        sys_msg(app, format!("Ignored stale {} reply.", kind.label()));
        return;
    }

    match payload {
        PendingReplyPayload::ModelChange { result } => finish_model_change(app, resolution, result),
        PendingReplyPayload::ConfigReload {
            success_message,
            commit,
            renames,
            result,
        } => finish_config_reload(app, resolution, success_message, commit, renames, result),
        PendingReplyPayload::McpApplied {
            server_count,
            result,
        } => {
            report_command_result(app, resolution, "MCP reload", result, |app, resolved| {
                if let Some(sent) = app.pending_reply.sent_providers.take() {
                    app.agent_adopted(sent, &[]);
                }
                if resolved.is_some() && resolved != app.settings.model {
                    app.settings.model = resolved;
                }
                agent::mcp_config::reloaded_notice(server_count)
            });
        }
        PendingReplyPayload::SessionLoad {
            session_id,
            prompts,
            saved,
            result,
        } => {
            let loaded = SessionLoadReply {
                session_id,
                prompts,
                saved,
                result,
            };
            finish_session_load(app, senders, resolution, loaded).await;
        }
        PendingReplyPayload::Compact { result } => {
            report_command_result(
                app,
                resolution,
                "Compact",
                result,
                |_app, (before, after)| agent::present::compacted(before, after),
            );
        }
        PendingReplyPayload::ContextReport { result } => match result {
            Ok(breakdown) => {
                if matches!(resolution, PendingReplyResolution::Active) {
                    app.panel =
                        ActivePanel::Context(ContextSheet::new(app.model_label(), &breakdown));
                } else {
                    sys_msg(app, "Context report arrived after the wait was abandoned.");
                }
            }
            Err(reason) => error_msg(app, format!("Context report {reason}.")),
        },
        // Both returned above.
        PendingReplyPayload::McpDiscovery { .. }
        | PendingReplyPayload::ProviderKey { .. }
        | PendingReplyPayload::ConfigRead { .. }
        | PendingReplyPayload::Aside { .. }
        | PendingReplyPayload::ServerKeys { .. } => {}
    }
}

/// The documents a reload read from disk replace the live ones, once the agent
/// has accepted the config.
fn commit_reload(app: &mut App, commit: ConfigCommit) {
    // A provider this reload newly leaves without its key (a project file moved
    // its address) is said once, when the agent has accepted the config: a
    // refused reload says nothing, so a retry cannot repeat it. The ones already
    // withheld at start were announced then.
    for notice in agent::boot_keys::withheld_key_notices(
        &commit.runtime,
        &commit.global,
        Some(&app.settings.config),
    ) {
        sys_msg(app, notice);
    }
    app.settings.config = Arc::new(commit.runtime);
    app.settings.global_config = Arc::new(commit.global);
    // They say what the file says: no old write's marks go over them.
    app.settings.config_writer.discard_settlement();
}

/// A load that never came takes back the messages queued for it: sent now,
/// they would run under the session it was leaving, which the screen no
/// longer named. Their text goes back in an empty input, each image under
/// its chip again, so nothing typed or attached is lost; the transcript says
/// they were not sent. With text in the input they stay in its history
/// (`↑`), and their images stay with them: `↑` to the entry brings them back
/// under their chips (see `App::keep_images_in_history`).
pub(super) fn return_queued_messages(app: &mut App) {
    let queued: Vec<_> = app.turn.pending_user_msgs.drain(..).collect();
    if queued.is_empty() {
        return;
    }
    let restored = app.composer.input_buf.is_empty();
    // Images that could not be put under a chip.
    let mut lost = 0;
    if restored {
        // An empty input shows no chip, so no attachment left is reachable.
        app.composer.attachments.clear();
        for message in &queued {
            match chip_attachments(message) {
                Some(attachments) => app.composer.attachments.extend(attachments),
                None => lost += message.images.len(),
            }
        }
        let text = queued
            .iter()
            .map(|message| message.text.as_str())
            .collect::<Vec<_>>()
            .join("\n\n");
        app.composer.cursor_pos = text.chars().count();
        app.composer.input_buf = text;
    } else {
        for message in &queued {
            match chip_attachments(message) {
                Some(attachments) => app.keep_images_in_history(&message.text, attachments),
                None => lost += message.images.len(),
            }
        }
    }
    let total: usize = queued.iter().map(|message| message.images.len()).sum();
    let (messages, back, its, entries) = match queued.len() {
        1 => (
            "The queued message was".to_string(),
            "it is",
            "its",
            "history entry",
        ),
        n => (
            format!("The {n} queued messages were"),
            "they are",
            "their",
            "history entries",
        ),
    };
    let input = if restored {
        format!("; {back} back in the input")
    } else {
        String::new()
    };
    let images = if lost == total && lost > 0 {
        format!(", without {its} images")
    } else if lost > 0 {
        format!(", and some of {its} images were lost")
    } else if !restored && total > 0 {
        format!(", and {its} images are kept with {its} {entries} (↑)")
    } else {
        String::new()
    };
    error_msg(
        app,
        format!("{messages} not sent: the session did not load{input}{images}."),
    );
}

/// A queued message's images under the chips its text shows. A submit keeps
/// the images whose chip it shows, in attachment order, and ids only grow;
/// `None` when the chips and the images do not pair up.
fn chip_attachments(message: &crate::app::PendingMsg) -> Option<Vec<Attachment>> {
    let ids = chip_ids(&message.text);
    (ids.len() == message.images.len()).then(|| {
        ids.into_iter()
            .zip(message.images.iter().cloned())
            .map(|(id, part)| Attachment { id, part })
            .collect()
    })
}

/// The ids of the `[Image #id]` chips in `text`, ascending, each once.
fn chip_ids(text: &str) -> Vec<usize> {
    let mut ids: Vec<usize> = text
        .split("[Image #")
        .skip(1)
        .filter_map(|rest| rest.split_once(']')?.0.parse().ok())
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

async fn apply_mcp_discovery(
    app: &mut App,
    generation: u64,
    result: Result<usize, capability_mcp::McpError>,
    senders: &LoopSenders,
) {
    let is_current = generation == app.pending_reply.generation
        && app.pending_reply.pending.is_some_and(|pending| {
            pending.generation == generation && pending.kind == PendingAgentReplyKind::McpReload
        });
    if !is_current {
        let _ = app.finish_agent_reply(generation, PendingAgentReplyKind::McpReload);
        sys_msg(app, "Ignored stale MCP reload result.");
        return;
    }

    let server_count = match result {
        Ok(server_count) => server_count,
        Err(error) => {
            let _ = app.finish_agent_reply(generation, PendingAgentReplyKind::McpReload);
            error_msg(app, format!("MCP reload failed: {error}"));
            return;
        }
    };

    // Snapshot only after async discovery has completed. The pending MCP
    // operation holds the config-mutation barrier, so this is both the newest
    // App config and the exact state that may safely be rebuilt.
    let cfg = (*app.settings.config).clone();
    app.pending_reply.sent_providers = Some(cfg.providers.keys().cloned().collect());
    let (tx, rx) = tokio::sync::oneshot::channel();
    if senders
        .op_tx
        .send(AgentOp::ReloadConfig {
            cfg,
            renames: Vec::new(),
            session_id: app.conversation_id(),
            reply: tx,
        })
        .await
        .is_err()
    {
        send_failed(app, generation, PendingAgentReplyKind::McpReload);
        return;
    }
    let pending_tx = senders.pending_tx.clone();
    tokio::spawn(async move {
        let result = agent_reply(rx).await;
        let _ = pending_tx.send(PendingReplyEvent::new(
            generation,
            PendingReplyPayload::McpApplied {
                server_count,
                result,
            },
        ));
    });
}

/// A model change's reply: the model the agent adopted, saved, and the
/// session levels of the providers its config lost forgotten.
fn finish_model_change(
    app: &mut App,
    resolution: PendingReplyResolution,
    result: ReplyResult<Result<Option<agent::ModelRef>, agent::op_loop::RebuildError>>,
) {
    report_command_result(app, resolution, "Model change", result, |app, resolved| {
        // The agent echoes back what it actually adopted; a rebuild
        // that resolved no model leaves the selection alone.
        if let Some(resolved) = &resolved {
            app.settings.model = Some(resolved.clone());
            app.persist_model(resolved);
        }
        // It rebuilt from the config it was sent: the providers that
        // config lost lose the session's levels, as on the agent.
        if let Some(sent) = app.pending_reply.sent_providers.take() {
            app.agent_adopted(sent, &[]);
        }
        format!("Model: {}", app.model_label())
    });
}

/// A config reload's reply: the reload committed, or skipped for a newer
/// save; the session levels and the model following what the agent
/// adopted.
fn finish_config_reload(
    app: &mut App,
    resolution: PendingReplyResolution,
    success_message: Option<String>,
    commit: Option<Box<ConfigCommit>>,
    renames: Vec<(agent::ProviderName, agent::ProviderName)>,
    result: ReplyResult<Result<Option<agent::ModelRef>, agent::op_loop::RebuildError>>,
) {
    report_command_result(app, resolution, "Config reload", result, |app, resolved| {
        let mut success_message = success_message;
        let owed = app.pending_reply.owed_message.take();
        if let Some(commit) = commit {
            if commit.is_stale(&app.settings.config_writer) {
                // This process saved its config after the files were
                // read: its live documents are newer than these, and
                // the save is in the file already (merged over the edit
                // the reload read). Replacing them would take the saved
                // settings out of memory, and out of the next save. They
                // stay, and the watcher reads the file once more (the
                // agent has the config this reload read until then). It
                // waits for the watcher, which does not run while a turn
                // streams (a reload mid-turn is not this handler's to
                // start).
                app.settings.config_reload_wanted = true;
                // Its own words ("Config reloaded from disk.") are not
                // true; the notice a skipped reload owed still is.
                success_message = owed;
            } else {
                commit_reload(app, *commit);
            }
        }
        // The agent moved the sessions' efforts with the names, and
        // forgot those of the providers its config lost, when it
        // rebuilt; the TUI's copy follows (a failed reload never gets
        // here).
        if let Some(sent) = app.pending_reply.sent_providers.take() {
            app.agent_adopted(sent, &renames);
        }
        if resolved.is_some() && resolved != app.settings.model {
            app.settings.model = resolved;
        } else if resolved.is_none() && app.settings.config.model.is_none() {
            // The config has no model and neither has the agent (the
            // user deleted the model's provider): the status row
            // must stop naming it.
            app.settings.model = None;
        }
        success_message.unwrap_or_default()
    });
}

/// What a session load's reply carries, as the payload holds it.
struct SessionLoadReply {
    session_id: String,
    prompts: Vec<String>,
    saved: crate::scrollback::resume::Saved,
    result: ReplyResult<Result<Option<String>, agent::sessions::SessionOpError>>,
}

/// A session load's reply: the session switched to (its settings, history
/// and last turns), or the queued messages given back; the session left is
/// reset, and the profile follows the boundary.
async fn finish_session_load(
    app: &mut App,
    senders: &LoopSenders,
    resolution: PendingReplyResolution,
    loaded: SessionLoadReply,
) {
    let SessionLoadReply {
        session_id,
        prompts,
        saved,
        result,
    } = loaded;
    let had_profile = app.settings.session_profile.is_some();
    // What the agent confirmed for the session while it loaded.
    let changed = app
        .pending_reply
        .loading
        .take()
        .map(|loading| loading.settings)
        .unwrap_or_default();
    let loaded = matches!(result, Ok(Ok(_)));
    let left = app.session_id.clone();
    let mut restored = None;
    report_command_result(app, resolution, "Session load", result, |app, said| {
        restored = said;
        app.session_id = Some(session_id.clone());
        // The loaded session is a new conversation: the one left
        // answers neither `/copy` nor the detail view, and its aside
        // and `!cmd` runs go with it.
        app.forget_conversation();
        // A loaded session starts at the configured default, then
        // takes what was changed for it while it loaded.
        app.reset_session_settings();
        for (name, value) in &changed {
            app.session_setting_changed(&session_id, name, value);
        }
        app.seed_input_history(prompts);
        agent::present::session_loaded(&session_id)
    });
    // Opening an archived session took it out of the archive (the
    // agent's load does it); say so.
    if let Some(said) = restored {
        sys_msg(app, said);
    }
    // Its last turns, under the notices, as they ended (§9.4).
    if loaded {
        crate::scrollback::resume::print_saved(app, &saved);
    }
    if !loaded && !changed.is_empty() {
        // Its notice said "for this session"; the session never came.
        error_msg(
            app,
            "The settings changed while the session loaded did not apply.",
        );
    }
    if !loaded {
        return_queued_messages(app);
    }
    // The agent resets the session it loads, not the one being left:
    // that one's state would stay for the
    // agent's whole life, so its boundary is asked for here. The load
    // took the agent idle, and ops run in order.
    if let Some(left) = left.filter(|left| loaded && *left != session_id) {
        let (reply, _) = tokio::sync::oneshot::channel();
        let _ = senders
            .op_tx
            .send(AgentOp::ResetSession {
                session_id: left,
                reply,
            })
            .await;
    }
    let reset = app.settings.session_profile.is_none();
    crate::slash::profile_command::after_boundary(app, &senders.op_tx, had_profile && reset).await;
}

/// Report a settled agent operation: a notice, or an error when it failed.
/// A `/model x`, a pick on the model tab and a late reply read the same in
/// the transcript.
fn report_command_result<T, E: std::fmt::Display>(
    app: &mut App,
    resolution: PendingReplyResolution,
    label: &str,
    result: ReplyResult<Result<T, E>>,
    on_ok: impl FnOnce(&mut App, T) -> String,
) {
    let abandoned = matches!(resolution, PendingReplyResolution::Abandoned);
    match result {
        Ok(Ok(resolved)) => {
            let message = on_ok(app, resolved);
            if abandoned {
                sys_msg(
                    app,
                    format!("{label} completed after the wait was abandoned."),
                );
            } else if !message.is_empty() {
                sys_msg(app, message);
            }
        }
        Ok(Err(error)) => error_msg(app, format!("{label} failed: {error}")),
        Err(reason) => error_msg(app, format!("{label} {reason}.")),
    }
}
