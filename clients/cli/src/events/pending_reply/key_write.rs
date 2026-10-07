//! A provider's key written to the OS keyring off the event loop (§9.12).
//!
//! The keyring can wait as long as the person does (a Keychain prompt), so the
//! write runs on a thread of its own and its answer comes back as a
//! [`PendingReplyPayload::ProviderKey`]. The thread is not Tokio's blocking
//! pool: the runtime waits for its running closures when it drops, so a prompt
//! left unanswered would hold the process open after quit.
//!
//! The write holds the pending slot (kind `ProviderKey`), which keeps every
//! other config change out until it ends, and it ends the same whether the
//! wait was stopped (`ctrl+c`), the form closed or the session changed: the
//! keyring has the key by then, so the config must say so.

use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use agent::credentials::CredentialError;
use agent::AgentOp;
use tokio::sync::mpsc;

use crate::app::{App, PendingAgentReplyKind};
use crate::panels::providers::{KeyJob, Next, Settled};
use crate::slash::{error_msg, sys_msg};

use super::start::start_config_reload;
use super::{PendingReplyEvent, PendingReplyPayload, PendingReplySender};

/// Start `job`'s keyring write off the event loop. Refused (nothing written,
/// the form told) when another operation holds the pending slot. An undo
/// (the delete after a failed creation) always gets the slot, because the reply
/// that starts it has just freed it: this branch is for a key write only.
pub(crate) fn start_key_write(app: &mut App, pending_tx: &PendingReplySender, job: KeyJob) {
    let Some(generation) = app.begin_agent_reply(PendingAgentReplyKind::ProviderKey) else {
        let label = app.pending_agent_reply_label().unwrap_or_default();
        sys_msg(
            app,
            format!("Still waiting for {label}; the API key was not saved."),
        );
        let settled = Settled {
            provider: job.provider().clone(),
            saved: false,
            created: false,
        };
        app.panel.key_write_settled(&settled, &app.settings.config);
        return;
    };
    let write = job.write();
    let store = Arc::clone(app.settings.config_writer.credentials());
    let (done_tx, done_rx) = tokio::sync::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("lulu-key-write".to_string())
        .spawn(move || {
            // A store that panics must still answer: the slot is held until it
            // does.
            let result = std::panic::catch_unwind(AssertUnwindSafe(|| write.run(store.as_ref())))
                .unwrap_or_else(|_| {
                    Err(CredentialError::Backend(
                        "the keyring call failed unexpectedly".to_string(),
                    ))
                });
            let _ = done_tx.send(result);
        });
    let pending_tx = pending_tx.clone();
    tokio::spawn(async move {
        let result = match spawned {
            Ok(_) => done_rx.await.unwrap_or_else(|_| {
                Err(CredentialError::Backend(
                    "the keyring call ended without an answer".to_string(),
                ))
            }),
            Err(error) => Err(CredentialError::Backend(format!(
                "could not start the keyring call: {error}"
            ))),
        };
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
/// form, then reload the agent or say why not. A creation whose file could not
/// be written starts a second write that takes the key out again.
pub(super) async fn handle_key_write(
    app: &mut App,
    generation: u64,
    job: KeyJob,
    result: Result<(), CredentialError>,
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
    app.record_config_mtime();
    if let Next::Undo(undo) = finished.next {
        // The form keeps saying `saving…` until the undo ends.
        start_key_write(app, pending_tx, undo);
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
        Next::Refused(words) => error_msg(app, words),
        Next::Undo(_) => {}
    }
}

#[cfg(test)]
mod tests;
