//! The work a save sets going that must run whole whether or not the window
//! that started it is still there (`tui.md` §9.12: leaving the form while a
//! key write runs "changes none of that: it ends, or is undone, whole").
//!
//! A key job is the keyring's step on a thread of its own, then the loop's half
//! ([`Saver::finish_key`]) that changes the config, and the steps the keyring
//! still owes (a rename's old entry going, a creation's key taken out again);
//! then the file is written and the agent rebuilt. All of it runs on the
//! bridge's runtime holding only the saver, the keyring and the agent's
//! channel, never the window: the window, if it is open, is told the outcome.
//! [`Saver::begin_key`] holds the one slot until the last step ends, so a
//! window opened meanwhile sees the busy state and starts nothing over it.

use std::sync::Arc;

use agent::credentials::{CredentialError, CredentialStore};
use agent::provider_ops::{KeyAnswer, KeyJob, KeyJobEnd, KeyWrite, Next};
use agent::{AgentOp, Config, ModelRef, ProviderName};
use tokio::sync::mpsc::Sender;

use crate::settings::{SaveError, Saver};

/// Why the agent did not take a config handed to it: it is not running, it
/// did not answer, or its rebuild failed.
#[derive(Debug, thiserror::Error)]
pub enum ReloadError {
    /// The agent's op channel is closed.
    #[error("the agent is not running")]
    NotRunning,
    /// The agent took the config and dropped the reply.
    #[error("the agent did not answer")]
    NoAnswer,
    /// The rebuild failed, in the agent's words.
    #[error(transparent)]
    Rebuild(agent::op_loop::RebuildError),
}

/// What a save came to: the file written, and the agent's answer to the
/// config it was given.
pub struct Reloaded {
    /// The config the agent was handed.
    pub config: Config,
    /// The providers renamed, `(from, to)`, the agent moved with their names.
    pub renames: Vec<(ProviderName, ProviderName)>,
    /// The agent's answer: the model it runs on, or why it could not rebuild.
    /// `None` when no agent is behind the window.
    pub agent: Option<Result<Option<ModelRef>, ReloadError>>,
    /// The file as the writer left it.
    pub flushed: Result<(), SaveError>,
}

/// Write the file, then hand the agent `saver`'s config to rebuild from
/// (`renames` move the sessions' efforts with the names).
pub async fn reload_agent(
    saver: Arc<Saver>,
    op_tx: Option<Sender<AgentOp>>,
    session_id: String,
    renames: Vec<(ProviderName, ProviderName)>,
) -> Reloaded {
    let flushed = {
        let saver = Arc::clone(&saver);
        tokio::task::spawn_blocking(move || saver.flush())
            .await
            .map_err(SaveError::from)
            .and_then(|flushed| flushed.map_err(SaveError::from))
    };
    // The agent of a folder other than the one the app started in runs on the
    // user's own file alone (`Saver::config_in`).
    let own = op_tx.as_ref().and_then(|op_tx| saver.agent(op_tx));
    let config = own
        .as_ref()
        .map_or_else(|| saver.config(), |own| saver.config_in(&own.folder));
    let agent = match op_tx {
        None => None,
        Some(op_tx) => {
            // The other sessions' agents rebuild too, each for its own
            // session and folder, and carrying the renames, so a provider's
            // rename keeps their model and their meters. A turn running there
            // holds it to the next idle boundary, so nothing waits for the
            // answers here: they move those sessions' trays when they come.
            for other in saver.other_agents(&op_tx) {
                let (reply, answer) = tokio::sync::oneshot::channel();
                let cfg = saver.config_in(&other.folder);
                let sent = other
                    .op_tx
                    .send(AgentOp::ReloadConfig {
                        cfg: cfg.clone(),
                        renames: renames.clone(),
                        session_id: other.session.clone(),
                        reply,
                    })
                    .await;
                if sent.is_err() {
                    continue;
                }
                let (saver, renames) = (Arc::clone(&saver), renames.clone());
                tokio::spawn(async move {
                    if let Ok(answer) = answer.await {
                        saver.land(crate::settings::Landed {
                            op_tx: other.op_tx,
                            config: cfg,
                            renames,
                            answer,
                        });
                    }
                });
            }
            let (reply, answer) = tokio::sync::oneshot::channel();
            let sent = op_tx
                .send(AgentOp::ReloadConfig {
                    cfg: config.clone(),
                    renames: renames.clone(),
                    session_id,
                    reply,
                })
                .await;
            Some(match sent {
                Ok(()) => match answer.await {
                    Ok(answered) => answered.map_err(ReloadError::Rebuild),
                    Err(_) => Err(ReloadError::NoAnswer),
                },
                Err(_) => Err(ReloadError::NotRunning),
            })
        }
    };
    Reloaded {
        config,
        renames,
        agent,
        flushed,
    }
}

