//! A rebuild of the agent's bundle: the build in flight, the candidate it
//! made, and what the last rebuild changed for the op that asked for it to
//! tell.

use std::sync::Arc;

use model::ModelRef;
use tracing::{debug, warn};

use super::build_thread::{spawn_agent_build, AgentBuildReceiver, AgentBuildThreadResult};
use super::events::AgentEvent;
use super::limits_reading::model_identity;
use super::recorder::{EventOut, EventSink};
use super::{kept, Agent, RebuildError};
use crate::{AgentBundle, BundleOptions, ShutdownBoundary};

/// A bundle being built, the candidate it made until it is adopted or shut
/// down, and what the last build changed.
pub(super) struct Rebuild {
    /// A bundle build remains agent-owned while its blocking task runs. Tokio
    /// cannot abort a `spawn_blocking` closure once it starts; retaining the
    /// handle here lets out-of-band shutdown join and explicitly retire a
    /// candidate whose adoption future was cancelled.
    pub(super) build: Option<AgentBuildReceiver>,
    /// Completed, configured candidate held across every awaited retirement
    /// step until it is either adopted or explicitly shut down.
    pub(super) candidate: Option<AgentBundle>,
    /// What the last rebuild changed (its model, its tools) and kept in the
    /// sessions that had not chosen a setting whose default it changed
    /// ([`kept`](super::kept)), for the op that asked for the rebuild to tell
    /// the frontend.
    pub(super) changed: Vec<AgentEvent>,
}

impl Agent {
    /// Build a fresh bundle on its own thread and adopt it. Expected model/config
    /// failures are returned by `build_bundle` and retain their details; a
    /// programming panic remains a distinct blocking-task failure. Adoption —
    /// replacing `self.bundle` — happens in exactly one place. Approval needs no
    /// re-wiring on rebuild: the interactive channel is injected per turn (see
    /// [`approval::approval_channel`](super::approval::approval_channel)).
    /// Per-session capability state carries over
    /// through [`BundleOptions::existing_capabilities`]. `session_id` is
    /// the conversation whose gauge the metadata probe refreshes. Returns the
    /// resolved model name.
    pub(super) async fn rebuild_and_adopt(
        &mut self,
        options: BundleOptions,
        err_label: &str,
        session_id: &str,
    ) -> Result<Option<ModelRef>, RebuildError> {
        let label = err_label.to_string();
        debug_assert!(self.rebuild.build.is_none());
        // The defaults before: a session that never chose keeps them.
        let before = self.bundle.live_settings();
        self.rebuild.build =
            Some(
                spawn_agent_build(options).map_err(|error| RebuildError::StartThread {
                    label: label.clone(),
                    error,
                })?,
            );
        let result = match self.rebuild.build.as_mut() {
            Some(build) => build.await,
            None => return Err(RebuildError::BuildTracking { label }),
        };
        // The completed JoinHandle yielded its output above and no longer owns
        // it. Clear the slot before adopting or reporting that result.
        self.rebuild.build = None;
        match result {
            Ok(AgentBuildThreadResult::Finished(Ok(new_bundle))) => {
                self.rebuild.candidate = Some(new_bundle);
                let candidate = self.rebuild.candidate.as_ref().ok_or_else(|| {
                    RebuildError::CandidateTracking {
                        label: label.clone(),
                    }
                })?;
                let resolved = candidate.model.clone();
                self.bundle
                    .shutdown_retired(candidate, ShutdownBoundary::BundleRebuild)
                    .await;
                // The compactor is taken from the bundle's capabilities on
                // demand and the model is passed per call, so a model swap
                // needs no compactor rebuild here.
                let candidate =
                    self.rebuild
                        .candidate
                        .take()
                        .ok_or_else(|| RebuildError::CandidateGone {
                            label: label.clone(),
                        })?;
                // Another model, or the same one with other settings: what the
                // server can hold may have changed, so a limit learned from its
                // refusal goes, the replaced model's and the new one's. A
                // rebuild for anything else (a mode, an effort, a profile)
                // keeps it.
                let replaced = Arc::clone(self.bundle.runner.model());
                // What the trace says of the rebuild: the model and the
                // tools before, against the new bundle's.
                let (model_was, tools_were) =
                    (self.bundle.model.clone(), self.bundle.runner.tool_defs());
                self.bundle = Arc::new(candidate);
                if model_was != self.bundle.model {
                    self.rebuild.changed.push(AgentEvent::ModelChanged {
                        was: model_was,
                        is: self.bundle.model.clone(),
                    });
                }
                if let Some(tools) =
                    kept::tools_changed(&tools_were, &self.bundle.runner.tool_defs())
                {
                    self.rebuild.changed.push(tools);
                }
                let changed = kept::changed_defaults(&before, &self.bundle.live_settings());
                self.rebuild
                    .changed
                    .extend(kept::keep_in(&self.bundle.session_states(), &changed));
                let adopted = self.bundle.runner.model();
                if model_identity(replaced.as_ref()) != model_identity(adopted.as_ref()) {
                    replaced.memory_limit(None);
                    adopted.memory_limit(None);
                    // Its window may be read again, too.
                    self.readings.unsettled = 0;
                }
                self.schedule_model_metadata_preload(session_id).await;
                Ok(resolved)
            }
            Ok(AgentBuildThreadResult::Finished(Err(error))) => {
                Err(RebuildError::Build { label, error })
            }
            Ok(AgentBuildThreadResult::Panicked(message)) => {
                Err(RebuildError::Panicked { message })
            }
            Err(error) => Err(RebuildError::Stopped { error }),
        }
    }

