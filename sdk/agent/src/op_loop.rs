//! The session layer: [`Agent`], the type frontends talk to.
//!
//! A frontend sends [`AgentOp`]s in and reads [`AgentEvent`]s out. The agent
//! is an operation queue in front of one [`AgentBundle`]: it runs each turn
//! through the bundle's conversation layer on a cancellable task, encodes the
//! [`Runner`](crate::Runner)'s events for the frontend, answers approvals
//! inline, switches model and config by rebuilding the bundle, and orders
//! shutdown. It serves sessions by id and holds none: every op that touches a
//! conversation names it, and session memory is the only store.

use std::collections::{HashMap, VecDeque};
use std::sync::{atomic::AtomicU64, Arc, Mutex};

use capabilities_core::plugin_wire::SessionSource;
use tokio::sync::{mpsc, watch};
use tracing::debug;

use crate::sessions::SessionOpError;
use crate::{AgentBundle, ShutdownBoundary};
use approval::Approvals;
use rebuild::Rebuild;
use recorder::{EventOut, EventSink};
use serving::Deferred;

mod approval;
mod build_thread;
mod change_watch;
mod chat_turn;
mod compaction;
mod events;
mod interruption;
mod kept;
mod limits_reading;
mod ops;
mod rebuild;
mod rebuild_error;
mod recorder;
mod serving;
mod slash;
mod task;
mod turn_task;
#[cfg(test)]
pub(crate) use rebuild::build_main_agent_options;
#[cfg(test)]
pub(crate) use turn_task::forward_agent_events;

pub use events::{AgentErrorSource, AgentEvent};
pub use ops::{AgentOp, ApprovalAnswer};
pub use rebuild_error::RebuildError;
pub use task::AgentTask;

use change_watch::ChangeWatchers;
use chat_turn::ActiveTurn;
use limits_reading::{Readings, FIRST_READING_WAIT};
use task::shutdown_requested;

/// The agent holds no session: no id, no per-session state, no conversation
/// history between turns. Every op that touches a conversation names it by
/// session id; the bundle derives that session's capability context from the
/// id, and the bundle's session memory is the one store (each turn loads the
/// transcript saved under the op's id and saves the settled pair back to it).
pub struct Agent {
    bundle: Arc<AgentBundle>,
    /// The approval slots, and where their ids come from.
    approvals: Approvals,
    /// The ops held until the agent is idle.
    deferred: Deferred,
    /// The limits' readings: the one in flight, the first turn's wait for
    /// the load's, and the re-reads of an unsettled window.
    readings: Readings,
    internal_op_tx: Option<mpsc::WeakSender<AgentOp>>,
    /// A bundle being built, its candidate, and what the last build changed.
    rebuild: Rebuild,
    /// The turn in flight.
    turn: ActiveTurn,
    /// The watches of the sessions' records.
    change_watchers: ChangeWatchers,
}

impl Agent {
    /// Describe an agent in code: its model, capabilities, own tools and
    /// storage (see [`crate::AgentBuilder`]). `build` gives the bundle; put
    /// it behind the op queue with [`Agent::new`].
    pub fn builder() -> crate::AgentBuilder {
        crate::AgentBuilder::new()
    }

    pub fn new(bundle: AgentBundle) -> Self {
        Self {
            bundle: Arc::new(bundle),
            approvals: Approvals {
                pending: Arc::new(Mutex::new(HashMap::new())),
                next_id: Arc::new(AtomicU64::new(1)),
            },
            deferred: Deferred {
                ops: VecDeque::new(),
            },
            readings: Readings {
                generation: 0,
                task: None,
                first_pending: false,
                first_wait: FIRST_READING_WAIT,
                unsettled: 0,
            },
            internal_op_tx: None,
            rebuild: Rebuild {
                build: None,
                candidate: None,
                changed: Vec::new(),
            },
            turn: ActiveTurn {
                completion: None,
                cleanup: None,
                denied_stop: false,
            },
            change_watchers: ChangeWatchers {
                tasks: HashMap::new(),
            },
        }
    }

    /// Shorten how long the first turn waits for the load's reading.
    #[cfg(test)]
    pub(crate) fn with_first_reading_wait(mut self, wait: std::time::Duration) -> Self {
        self.readings.first_wait = wait;
        self
    }

    /// Start the agent loop on a background task. The returned task resolves
    /// only after every bounded capability-teardown attempt has settled;
    /// frontends should await it during shutdown so owned async resources do
    /// not silently outlive the process boundary.
    pub fn start(mut self) -> (mpsc::Sender<AgentOp>, mpsc::Receiver<AgentEvent>, AgentTask) {
        let (op_tx, op_rx) = mpsc::channel::<AgentOp>(32);
        let (event_tx, event_rx) = mpsc::channel::<AgentEvent>(1024);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        self.internal_op_tx = Some(op_tx.downgrade());

        let task = tokio::spawn(self.run(op_rx, event_tx, shutdown_rx));
        (op_tx, event_rx, AgentTask { shutdown_tx, task })
    }

