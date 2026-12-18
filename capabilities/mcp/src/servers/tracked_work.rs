//! The work the servers track: the background refresh, the operations that
//! run on the servers, and what is retired when either ends.

use std::collections::BTreeMap;
use std::future::Future;
use std::sync::{Arc, Mutex, RwLock, Weak};

use capabilities_core::RecoverPoisonedLock;

use crate::error::McpError;
use crate::server_config::ServerConfig;

use super::connections::ClientEntry;
use super::{McpServers, McpState, RefreshJob};

/// The tracked work of [`McpServers`](super::McpServers), behind the one
/// lock it had before it was a part.
pub(super) struct TrackedWork {
    pub(super) control: Mutex<RefreshControl>,
}

#[derive(Default)]
pub(super) struct RefreshControl {
    pub(super) generation: u64,
    background: Option<BackgroundRefresh>,
    retired: Vec<tokio::sync::oneshot::Receiver<()>>,
    operations: BTreeMap<u64, ActiveOperation>,
    next_operation_id: u64,
    /// Defaults closed: stable frontend handles also exist while MCP is
    /// disabled, and only enabled bundle configuration opens admission.
    pub(super) accepting_work: bool,
}

struct BackgroundRefresh {
    cancel: tokio::sync::oneshot::Sender<()>,
    done: tokio::sync::oneshot::Receiver<()>,
}

struct ActiveOperation {
    abort: tokio::task::AbortHandle,
    done: tokio::sync::oneshot::Receiver<()>,
}

struct OperationCompletion {
    manager: Weak<McpServers>,
    operation_id: u64,
    done: Option<tokio::sync::oneshot::Sender<()>>,
}

struct AbortOnDrop {
    abort: Option<tokio::task::AbortHandle>,
}

impl AbortOnDrop {
    fn new(abort: tokio::task::AbortHandle) -> Self {
        Self { abort: Some(abort) }
    }

    fn disarm(&mut self) {
        self.abort = None;
    }
}

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        if let Some(abort) = self.abort.take() {
            abort.abort();
        }
    }
}

impl Drop for OperationCompletion {
    fn drop(&mut self) {
        if let Some(manager) = self.manager.upgrade() {
            manager.finish_operation(self.operation_id);
        }
        // This is deliberately last: a shutdown that owns the corresponding
        // receiver does not resume until the task has finished all lifecycle
        // bookkeeping as well as the remote operation itself.
        if let Some(done) = self.done.take() {
            let _ = done.send(());
        }
    }
}

impl McpServers {
    /// Applies the servers to run, or `None` with the capability off: then no
    /// work is taken and the servers published are none.
    pub(crate) fn begin_configure(
        &self,
        state_store: &RwLock<McpState>,
        servers: Option<BTreeMap<String, ServerConfig>>,
        force: bool,
    ) -> Option<RefreshJob> {
        // Publication and generation advancement share this lock. That makes
        // concurrent configure/reload calls linearizable: an older caller can
        // never publish its config after a newer generation has started.
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
        refresh.accepting_work = servers.is_some();
        let servers = servers.unwrap_or_default();
        let unchanged = state_store.read().recover_poisoned().servers == servers;
        if !force && unchanged {
            return None;
        }
        Some(Self::begin_refresh_locked(
            &mut refresh,
            state_store,
            servers,
        ))
    }

    pub(crate) fn begin_reload(
        &self,
        state_store: &RwLock<McpState>,
        servers: BTreeMap<String, ServerConfig>,
        lifecycle_epoch: u64,
    ) -> Option<RefreshJob> {
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
        if !refresh.accepting_work || refresh.generation != lifecycle_epoch {
            return None;
        }
        Some(Self::begin_refresh_locked(
            &mut refresh,
            state_store,
            servers,
        ))
    }

    pub(crate) fn work_ticket(&self) -> Option<u64> {
        let refresh = self.tracked_work.control.lock().recover_poisoned();
        refresh.accepting_work.then_some(refresh.generation)
    }

    fn begin_refresh_locked(
        refresh: &mut RefreshControl,
        state_store: &RwLock<McpState>,
        servers: BTreeMap<String, ServerConfig>,
    ) -> RefreshJob {
        if let Some(background) = refresh.background.take() {
            Self::retire_background(refresh, background);
        }
        Self::retire_operations(refresh);
        refresh.generation = refresh.generation.wrapping_add(1).max(1);
        let generation = refresh.generation;
        *state_store.write().recover_poisoned() = McpState {
            refreshing: true,
            servers: servers.clone(),
            tools: Vec::new(),
            aliases: Vec::new(),
            alias_notes: BTreeMap::new(),
            errors: BTreeMap::new(),
            generation,
        };
        RefreshJob {
            generation,
            servers,
        }
    }

    pub(crate) fn register_background(
        &self,
        generation: u64,
        cancel: tokio::sync::oneshot::Sender<()>,
        done: tokio::sync::oneshot::Receiver<()>,
    ) -> bool {
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
        if refresh.generation == generation {
            let background = BackgroundRefresh { cancel, done };
            if let Some(previous) = refresh.background.replace(background) {
                Self::retire_background(&mut refresh, previous);
            }
            true
        } else {
            // A newer configure won the race between spawning this task and
            // registering its cancellation handle. Retain its completion so a
            // later shutdown still joins this stale generation.
            Self::retire_background(&mut refresh, BackgroundRefresh { cancel, done });
            false
        }
    }

