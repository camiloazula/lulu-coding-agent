use std::sync::Arc;

use agent::{AgentBundle, AgentError, BuildAgentOptions};
use model::{Message, Part, Role};

use crate::turn::TurnOutcome;

/// `BuildAgentOptions` for rebuilding the engine's *main* bundle across
/// `SetModel` / `ReloadConfig` / `RefreshConfig`. The agent is
/// always the same single brain — composed prompt, full tool set, lifecycle-hook
/// capabilities (approval is injected per turn onto the `CapabilityContext`, not
/// baked into the bundle) — so only the model and config vary.
///
/// `existing` carries the bundle being replaced (if any) so `build_agent` can
/// skip re-instantiating every capability factory when nothing
/// discovery-relevant changed — see
/// [`capabilities_core::discover_external_cached`].
pub(super) fn build_main_agent_options(
    model: String,
    cfg: config::Config,
    existing: Option<&AgentBundle>,
) -> BuildAgentOptions {
    BuildAgentOptions {
        model: Some(model),
        config: Some(cfg),
        registry: existing.and_then(|b| b.registry.clone()),
        existing_capabilities: existing.map(|b| (Arc::clone(&b.config), b.capability_set())),
    }
}

/// Mint a fresh session id in the same `<timestamp>-<slug>` shape (and same
/// `[A-Za-z0-9_-]` charset) `sessions::store` uses, so the value the engine
/// generates up front for the run tree is one `save_session` accepts
/// verbatim. The slug is the cwd's directory name, sanitized.
pub(super) fn new_session_id(cwd: &std::path::Path) -> String {
    let ts = chrono::Utc::now().format("%Y%m%d-%H%M%S");
    let name = cwd.file_name().map_or_else(
        || "session".to_string(),
        |n| n.to_string_lossy().to_string(),
    );
    let sanitized: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let mut slug = String::new();
    let mut previous_dash = false;
    for c in sanitized.trim_matches('-').chars() {
        if c == '-' {
            if !previous_dash {
                slug.push(c);
            }
            previous_dash = true;
        } else {
            slug.push(c);
            previous_dash = false;
        }
        if slug.len() == 24 {
            break;
        }
    }
    let slug = if slug.is_empty() { "session" } else { &slug };
    format!("{ts}-{slug}")
}

/// Append capability-contributed per-request guidance to the leading system
/// message in a request working copy, matching the agent runtime's behavior.
pub(super) fn fold_system_suffix(messages: &mut [Message], suffix: &str) {
    let Some(first) = messages.first_mut() else {
        return;
    };
    if first.role != Role::System {
        return;
    }
    for part in &mut first.parts {
        if let Part::Text { content } = part {
            *content = format!("{content}\n\n{suffix}").into();
            return;
        }
    }
    first.parts.push(Part::Text {
        content: suffix.into(),
    });
}

/// Run a lifecycle hook for the context preview without allowing a capability
/// panic to tear down the engine task.
pub(super) async fn catch_hook<T>(
    fut: impl std::future::Future<Output = T>,
    cap_name: &str,
    hook: &str,
) -> Option<T> {
    use futures::FutureExt;
    match std::panic::AssertUnwindSafe(fut).catch_unwind().await {
        Ok(v) => Some(v),
        Err(p) => {
            tracing::warn!(
                capability = cap_name,
                hook,
                panic = %panic_message(&*p),
                "capability lifecycle hook panicked during context preview; treating as no-op"
            );
            None
        }
    }
}

fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "non-string panic payload".to_string()
    }
}

/// What the caller of [`Engine::handle_busy_op`] must do for the ops that
/// can't be fully handled while background work (a turn, a compaction) is
/// in flight. Everything else is handled inside and reports `Handled`.
pub(super) enum BusyDisposition {
    /// Fully handled — keep waiting on the in-flight work.
    Handled,
    /// `Cancel` arrived: stop the in-flight work, keep the engine alive.
    CancelWork,
    /// `Shutdown` arrived: stop the in-flight work and exit the run loop.
    Shutdown,
}

/// Outcome of [`Engine::multiplex_busy`]: either the in-flight future ran to
/// completion (carrying its output), or a control op interrupted it. The two
/// interrupting variants mirror [`BusyDisposition`]'s `CancelWork` / `Shutdown`
/// — each caller maps them onto its own outcome type.
pub(super) enum BusyResult<T> {
    /// The in-flight future finished; here is its output.
    Completed(T),
    /// A `Cancel` arrived mid-flight; the future was dropped, engine stays alive.
    Cancelled,
    /// A `Shutdown` arrived mid-flight; the caller must end the run loop.
    Shutdown,
}

/// How [`Engine::drive_turn`] resolved the in-flight turn task. Mirrors the four
/// ways a turn can end: it produced a [`TurnOutcome`], the agent itself errored,
/// the user cancelled (Esc), the task panicked, or a `Shutdown` arrived. The
/// caller records/persists only on `Completed`; every other variant leaves the
/// pre-turn history untouched.
pub(super) enum TurnDisposition {
    /// The turn finished and produced its outcome.
    Completed(TurnOutcome),
    /// The agent loop returned an error (surfaced to the CLI, history preserved).
    AgentError(AgentError),
    /// The user pressed Esc (or a `Cancel` op arrived); the task was aborted.
    Cancelled,
    /// The turn task panicked mid-flight.
    Panicked(tokio::task::JoinError),
    /// A `Shutdown` op arrived mid-turn; the run loop must end.
    ShutdownRequested,
}

/// Whether [`Engine::run_chat_turn`] wants the run loop to keep going or exit.
pub(super) enum TurnFlow {
    /// Turn handled (completed, errored, or cancelled) — continue the run loop.
    Continue,
    /// A `Shutdown` arrived during the turn or the trailing auto-compaction —
    /// the run loop must return.
    Shutdown,
}

/// Result of a history-maintenance run (shared by the manual `/compact` op and
/// the after-turn auto trigger). The engine maps the capability's
/// [`capabilities_core::HistoryMaintenanceOutcome`] plus its own
/// cancel/shutdown control flow onto these.
pub(super) enum CompactOutcome {
    /// Compaction landed; history shrank from `before` to `after` messages.
    Applied { before: usize, after: usize },
    /// The maintainer declined to change history — below its auto-threshold,
    /// too short, or a genuine no-op. Not an error; history is untouched.
    Unchanged,
    /// A `Cancel` arrived mid-compaction; history is untouched.
    Cancelled,
    /// A `Shutdown` arrived mid-compaction; the caller must end the run loop.
    Shutdown,
    /// No compaction capability is loaded (there is no maintainer to ask).
    Unavailable,
    /// The maintainer attempted a pass but the result was unacceptable (it
    /// didn't shrink, or would have wiped the conversation). History is left
    /// untouched. `reason` is the maintainer's own wording, surfaced verbatim.
    Failed { reason: String },
}