    async fn run(
        mut self,
        op_rx: mpsc::Receiver<AgentOp>,
        event_tx: mpsc::Sender<AgentEvent>,
        mut shutdown_rx: watch::Receiver<bool>,
    ) {
        // Supervise the whole op loop rather than only its idle receive. This
        // lane can cancel initial lifecycle hooks, a rebuild, a slash command,
        // or any other in-progress operation that is not multiplexing the
        // ordinary op channel. The borrowed op loop future is dropped before
        // `self` is used for bounded teardown below.
        {
            // Every event passes the sink that keeps what each turn did.
            let op_loop = self.serve(op_rx, EventSink::recording(event_tx));
            tokio::pin!(op_loop);
            tokio::select! {
                biased;
                () = shutdown_requested(&mut shutdown_rx) => {}
                () = &mut op_loop => {}
            }
        }
        self.settle_cancelled_turn().await;
        self.retire_cancelled_build().await;
        self.stop_model_metadata_preload().await;
        // The harness is going away: a background job its model never ended
        // goes with it, with everything it started.
        self.bundle.session_states().end_jobs();
        self.bundle.shutdown(ShutdownBoundary::AgentShutdown).await;
    }

    /// Serve ops until a `Shutdown` arrives or the op channel closes with
    /// nothing deferred.
    async fn serve(&mut self, mut op_rx: mpsc::Receiver<AgentOp>, event_tx: EventSink) {
        // Establish the initial boundary here: every public `start` and direct
        // run path must reset stable externally-held capability instances
        // before the first op.
        self.bundle.reset_session().await;
        self.schedule_model_metadata_preload("").await;
        // Publish the immediately-known/configured window even if optional
        // endpoint discovery yields nothing. No op has named a conversation
        // yet, so the gauge covers no history; a frontend resuming a session
        // sends `LoadSession`, which republishes it. A successful probe later
        // queues a generation-keyed second refresh through
        // `ModelMetadataReady`.
        self.emit_context_usage("", &event_tx).await;
        while let Some(op) = self.next_op(&mut op_rx).await {
            if self.serve_op(op, &mut op_rx, &event_tx).await.is_break() {
                break;
            }
        }
    }

    /// The op to serve next, or `None` once the channel is closed.
    async fn next_op(&mut self, op_rx: &mut mpsc::Receiver<AgentOp>) -> Option<AgentOp> {
        // Drain any op deferred from a mid-turn / mid-compaction
        // boundary before taking a fresh one off the channel, so a
        // `/clear` typed during a turn is applied (in order) once the
        // agent is idle rather than dropped. A channel close
        // (`None`) ends the loop only when nothing is deferred.
        match self.deferred.next() {
            Some(op) => Some(op),
            None => op_rx.recv().await,
        }
    }

    /// `AgentOp::NewSession`: the session boundary with no session after it.
    async fn new_session(&mut self, event_tx: &EventSink) {
        self.bundle.reset_session().await;
        // No session now: every writer lock is let go.
        self.bundle.let_go_sessions(None);
        debug!("session cleared");
        let _ = event_tx.send(AgentEvent::SessionCleared).await;
    }

    /// `AgentOp::ReserveSessionId`: a new id for a conversation in `cwd`.
    async fn reserve_session_id(
        &mut self,
        cwd: &str,
        reply: tokio::sync::oneshot::Sender<Result<String, SessionOpError>>,
    ) {
        // Minting and the writer lock belong to session memory; the
        // caller names the id on every later op.
        let result = self
            .bundle
            .reserve_session_id(std::path::Path::new(cwd))
            .await;
        let _ = reply.send(result);
    }

    /// `AgentOp::LoadSession`: resume `session_id`.
    async fn load_session(
        &mut self,
        session_id: &str,
        reply: tokio::sync::oneshot::Sender<Result<Option<String>, SessionOpError>>,
        event_tx: &EventSink,
    ) {
        // Loading validates that the session exists and reads,
        // then runs the session boundary; turns reload the
        // transcript by the id they carry.
        match self.bundle.open_session(session_id).await {
            Ok(restored) => {
                self.bundle
                    .reset_session_of(session_id, SessionSource::Resume)
                    .await;
                // What happens from here on is this session's.
                event_tx.follow(session_id, &self.bundle);
                let _ = event_tx
                    .send(AgentEvent::SessionReset {
                        session_id: session_id.to_owned(),
                    })
                    .await;
                self.emit_context_usage(session_id, event_tx).await;
                let _ = reply.send(Ok(restored));
            }
            Err(error) => {
                let _ = reply.send(Err(error));
            }
        }
    }

    /// `AgentOp::ResetSession`: the session boundary for `session_id`.
    async fn reset_session_op(
        &mut self,
        session_id: &str,
        reply: tokio::sync::oneshot::Sender<()>,
        event_tx: &EventSink,
    ) {
        // A boundary takes no writer lock and lets go of none:
        // the TUI sends one for the session it left.
        self.bundle
            .reset_session_of(session_id, SessionSource::New)
            .await;
        event_tx.follow(session_id, &self.bundle);
        let _ = event_tx
            .send(AgentEvent::SessionReset {
                session_id: session_id.to_owned(),
            })
            .await;
        let _ = reply.send(());
    }
}

#[cfg(test)]
mod tests;