    pub(super) async fn retire_cancelled_build(&mut self) {
        if let Some(build) = self.rebuild.build.take() {
            match build.await {
                Ok(AgentBuildThreadResult::Finished(Ok(candidate))) => {
                    self.rebuild.candidate = Some(candidate);
                }
                Ok(AgentBuildThreadResult::Finished(Err(error))) => {
                    debug!(%error, "cancelled bundle build settled with an expected error");
                }
                Ok(AgentBuildThreadResult::Panicked(error)) => {
                    warn!(%error, "cancelled bundle build task failed while settling shutdown");
                }
                Err(error) => {
                    warn!(%error, "cancelled bundle build channel closed unexpectedly");
                }
            }
        }
        if let Some(candidate) = self.rebuild.candidate.take() {
            // The cancelled adoption future never installed this bundle, but
            // synchronous configuration may have opened shared or
            // candidate-owned async resources. Retire every candidate before
            // shutting down the live bundle; hooks are idempotent for shared
            // Arcs present in both.
            candidate.shutdown(ShutdownBoundary::CancelledBuild).await;
        }
    }

    /// Rebuild the agent bundle from a freshly-edited `cfg`, preserving the
    /// current model selection (falling back to `cfg.model` when the agent
    /// started without one). Shared by `ReloadConfig` (reply-bearing) and
    /// `RefreshConfig` (fire-and-forget). `renames` are the providers the new
    /// config renames, `(old, new)`: after a successful rebuild each session's
    /// effort and thinking switch move with the name, as the saved defaults do
    /// (`Config::move_effort`, `Config::move_thinking`). A provider the old config
    /// had, the new one has not and no rename moved was deleted (or renamed by
    /// hand): its levels are forgotten, so a provider added later under that name
    /// starts at the saved default. A rebuild that fails moves and forgets nothing.
    async fn reload_from_config(
        &mut self,
        cfg: config::Config,
        renames: &[(model::ProviderName, model::ProviderName)],
        session_id: &str,
    ) -> Result<Option<ModelRef>, RebuildError> {
        // The selection survives a reload, unless its provider was configured
        // and no longer is (the user deleted it): then it goes, and the rebuild
        // lands on the same "no model configured" a fresh install starts in,
        // not on a handle that fails every turn naming a provider that is gone.
        // A rename whose new name is not configured in `cfg` moved nothing.
        let renames = &crate::bundle::effort::renames_in(&cfg, renames);
        let removed = |model: &ModelRef| {
            self.bundle.config.providers.contains_key(&model.provider)
                && !cfg.providers.contains_key(&model.provider)
        };
        // A selection that is not the config's (`-m provider:model`, or one made
        // in the session) follows its provider through a rename: the config's own
        // model moved with the name already (`Config::rename_provider`).
        let model = self
            .bundle
            .model
            .clone()
            .map(|model| follow_renames(model, renames))
            .filter(|model| !removed(model))
            .or_else(|| cfg.model.clone());
        let gone = crate::bundle::effort::removed_providers(&self.bundle.config, &cfg, renames);
        let options = build_main_agent_options(model, cfg, Some(&self.bundle));
        let result = self
            .rebuild_and_adopt(options, "failed to apply config change", session_id)
            .await;
        if result.is_ok() {
            crate::bundle::effort::forget_session_reasoning(&self.bundle.session_states(), &gone);
            crate::bundle::effort::move_session_reasoning(&self.bundle.session_states(), renames);
        }
        result
    }

