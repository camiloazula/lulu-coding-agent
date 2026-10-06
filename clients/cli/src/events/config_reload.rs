use agent::AgentOp;
use tokio::sync::mpsc;

use super::pending_reply;
use crate::app::App;
use crate::slash::sys_msg;

/// Poll the user-global config file's mtime; on advance, reload from
/// disk and ship the fresh config to the agent. This is the "external
/// editor" half of the TUI↔YAML sync — the TUI half already pushes via
/// `PanelAction::ReloadConfig` on every save it makes itself.
///
/// Bug-shaped detail: TUI-initiated saves also bump the mtime, which
/// would cause a redundant rebuild every time the user toggles a
/// setting. TUI saves flush the single writer and call `record_config_mtime`,
/// so this watcher usually sees a baseline that already matches.
pub(super) async fn maybe_reload_config(
    app: &mut App,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &pending_reply::PendingReplySender,
) {
    // The TUI has one reply-bearing operation slot. Leave the mtime untouched
    // while it is occupied so this external edit is retried as soon as that
    // operation finishes instead of being observed and then dropped.
    if app.pending_reply.pending.is_some() {
        return;
    }

    let path = agent::config::user_config_path();
    let Some(current) = crate::app::file_mtime(&path) else {
        return;
    };
    let baseline = app.settings.config_mtime;
    if baseline == Some(current) {
        return;
    }
    // Seed the baseline on first observation without firing a reload —
    // otherwise launching against a pre-existing config file would
    // trigger an immediate bundle rebuild for no reason.
    if baseline.is_none() {
        app.settings.config_mtime = Some(current);
        return;
    }
    app.settings.config_mtime = Some(current);
    // `try_load_config_pair` reads global + project YAML synchronously and
    // returns both views from that one pass, so the merged and global
    // snapshots can't straddle a concurrent write. Run it on the blocking pool so the
    // multi-file read doesn't stall the reactor — and every other UI/agent
    // event multiplexed onto this loop — while the disk is slow (M6).
    // The keys come back from the keyring in the same blocking step (a config
    // read from disk holds none), and keep what this process already held that
    // the keyring could not give: a locked keychain must not take a working
    // session's keys away.
    let credentials = std::sync::Arc::clone(app.settings.config_writer.credentials());
    let (held_runtime, held_global) = (
        std::sync::Arc::clone(&app.settings.config),
        std::sync::Arc::clone(&app.settings.global_config),
    );
    let Ok(loaded) = tokio::task::spawn_blocking(move || {
        let mut loaded = agent::config::try_load_config_pair()?;
        agent::credentials::hydrate_pair(
            &mut loaded.merged,
            &mut loaded.global,
            credentials.as_ref(),
        );
        loaded.merged.carry_keys_from(&held_runtime);
        loaded.global.carry_keys_from(&held_global);
        Ok::<_, agent::config::ConfigError>(loaded)
    })
    .await
    else {
        // The blocking task only fails if it panics; skip this reload cycle.
        return;
    };
    let loaded = match loaded {
        Ok(loaded) => loaded,
        Err(error) => {
            // The error names the offending file (global vs project config).
            sys_msg(app, format!("Config reload skipped: {error}."));
            return;
        }
    };
    // Semantic guard on top of parse-strictness: an empty or gutted file is
    // still VALID yaml (every field is optional), and hot-swapping it would
    // silently drop every configured provider — the running agent then 401s
    // with "no API key". Keep the working in-memory config instead; a restart
    // (or re-adding a provider) accepts the file if the wipe was deliberate.
    if !app.settings.config.providers.is_empty() && loaded.merged.providers.is_empty() {
        sys_msg(
            app,
            format!(
                "Config reload skipped: {} would remove every configured provider; \
                 keeping the current config (restart lulu to accept it).",
                agent::config::user_config_path().display()
            ),
        );
        return;
    }
    // The same guard for the model selection, which `ConfigError::ModelWipe`
    // already enforces on the WRITE path. Without it here the live half of that
    // failure mode stayed open: an edit that parses but drops `model:` hot-swaps
    // the selection to `None`, the rebuild lands on `unconfigured_model()`, and
    // every turn fails until the user re-picks — while the writer guard then also
    // refuses unrelated settings saves, because the in-memory config it is asked
    // to persist has no model.
    if app.settings.config.model.is_some() && loaded.merged.model.is_none() {
        sys_msg(
            app,
            format!(
                "Config reload skipped: {} would clear the selected model; \
                 keeping the current config (restart lulu to accept it).",
                agent::config::user_config_path().display()
            ),
        );
        return;
    }
    let fresh = loaded.merged;
    let commit = pending_reply::ConfigCommit::new(fresh.clone(), loaded.global);
    // Keep App/live state on the old config until the agent accepts the exact
    // candidate. This makes an external edit transactional: a busy/refused or
    // failed rebuild cannot leave the TUI ahead of the agent.
    let _ = pending_reply::start_config_reload(
        app,
        op_tx,
        pending_tx,
        fresh,
        Some("Config reloaded from disk.".to_string()),
        Some(commit),
    )
    .await;
}
