//! The plugins capability's session boundaries: a plugin's `session_start`
//! and `session_end` hooks.

use std::sync::atomic::Ordering;

use async_trait::async_trait;
use capabilities_core::plugin_wire::{
    AckReply, HookPoint, SessionEndIn, SessionEndReason, SessionSource,
};
use capabilities_core::Lifecycle;

use crate::runner::{run_hook, AsyncStart};

use super::PluginsCapability;

#[async_trait]
impl Lifecycle for PluginsCapability {
    async fn reset_session(&self, source: SessionSource) {
        self.state.started.store(true, Ordering::SeqCst);
        self.next_turn();
        self.session_start(source).await;
    }

    /// Close the door on `async` hooks, kill the ones that run, then run
    /// every plugin's `session_end` once, an `async` one waited for up to its
    /// timeout and then killed. Called again, it only kills again.
    async fn shutdown(&self, reason: SessionEndReason) {
        let first = !self.state.closed.swap(true, Ordering::SeqCst);
        self.state.egress.shutdown().await;
        let active = self.active();
        for entry in active.iter() {
            entry.processes.kill_all().await;
        }
        if !first {
            return;
        }
        let cwd = self.workspace_cwd();
        for entry in active.iter() {
            let Some(spec) = entry.spec(HookPoint::SessionEnd) else {
                continue;
            };
            let input = SessionEndIn {
                protocol: capabilities_core::plugin_wire::Protocol,
                plugin: entry.plugin.name.clone(),
                cwd: cwd.clone(),
                reason,
            };
            let run = self.run_context(entry, "");
            if spec.is_async {
                // The event that closes the session: started after the kill
                // above, its reply unread. Nothing outlives lulu, so it is
                // waited for up to its timeout, and then its group is killed;
                // the dispatcher's deadline, cancelling this, kills it too.
                if let AsyncStart::Started = entry.processes.start_for(
                    &run,
                    HookPoint::SessionEnd,
                    spec,
                    input,
                    spec.timeout,
                ) {
                    entry.processes.wait_all().await;
                }
            } else {
                let _ = run_hook::<AckReply>(&run, HookPoint::SessionEnd, spec, input).await;
            }
        }
    }
}