    /// `AgentOp::SetModel`: rebuild the bundle on `model`.
    pub(super) async fn set_model(
        &mut self,
        model: ModelRef,
        cfg: Option<config::Config>,
        session_id: &str,
        reply: tokio::sync::oneshot::Sender<Result<Option<ModelRef>, RebuildError>>,
        event_tx: &EventSink,
    ) {
        // `ModelRef` is only the SHAPE of a selection: any valid name
        // parses. A name that no configured provider answers to is
        // refused here, naming the ones that are, before anything is
        // rebuilt or saved.
        // Build a fresh bundle with the new model selection.
        // Prefer the caller's `cfg` so any api_key / base_url
        // edits the CLI just persisted land in the rebuilt
        // provider client — without it the bundle would inherit
        // the agent's stale `bundle.config` and a model swap
        // after an api_key change would still 401. The old
        // bundle drops when self.bundle is replaced; nothing in
        // flight references it because SetModel is only
        // delivered between turns.
        let mut cfg = cfg.unwrap_or_else(|| (*self.bundle.config).clone());
        if let Err(error) = providers::resolver::protocol_for(&model.provider, &cfg) {
            let _ = reply.send(Err(RebuildError::Resolve(error)));
            return;
        }
        cfg.model = Some(model.clone());
        // The caller's config is the newest one: a provider it no
        // longer has is gone here as in a reload.
        let gone = crate::bundle::effort::removed_providers(&self.bundle.config, &cfg, &[]);
        let options = build_main_agent_options(Some(model), cfg, Some(&self.bundle));
        let result = self
            .rebuild_and_adopt(options, "failed to build agent for that model", session_id)
            .await;
        self.emit_after_rebuild(event_tx).await;
        if result.is_ok() {
            crate::bundle::effort::forget_session_reasoning(&self.bundle.session_states(), &gone);
            // The model's discovered/configured window may differ
            // from the previous one. Publish the complete new
            // request breakdown now so the status meter cannot keep
            // showing the old model's usage until the next turn.
            self.emit_context_usage(session_id, event_tx).await;
            self.emit_slash_commands(session_id, event_tx).await;
        }
        let _ = reply.send(result);
    }

    /// `AgentOp::ReloadConfig`: rebuild the bundle on `cfg`, answering `reply`.
    pub(super) async fn reload_config(
        &mut self,
        cfg: config::Config,
        renames: &[(model::ProviderName, model::ProviderName)],
        session_id: &str,
        reply: tokio::sync::oneshot::Sender<Result<Option<ModelRef>, RebuildError>>,
        event_tx: &EventSink,
    ) {
        // Pick up a freshly-edited config (api_key, base_url,
        // capability slots, per-model context_window, …) without a
        // restart.
        let result = self.reload_from_config(cfg, renames, session_id).await;
        self.emit_after_rebuild(event_tx).await;
        // Re-emit usage so the gauge re-renders against the new
        // window immediately (e.g. after a /model settings
        // context_window edit), not at the next turn.
        self.emit_context_usage(session_id, event_tx).await;
        if result.is_ok() {
            self.emit_slash_commands(session_id, event_tx).await;
        }
        let _ = reply.send(result);
    }