/// How a key job ended.
pub enum KeyEnd {
    /// The config changed: the file is written and the agent has answered.
    Reloaded {
        reloaded: Box<Reloaded>,
        message: Option<String>,
    },
    /// It did not happen, or did not finish: the reason.
    Refused(String),
}

/// A key job run to its end: what the form is told on the way (a rename's form
/// follows the new name before the last step ends), and how it ended.
pub struct KeyRun {
    pub settled: Vec<KeyJobEnd>,
    pub end: KeyEnd,
}

/// Lets the slot go when the job ends, whatever became of its task.
struct Release(Arc<Saver>);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.end_key();
    }
}

/// The keyring's step, on a thread of its own (not Tokio's blocking pool: the
/// runtime waits for its running closures when it drops, so a prompt left
/// unanswered would hold the process open after quit). A store that panics, or
/// a thread that cannot start, still answers.
async fn keyring(
    write: KeyWrite,
    store: Arc<dyn CredentialStore>,
) -> Result<KeyAnswer, CredentialError> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let spawned = std::thread::Builder::new()
        .name("lulu-key-write".to_string())
        .spawn(move || {
            let result = agent::panics::catch(|| write.run(store.as_ref()));
            let _ = tx.send(result);
        });
    if spawned.is_err() {
        return Err(CredentialError::Backend(
            "the keyring call could not be started".to_string(),
        ));
    }
    match rx.await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err(CredentialError::Backend(
            "the keyring call failed unexpectedly".to_string(),
        )),
        Err(_) => Err(CredentialError::Backend(
            "the keyring call ended without an answer".to_string(),
        )),
    }
}

/// Run `job` to its end: the keyring's step, the config's half, every step the
/// keyring still owes, the file and the agent's rebuild. The caller has taken
/// the slot ([`Saver::begin_key`]); it is let go when this ends.
pub async fn run_key_job(
    saver: Arc<Saver>,
    op_tx: Option<Sender<AgentOp>>,
    session_id: String,
    job: KeyJob,
) -> KeyRun {
    let _release = Release(Arc::clone(&saver));
    let mut settled = Vec::new();
    let mut job = job;
    let next = loop {
        let result = keyring(job.write(), saver.credentials()).await;
        let finished = saver.finish_key(job, result);
        match finished.next {
            Next::Step(step) => {
                if finished.settled.step_left {
                    // A rename's form follows the new name at once and goes on
                    // saying `saving…` until the last step ends.
                    settled.push(finished.settled);
                }
                job = step;
            }
            other => {
                settled.push(finished.settled);
                break other;
            }
        }
    };
    let end = match next {
        Next::Reload(message) => KeyEnd::Reloaded {
            reloaded: Box::new(reload_agent(saver, op_tx, session_id, Vec::new()).await),
            message,
        },
        Next::Renamed { from, to, message } => KeyEnd::Reloaded {
            reloaded: Box::new(reload_agent(saver, op_tx, session_id, vec![(from, to)]).await),
            message: Some(message),
        },
        Next::Refused(words) => KeyEnd::Refused(words),
        Next::Step(_) => KeyEnd::Refused("the keyring step was lost".to_string()),
    };
    KeyRun { settled, end }
}
