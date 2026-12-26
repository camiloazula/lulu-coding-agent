//! The other path, for `async` hooks: started, tracked, never awaited, at
//! most [`MAX_ASYNC`] of one plugin at once, each killed after
//! [`ASYNC_LIFETIME`].

use std::sync::Mutex;
use std::time::Duration;

use capabilities_core::plugin_wire::{HookPoint, HookRequest};
use capabilities_core::process::{terminate_and_reap, KillGroupOnDrop, ProcessGroup};
use capabilities_core::RecoverPoisonedLock;
use serde::Serialize;
use tokio::process::Child;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use crate::hooks::HookSpec;

use super::{
    drain_to_log, feed, prepare, spawn_hook, PreparedHook, Reason, RunContext, ASYNC_LIFETIME,
    MAX_ASYNC,
};

/// What starting an `async` hook came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AsyncStart {
    /// The process runs in the background.
    Started,
    /// [`MAX_ASYNC`] of this plugin's processes still run: the event was
    /// dropped and logged, not queued.
    Dropped,
    /// It could not be started.
    Failed(Reason),
}

struct RunningHook {
    kill: oneshot::Sender<()>,
    handle: JoinHandle<()>,
}

/// One plugin's running `async` processes.
#[derive(Default)]
pub struct AsyncProcesses {
    slots: Mutex<Vec<RunningHook>>,
}

impl AsyncProcesses {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// How many processes still run.
    #[must_use]
    pub fn running(&self) -> usize {
        let mut slots = self.slots.lock().recover_poisoned();
        slots.retain(|slot| !slot.handle.is_finished());
        slots.len()
    }

    /// Start `spec`'s command for `point` with `input` in the background: the
    /// request is written and stdin closed, both outputs go to the debug log,
    /// and the reply is never read. A ninth process is dropped, and each one
    /// is killed after [`ASYNC_LIFETIME`].
    pub fn start(
        &self,
        ctx: &RunContext,
        point: HookPoint,
        spec: &HookSpec,
        input: impl Serialize,
    ) -> AsyncStart {
        self.start_for(ctx, point, spec, input, ASYNC_LIFETIME)
    }

    /// [`Self::start`] with a `lifetime` of the caller's choosing (a test
    /// that checks the kill need not wait a minute).
    pub fn start_for(
        &self,
        ctx: &RunContext,
        point: HookPoint,
        spec: &HookSpec,
        input: impl Serialize,
        lifetime: Duration,
    ) -> AsyncStart {
        let method = point.as_str();
        let mut slots = self.slots.lock().recover_poisoned();
        slots.retain(|slot| !slot.handle.is_finished());
        if slots.len() >= MAX_ASYNC {
            tracing::warn!(
                plugin = %ctx.plugin, hook = %method,
                "async hook dropped: {MAX_ASYNC} of this plugin's processes still run"
            );
            return AsyncStart::Dropped;
        }
        let failed = |reason: Reason| {
            tracing::warn!(plugin = %ctx.plugin, hook = %method, "async hook failed: {reason}");
            AsyncStart::Failed(reason)
        };
        let params = match serde_json::to_value(input) {
            Ok(params) => params,
            Err(error) => return failed(Reason::BadJson(error.to_string())),
        };
        let request = HookRequest::for_hook(point, params);
        let prepared = match prepare(ctx, method, spec, &request) {
            Ok(prepared) => prepared,
            Err(why) => return failed(why.reason(ctx, method)),
        };
        let PreparedHook {
            mut command,
            line,
            launch,
        } = prepared;
        let (mut child, group) = match spawn_hook(&mut command, launch.as_ref()) {
            Ok(spawned) => spawned,
            Err(error) => {
                tracing::debug!(plugin = %ctx.plugin, hook = %method, "spawn failed: {error}");
                return failed(Reason::Spawn);
            }
        };
        // Made before the task, so a task dropped before it ever ran still
        // kills the group.
        let guard = KillGroupOnDrop::new(group.clone());
        let (kill, killed) = oneshot::channel();
        let (plugin, hook) = (ctx.plugin.clone(), method.to_owned());
        // Stderr is read from the start, where a launcher that refused its
        // plan says why.
        if let Some(stderr) = child.stderr.take() {
            tokio::spawn(drain_to_log(stderr, plugin.clone(), hook.clone(), launch));
        }
        let watched = AsyncHook {
            line,
            plugin,
            hook,
            lifetime,
        };
        let handle = tokio::spawn(async move {
            supervise((child, group), guard, watched, killed).await;
        });
        slots.push(RunningHook { kill, handle });
        AsyncStart::Started
    }

    /// Kill every process still running and wait until each is gone: at
    /// `session_end`, and when the plugin is turned off.
    pub async fn kill_all(&self) {
        let slots = std::mem::take(&mut *self.slots.lock().recover_poisoned());
        for RunningHook { kill, handle } in slots {
            let _ = kill.send(());
            let _ = handle.await;
        }
    }

    /// Wait until every process still running has exited or outlived its
    /// lifetime, and its group is killed. A caller that stops waiting (a
    /// deadline cancels this future) drops each process's kill switch, which
    /// kills it at once: nothing is left running.
    pub async fn wait_all(&self) {
        let slots = std::mem::take(&mut *self.slots.lock().recover_poisoned());
        for RunningHook { kill, handle } in slots {
            let _ = handle.await;
            drop(kill);
        }
    }
}

impl Drop for AsyncProcesses {
    fn drop(&mut self) {
        // A dropped task drops its child, and `kill_on_drop` ends it.
        for slot in self.slots.get_mut().recover_poisoned().drain(..) {
            slot.handle.abort();
        }
    }
}

/// The `async` hook one process runs: the request `line` it is fed, the
/// `plugin` and the `hook` its log lines name, and the `lifetime` it may run
/// for.
struct AsyncHook {
    line: String,
    plugin: String,
    hook: String,
    lifetime: Duration,
}

/// Feed one `async` process its request, log what it writes, and end it when
/// it exits, outlives `watched`'s lifetime, or is told to stop. The request
/// is written inside the race, so a program that never reads a large one is
/// still killed on time. However it ends, `group` (the process and all it
/// started) is killed and the process reaped; a dropped task kills the group
/// through `guard`.
async fn supervise(
    (mut child, group): (Child, Option<ProcessGroup>),
    mut guard: KillGroupOnDrop,
    watched: AsyncHook,
    killed: oneshot::Receiver<()>,
) {
    let AsyncHook {
        line,
        plugin,
        hook,
        lifetime,
    } = watched;
    // Stderr was taken by the start, which reads the launcher's refusal.
    if let Some(stdout) = child.stdout.take() {
        tokio::spawn(drain_to_log(stdout, plugin.clone(), hook.clone(), None));
    }
    let stdin = child.stdin.take();
    let run = async {
        if let Some(stdin) = stdin {
            feed(stdin, line).await;
        }
        let _ = child.wait().await;
    };
    tokio::select! {
        () = run => {}
        () = tokio::time::sleep(lifetime) => {
            tracing::warn!(plugin = %plugin, hook = %hook, "async hook killed after {} s", lifetime.as_secs());
        }
        _ = killed => {}
    }
    terminate_and_reap(&mut child, group.as_ref()).await;
    guard.disarm();
}
