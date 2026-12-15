use agent::AgentOp;
use tokio::sync::mpsc;

use super::pending_reply::{self, off_loop::on_thread};
use crate::app::{App, PendingAgentReplyKind, PendingReplyResolution};
use crate::slash::sys_msg;

/// Poll the user-global config file's stamp (modification time and inode); on
/// a change, reload from disk and ship the fresh config to the agent. This is the "external
/// editor" half of the TUI↔YAML sync — the TUI half already pushes via
/// `PanelAction::ReloadConfig` on every save it makes itself.
///
/// Bug-shaped detail: TUI-initiated saves also change the stamp, which
/// would cause a redundant rebuild every time the user toggles a
/// setting. TUI saves flush the single writer and call `record_config_stamp`,
/// so this watcher usually sees a baseline that already matches.
pub(super) fn maybe_reload_config(app: &mut App, pending_tx: &pending_reply::PendingReplySender) {
    // The TUI has one reply-bearing operation slot. Leave the baseline untouched
    // while it is occupied so this external edit is retried as soon as that
    // operation finishes instead of being observed and then dropped.
    if app.pending_reply.pending.is_some() {
        return;
    }

    let path = agent::config::user_config_path();
    let Some(current) = crate::app::file_stamp(&path) else {
        return;
    };
    // A reload dropped because this process saved while one was under way is
    // owed whatever the stamp says (the baseline may already be the save's).
    let owed = std::mem::take(&mut app.settings.config_reload_wanted);
    match reload_due(app.settings.config_stamp, current, owed) {
        Due::Nothing => return,
        // Seed the baseline on first observation without firing a reload —
        // otherwise launching against a pre-existing config file would
        // trigger an immediate bundle rebuild for no reason.
        Due::Seed => {
            app.settings.config_stamp = Some(current);
            return;
        }
        Due::Reload => app.settings.config_stamp = Some(current),
    }
    // How many saves this process had made when the files are read: a later one
    // makes what is read stale (`ConfigCommit::is_stale`).
    let saves = app.settings.config_writer.saves();
    // `try_load_config_pair` reads global + project YAML synchronously and
    // returns both views from that one pass, so the merged and global
    // snapshots can't straddle a concurrent write.
    start_config_read(app, pending_tx, saves, agent::config::try_load_config_pair);
}

/// Read the config files and fetch the keys on a thread of its own, and hold the
/// pending slot until it answers ([`ship_config_read`]). The keys come back
/// from the keyring in the same step (a config read from disk holds none), and
/// keep what this process already held that the keyring could not give: a locked
/// keychain must not take a working session's keys away. Neither the disk nor a
/// Keychain prompt holds the event loop: the screen goes on drawing and answering
/// keys, and no other config change starts meanwhile (the slot).
pub(super) fn start_config_read(
    app: &mut App,
    pending_tx: &pending_reply::PendingReplySender,
    saves: u64,
    load: impl FnOnce() -> Result<agent::config::LoadedConfig, agent::config::ConfigError>
        + Send
        + 'static,
) -> bool {
    let Some(generation) = app.begin_agent_reply(PendingAgentReplyKind::ConfigRead) else {
        return false;
    };
    let credentials = std::sync::Arc::clone(app.settings.config_writer.credentials());
    let (held_runtime, held_global) = (
        std::sync::Arc::clone(&app.settings.config),
        std::sync::Arc::clone(&app.settings.global_config),
    );
    let read = on_thread("lulu-config-read", move || {
        let mut loaded = load()?;
        rehydrate(
            &mut loaded,
            credentials.as_ref(),
            &held_runtime,
            &held_global,
        );
        Ok(loaded)
    });
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = read.await;
        let _ = pending_tx.send(pending_reply::PendingReplyEvent::config_read(
            generation, saves, result,
        ));
    });
    true
}

