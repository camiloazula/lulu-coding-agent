use std::sync::Arc;

use crate::{AgentBundle, BuildAgentOptions, SettledTurn, TurnError};
use model::ModelRef;

/// `BuildAgentOptions` for rebuilding the agent's *main* bundle across
/// `SetModel` / `ReloadConfig` / `RefreshConfig`. The agent is
/// always the same single brain — composed prompt, full tool set, lifecycle-hook
/// capabilities (approval is injected per turn onto the `CapabilityContext`, not
/// baked into the bundle) — so only the model and config vary.
///
/// `existing` carries the bundle being replaced (if any) so `build_agent` can
/// skip re-instantiating every capability factory when nothing
/// discovery-relevant changed — see
/// [`capabilities_core::discover_external_cached`] — and so every session's
/// capability state survives the rebuild. Its storage and own tools carry
/// over, and so does its own model while no `model` is selected.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn build_main_agent_options(
    model: Option<ModelRef>,
    cfg: config::Config,
    existing: Option<&AgentBundle>,
) -> BuildAgentOptions {
    BuildAgentOptions {
        model_impl: if model.is_none() {
            existing.and_then(AgentBundle::custom_model)
        } else {
            None
        },
        model,
        config: Some(cfg),
        storage: existing.and_then(|b| b.storage().cloned()),
        tools: existing.map(AgentBundle::own_tools).unwrap_or_default(),
        registry: existing.map(|b| Arc::clone(&b.registry)),
        credentials: existing.and_then(AgentBundle::credentials),
        secret_store: existing.and_then(AgentBundle::secret_store),
        existing_capabilities: existing.map(|b| {
            (
                Arc::clone(&b.config),
                b.capability_set(),
                b.session_states(),
            )
        }),
    }
}

/// Why in-flight work (a turn, a compaction, a gated action) stopped before
/// it finished: an op that arrived while it ran
/// ([`Agent::handle_busy_op`]) interrupted it.
pub(super) enum Interrupted {
    /// `Cancel` or a session-reset barrier arrived: the in-flight work stops,
    /// the agent stays alive.
    Cancelled,
    /// `Shutdown` arrived: the in-flight work stops and the op loop ends.
    Shutdown,
}

/// The op loop must end: a `Shutdown` arrived.
pub(super) struct Shutdown;

/// How [`Agent::drive_turn`] resolved the in-flight turn task when no op
/// interrupted it: it settled, the turn failed (the conversation could not
/// be loaded or the agent errored), or the task panicked. The caller records
/// and saves the pair only on `Settled`; a cancel saves the request with an
/// interruption marker, and every other end leaves the saved conversation
/// untouched.
pub(super) enum TurnTaskEnd {
    /// The turn settled with a final answer.
    Settled(SettledTurn),
    /// The turn failed (surfaced to the CLI, history preserved).
    Failed(TurnError),
    /// The turn task panicked mid-flight.
    Panicked(tokio::task::JoinError),
}

/// Result of a history-maintenance run that no op interrupted (shared by the
/// manual `/compact` op and the after-turn auto trigger). The agent maps the
/// capability's [`capabilities_core::HistoryMaintenanceOutcome`] onto these.
/// The maintainer, not the agent, writes any rewrite to session memory.
pub(super) enum CompactionEnd {
    /// Compaction landed in session memory; history shrank from `before` to
    /// `after` messages.
    Applied { before: usize, after: usize },
    /// The maintainer declined to change history — below its auto-threshold,
    /// too short, or a genuine no-op. Not an error; history is untouched.
    Unchanged,
    /// No compaction capability is loaded (there is no maintainer to ask).
    Unavailable,
    /// The maintainer attempted a pass but the result was unacceptable (it
    /// didn't shrink, would have wiped the conversation, or the store failed),
    /// or there is no session memory to compact. History is left untouched.
    /// `reason` is surfaced verbatim.
    Failed { reason: String },
}

/// `model`, naming the provider's new name when `renames` (`(old, new)`) renames
/// it: a selection that is not the config's own moves with its provider, as the
/// config's model does (`Config::rename_provider`).
pub(super) fn follow_renames(
    model: ModelRef,
    renames: &[(model::ProviderName, model::ProviderName)],
) -> ModelRef {
    match renames.iter().find(|(old, _)| *old == model.provider) {
        Some((_, new)) => ModelRef {
            provider: new.clone(),
            id: model.id,
        },
        None => model,
    }
}
