//! A provider's key written to the OS keyring off the event loop (§9.12), and
//! the other changes that call it: a rename or a deletion of a provider with a
//! saved key.
//!
//! The keyring can wait as long as the person does (a Keychain prompt), so the
//! write runs on a thread of its own ([`super::off_loop`]) and its answer comes
//! back as a [`PendingReplyPayload::ProviderKey`].
//!
//! The write holds the pending slot (kind `ProviderKey`), which keeps every
//! other config change out until it ends, and it ends the same whether the
//! wait was stopped (`ctrl+c`), the form closed or the session changed: the
//! keyring has the key by then, so the config must say so.

use std::sync::Arc;

use agent::credentials::CredentialError;
use agent::AgentOp;
use tokio::sync::mpsc;

use crate::app::{App, PendingAgentReplyKind};
use crate::panels::providers::{KeyAnswer, KeyJob, Next, Settled};
use crate::slash::{error_msg, sys_msg};

use super::off_loop::on_thread;
use super::start::start_config_reload;
use super::{PendingReplyEvent, PendingReplyPayload, PendingReplySender};

/// Start `job`'s keyring step off the event loop. Refused (nothing written,
/// the form told) when another operation holds the pending slot. A later step
/// of the same change (the delete after a failed creation, a rename's old entry
/// going) always gets the slot, because the reply that starts it has just freed
/// it: this branch is for a first step only.
pub(crate) fn start_key_write(app: &mut App, pending_tx: &PendingReplySender, job: KeyJob) {
    let Some(generation) = app.begin_agent_reply(PendingAgentReplyKind::ProviderKey) else {
        let label = app.pending_agent_reply_label().unwrap_or_default();
        sys_msg(
            app,
            format!("Still waiting for {label}; {}", job.not_started()),
        );
        let settled = Settled::new(job.provider().clone(), false, false);
        app.panel.key_write_settled(&settled, &app.settings.config);
        return;
    };
    let write = job.write();
    let store = Arc::clone(app.settings.config_writer.credentials());
    let answered = on_thread("lulu-key-write", move || write.run(store.as_ref()));
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        // A store that panics, or a thread that cannot start, still answers:
        // the slot is held until it does.
        let result = answered
            .await
            .unwrap_or_else(|why| Err(CredentialError::Backend(format!("the keyring call {why}"))));
        let _ = pending_tx.send(PendingReplyEvent::new(
            generation,
            PendingReplyPayload::ProviderKey {
                job: Box::new(job),
                result,
            },
        ));
    });
}

/// The keyring answered `result` for `job`: finish it on the loop, tell the
/// form, then reload the agent or say why not. A step the keyring still owes (the
/// key out again after a creation whose file could not be written, a rename's old
/// entry) is a second job, started in its place.
pub(super) async fn handle_key_write(
    app: &mut App,
    generation: u64,
    job: KeyJob,
    result: Result<KeyAnswer, CredentialError>,
    op_tx: &mpsc::Sender<AgentOp>,
    pending_tx: &PendingReplySender,
) {
    // The slot is freed whatever became of the wait: the result is applied
    // either way, or the keyring would hold a key nothing names.
    let _ = app.finish_agent_reply(generation, PendingAgentReplyKind::ProviderKey);
    let finished = job.finish(
        result,
        &mut app.settings.config,
        &mut app.settings.global_config,
        &app.settings.config_writer,
    );
    // The file may have been written: it is ours, not an external edit.
    app.record_config_stamp();
    if let Next::Step(step) = finished.next {
        // A rename's form follows the new name at once and goes on saying
        // `saving…` until the last step ends; any other form says it until
        // then without being told.
        if finished.settled.step_left {
            app.panel
                .key_write_settled(&finished.settled, &app.settings.config);
        }
        start_key_write(app, pending_tx, step);
        return;
    }
    app.panel
        .key_write_settled(&finished.settled, &app.settings.config);
    match finished.next {
        Next::Reload(message) => {
            let cfg = (*app.settings.config).clone();
            let _ =
                start_config_reload(app, op_tx, pending_tx, cfg, message, None, Vec::new()).await;
        }
        Next::Renamed { from, to, message } => {
            let cfg = (*app.settings.config).clone();
            let _ = start_config_reload(
                app,
                op_tx,
                pending_tx,
                cfg,
                Some(message),
                None,
                vec![(from, to)],
            )
            .await;
        }
        Next::Refused(words) => error_msg(app, words),
        Next::Step(_) => {}
    }
}

#[cfg(test)]
mod tests;