    /// `AgentOp::RefreshConfig`: rebuild the bundle on `cfg`, answering no one.
    pub(super) async fn refresh_config(
        &mut self,
        cfg: config::Config,
        session_id: &str,
        event_tx: &EventSink,
    ) {
        // Fire-and-forget sibling of ReloadConfig (capability
        // toggles). Only reached at an idle boundary — when busy
        // it's deferred (see `serve_busy_op`), so the rebuilt
        // tool set always lands before the next turn, never during
        // the current one.
        let result = self.reload_from_config(cfg, &[], session_id).await;
        self.emit_after_rebuild(event_tx).await;
        self.emit_context_usage(session_id, event_tx).await;
        if result.is_ok() {
            self.emit_slash_commands(session_id, event_tx).await;
        }
    }

    /// Rebuild the bundle when a capability found tools after it was built
    /// (an MCP server's, discovered in the background), so this turn's request
    /// carries them. It runs between turns, before the turn starts, never
    /// during one. The rebuild takes the config and model the bundle already
    /// has; if it fails, the turn goes on with the tools it has.
    pub(super) async fn refresh_stale_tools(&mut self, session_id: &str, event_tx: &impl EventOut) {
        if !self.bundle.tools_are_stale() {
            return;
        }
        let cfg = (*self.bundle.config).clone();
        match self.reload_from_config(cfg, &[], session_id).await {
            Ok(_) => {
                self.emit_after_rebuild(event_tx).await;
                self.emit_context_usage(session_id, event_tx).await;
                self.emit_slash_commands(session_id, event_tx).await;
            }
            Err(error) => {
                tracing::warn!(%error, "could not pick up tools found after the bundle was built");
            }
        }
    }

    /// Tell the frontend what the last rebuild changed (the model, the tools)
    /// and kept, after the op that asked for it: a model switch or a new
    /// config.
    async fn emit_after_rebuild(&mut self, event_tx: &impl EventOut) {
        for event in std::mem::take(&mut self.rebuild.changed) {
            let _ = event_tx.send(event).await;
        }
    }
}

/// `BundleOptions` for rebuilding the agent's *main* bundle across
/// `SetModel` / `ReloadConfig` / `RefreshConfig`. The agent is
/// always the same single brain — composed prompt, full tool set, lifecycle-hook
/// capabilities (approval is injected per turn onto the `CapabilityContext`, not
/// baked into the bundle) — so only the model and config vary.
///
/// `existing` carries the bundle being replaced (if any) so `build_bundle` can
/// skip re-instantiating every capability factory when nothing
/// discovery-relevant changed — see
/// [`capabilities_core::discover_external_cached`] — and so every session's
/// capability state survives the rebuild. Its storage and own tools carry
/// over, and so does its own model while no `model` is selected.
pub(crate) fn build_main_agent_options(
    model: Option<ModelRef>,
    cfg: config::Config,
    existing: Option<&AgentBundle>,
) -> BundleOptions {
    BundleOptions {
        model_impl: if model.is_none() {
            existing.and_then(AgentBundle::custom_model)
        } else {
            None
        },
        model,
        config: Some(cfg),
        storage: existing.and_then(|bundle| bundle.storage().cloned()),
        tools: existing.map(AgentBundle::own_tools).unwrap_or_default(),
        registry: existing.map(|bundle| Arc::clone(&bundle.registry)),
        credentials: existing.and_then(AgentBundle::credentials),
        secret_store: existing.and_then(AgentBundle::secret_store),
        existing_capabilities: existing.map(|bundle| {
            (
                Arc::clone(&bundle.config),
                bundle.capability_set(),
                bundle.session_states(),
            )
        }),
    }
}

/// `model`, naming the provider's new name when `renames` (`(old, new)`) renames
/// it: a selection that is not the config's own moves with its provider, as the
/// config's model does (`Config::rename_provider`).
fn follow_renames(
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
