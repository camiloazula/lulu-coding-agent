use std::sync::Arc;

use engine::EngineOp;
use tokio::sync::mpsc;

use super::pending_reply;
use crate::app::App;
use crate::slash::sys_msg;

/// Poll the user-global config file's mtime; on advance, reload from
/// disk and ship the fresh config to the engine. This is the "external
/// editor" half of the TUI↔YAML sync — the TUI half already pushes via
/// `PanelAction::ReloadConfig` on every save it makes itself.
///
/// Bug-shaped detail: TUI-initiated saves also bump the mtime, which
/// would cause a redundant rebuild every time the user toggles a
/// setting. TUI saves flush the single writer and call `record_config_mtime`,
/// so this watcher usually sees a baseline that already matches.
pub(super) async fn maybe_reload_config(
    app: &mut App,
    op_tx: &mpsc::Sender<EngineOp>,
    pending_tx: &pending_reply::PendingReplySender,
) {
    let path = config::user_config_path();
    let Some(current) = crate::app::file_mtime(&path) else {
        return;
    };
    let baseline = app.config_mtime;
    if baseline == Some(current) {
        return;
    }
    // Seed the baseline on first observation without firing a reload —
    // otherwise launching against a pre-existing config file would
    // trigger an immediate bundle rebuild for no reason.
    if baseline.is_none() {
        app.config_mtime = Some(current);
        return;
    }
    app.config_mtime = Some(current);
    // `try_load_config_pair` reads several files synchronously (global +
    // project YAML, SYSTEM_INSTRUCTIONS.md / SYSTEM_PROMPT.md) and returns
    // both views from that one pass, so the merged and global snapshots can't
    // straddle a concurrent write. Run it on the blocking pool so the
    // multi-file read doesn't stall the reactor — and every other UI/engine
    // event multiplexed onto this loop — while the disk is slow (M6).
    let Ok(loaded) = tokio::task::spawn_blocking(config::try_load_config_pair).await else {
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
    // silently drop every configured provider — the running engine then 401s
    // with "no API key". Keep the working in-memory config instead; a restart
    // (or re-adding a provider) accepts the file if the wipe was deliberate.
    if !app.config.providers.is_empty() && loaded.merged.providers.is_empty() {
        sys_msg(
            app,
            format!(
                "Config reload skipped: {} would remove every configured provider; \
                 keeping the current config (restart lulu to accept it).",
                config::user_config_path().display()
            ),
        );
        return;
    }
    let fresh = loaded.merged;
    app.config = Arc::new(fresh.clone());
    app.global_config = Arc::new(loaded.global);
    // Refresh live capability state now that `app.config` points at the
    // freshly loaded file. `model_name` is resynced from the engine's reload
    // reply.
    app.resync_from_config();
    pending_reply::start_config_reload(app, op_tx, pending_tx, fresh, true).await;
}