/// The thread answered: ship what it read to the agent, once the guards below
/// hold.
pub(super) async fn ship_config_read(
    app: &mut App,
    generation: u64,
    saves: u64,
    result: ConfigRead,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &pending_reply::PendingReplySender,
) {
    let resolution = app.finish_agent_reply(generation, PendingAgentReplyKind::ConfigRead);
    // The wait was stopped, the session moved on, or a turn started meanwhile:
    // not the moment to swap the agent's config (the watcher does not run while
    // a turn streams). What was read is dropped and the file is read once more.
    if resolution != PendingReplyResolution::Active || app.turn.is_streaming {
        app.settings.config_reload_wanted = true;
        return;
    }
    let loaded = match result {
        Ok(Ok(loaded)) => loaded,
        Ok(Err(error)) => {
            // The error names the offending file (global vs project config).
            sys_msg(app, format!("Config reload skipped: {error}."));
            return;
        }
        Err(why) => {
            sys_msg(
                app,
                format!("Config reload skipped: the config read {why}."),
            );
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
    let commit = pending_reply::ConfigCommit::new(fresh.clone(), loaded.global, saves);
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
        // A rename done by editing the file carries no signal: the session's
        // effort for it resets, on both sides.
        Vec::new(),
    )
    .await;
}

/// What the thread that read the config answered.
pub(crate) type ConfigRead = Result<
    Result<agent::config::LoadedConfig, agent::config::ConfigError>,
    pending_reply::off_loop::Unanswered,
>;

/// What the watcher does with the file's `current` stamp.
#[derive(Debug, PartialEq, Eq)]
enum Due {
    /// The file is the one the baseline saw.
    Nothing,
    /// The first look at the file: it becomes the baseline.
    Seed,
    /// The file changed (or a reload is owed): read it again.
    Reload,
}

/// Whether the file with stamp `current` is due for a reload, given the
/// `baseline` the watcher last saw and whether a dropped reload is `owed`. The
/// stamp holds the inode beside the time, so a write in the clock tick of the
/// last one still shows.
fn reload_due(
    baseline: Option<agent::config::FileStamp>,
    current: agent::config::FileStamp,
    owed: bool,
) -> Due {
    match baseline {
        _ if owed => Due::Reload,
        Some(seen) if seen == current => Due::Nothing,
        Some(_) => Due::Reload,
        None => Due::Seed,
    }
}

/// The keys of a config just re-read from disk (it holds none): fetched from
/// the keyring for the providers the global file marks, plus the keys this
/// process already held that the keyring could not give (set this session, or
/// a locked keychain), so an external edit never takes a working session's
/// keys away.
fn rehydrate(
    loaded: &mut agent::config::LoadedConfig,
    store: &dyn agent::credentials::CredentialStore,
    held_runtime_cfg: &agent::Config,
    held_global_cfg: &agent::Config,
) {
    agent::credentials::hydrate_pair(&mut loaded.merged, &mut loaded.global, store);
    // The user's own document first: it carries a key only while its address is
    // the one it had (`carry_keys_from`), so what it still holds was entered for
    // the address it has now.
    loaded.global.carry_keys_from(held_global_cfg);
    // Then the merged view, for providers the user's own config still has (one
    // deleted from it mid-session that a project file now defines, with an
    // address of its own, must not inherit the session's key for the old one).
    // A key the old merged view held WITHHELD is not the merged address's: the
    // old view's address was the project's, not the one the key was entered for,
    // so it comes back only through the user's own document, which still holds
    // it while its address is unchanged. Otherwise a hand edit that sets the
    // project's address in the user's file would send the key there.
    // The same for a key the NEW view withholds (a project still moves the
    // provider, or moves it again): its mark is cleared by the next edit in the
    // form, and the key held must be the user document's by then.
    let withheld_now: Vec<_> = loaded
        .merged
        .providers
        .keys()
        .filter(|name| loaded.merged.key_withheld(name).is_some())
        .cloned()
        .collect();
    let global = &loaded.global;
    loaded.merged.carry_keys_where(held_runtime_cfg, |name| {
        global.has_key_source(name)
            && ((held_runtime_cfg.key_withheld(name).is_none() && !withheld_now.contains(name))
                || global.resolved_keys.contains_key(name))
    });
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod read_tests;