    fn retire_background(refresh: &mut RefreshControl, background: BackgroundRefresh) {
        let _ = background.cancel.send(());
        Self::reap_retired(refresh);
        refresh.retired.push(background.done);
    }

    fn reap_retired(refresh: &mut RefreshControl) {
        refresh.retired.retain_mut(|completion| {
            matches!(
                completion.try_recv(),
                Err(tokio::sync::oneshot::error::TryRecvError::Empty)
            )
        });
    }

    fn retire_operations(refresh: &mut RefreshControl) {
        Self::reap_retired(refresh);
        for operation in std::mem::take(&mut refresh.operations).into_values() {
            operation.abort.abort();
            refresh.retired.push(operation.done);
        }
    }

    fn reserve_operation(&self) -> Result<(u64, u64), McpError> {
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
        if !refresh.accepting_work {
            return Err(McpError::ShutDown);
        }
        refresh.next_operation_id = refresh.next_operation_id.wrapping_add(1).max(1);
        Ok((refresh.generation, refresh.next_operation_id))
    }

    fn register_operation(
        &self,
        generation: u64,
        operation_id: u64,
        operation: ActiveOperation,
    ) -> bool {
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
        if refresh.accepting_work && refresh.generation == generation {
            refresh.operations.insert(operation_id, operation);
            true
        } else {
            // The start gate means no MCP work has run yet. Abort the private
            // runtime task and retain its completion until its drop guard has
            // observed cancellation.
            operation.abort.abort();
            Self::reap_retired(&mut refresh);
            refresh.retired.push(operation.done);
            false
        }
    }

    fn finish_operation(&self, operation_id: u64) {
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
        refresh.operations.remove(&operation_id);
        Self::reap_retired(&mut refresh);
    }

    pub(crate) async fn run_tracked<F, Fut, T>(self: Arc<Self>, operation: F) -> Result<T, McpError>
    where
        F: FnOnce(Arc<McpServers>, u64) -> Fut + Send + 'static,
        Fut: Future<Output = Result<T, McpError>> + Send + 'static,
        T: Send + 'static,
    {
        let (generation, operation_id) = self.reserve_operation()?;
        let (start_tx, start_rx) = tokio::sync::oneshot::channel();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        let completion = OperationCompletion {
            manager: Arc::downgrade(&self),
            operation_id,
            done: Some(done_tx),
        };
        let worker_manager = self.clone();
        let task = self.runtime()?.spawn(async move {
            // Constructed before spawn, this guard is dropped even if lifecycle
            // cancellation aborts the task before its first poll.
            let _completion = completion;
            start_rx.await.map_err(|_| McpError::CancelledBeforeStart)?;
            operation(worker_manager, generation).await
        });
        // Tokio detaches a task when its JoinHandle is dropped. A turn-level
        // cancellation must abort the remote MCP request instead of allowing
        // a possibly mutating call to continue until its timeout.
        let mut abort_on_drop = AbortOnDrop::new(task.abort_handle());
        let registered = self.register_operation(
            generation,
            operation_id,
            ActiveOperation {
                abort: task.abort_handle(),
                done: done_rx,
            },
        );
        if registered {
            let _ = start_tx.send(());
        }
        let result = task.await;
        abort_on_drop.disarm();
        match result {
            Ok(result) => result,
            Err(error) if error.is_cancelled() => Err(McpError::Cancelled),
            Err(error) => Err(McpError::Worker {
                error: Arc::new(error),
            }),
        }
    }

    pub(crate) fn finish_background(&self, generation: u64) {
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
        if refresh.generation == generation {
            refresh.background = None;
        }
    }

    pub(crate) fn cancel_refresh(
        &self,
        state_store: &RwLock<McpState>,
        clear_state: bool,
    ) -> (Vec<tokio::sync::oneshot::Receiver<()>>, Vec<ClientEntry>) {
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
        Self::retire_operations(&mut refresh);
        Self::reap_retired(&mut refresh);
        let mut completions = std::mem::take(&mut refresh.retired);
        if let Some(background) = refresh.background.take() {
            let _ = background.cancel.send(());
            completions.push(background.done);
        }
        if clear_state {
            refresh.accepting_work = false;
        }
        refresh.generation = refresh.generation.wrapping_add(1).max(1);
        // Detach exactly the connections owned by the generation being
        // cancelled while the refresh gate still excludes new adoption. A
        // non-shutdown disconnect reopens immediately at the new generation;
        // those successor connections must not be swept up after we await old
        // operation completion below.
        let clients = std::mem::take(&mut *self.connections.clients.lock().recover_poisoned())
            .into_values()
            .collect();
        let mut state = state_store.write().recover_poisoned();
        if clear_state {
            *state = McpState {
                generation: refresh.generation,
                ..McpState::default()
            };
        } else {
            state.generation = refresh.generation;
            state.refreshing = false;
        }
        (completions, clients)
    }

    #[cfg(test)]
    pub(crate) fn has_background_refresh(&self) -> bool {
        let mut refresh = self.tracked_work.control.lock().recover_poisoned();
        Self::reap_retired(&mut refresh);
        refresh.background.is_some() || !refresh.retired.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn has_active_operations(&self) -> bool {
        !self
            .tracked_work
            .control
            .lock()
            .recover_poisoned()
            .operations
            .is_empty()
    }

    #[cfg(test)]
    pub(crate) fn hold_retired_completion(&self) -> tokio::sync::oneshot::Sender<()> {
        let (release, completion) = tokio::sync::oneshot::channel();
        self.tracked_work
            .control
            .lock()
            .recover_poisoned()
            .retired
            .push(completion);
        release
    }
}
