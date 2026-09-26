//! State-mutating methods on `App`.

use std::sync::Arc;

use capability_permission::PermissionConfigExt;
use capability_thinking::ThinkingConfigExt;

use crate::app::{App, PendingAgentReply, PendingAgentReplyKind, PendingReplyResolution};
use crate::turn::TurnBlock;

/// Cap on retained transcript cells. Each reflow walks the full vec to
/// re-render at the current width, so very long sessions would pay a
/// proportional cost on every resize. 10k cells comfortably exceeds
/// even a long working session (typical messages stream into 5–20
/// cells), and the cost stays in the tens-of-ms range at that size.
///
/// Cells are dropped FIFO when over cap — the user is more likely to
/// care about recent context than the start of the session, and any
/// scrollback that fell out of the retained set was already past most
/// terminals' native scrollback retention anyway.
const TRANSCRIPT_CELL_CAP: usize = 10_000;

mod input;
mod session;
mod stream;

impl App {
    pub(crate) fn begin_agent_reply(&mut self, kind: PendingAgentReplyKind) -> Option<u64> {
        if self.pending_reply.pending.is_some() {
            return None;
        }
        self.pending_reply.generation = self.pending_reply.generation.saturating_add(1);
        let generation = self.pending_reply.generation;
        self.pending_reply.pending = Some(PendingAgentReply {
            generation,
            kind,
            abandoned: false,
        });
        Some(generation)
    }

    pub(crate) fn pending_agent_reply_label(&self) -> Option<&'static str> {
        self.pending_reply
            .pending
            .map(|pending| pending.kind.label())
    }

    /// Name the in-flight operation that must retain an immutable config
    /// snapshot until the agent acknowledges its rebuild. Callers use this
    /// as a short-lived mutation barrier: otherwise a deferred model/config
    /// rebuild can re-apply an older permission, thinking, profile, or
    /// capability value after the user has already selected a newer one.
    pub(crate) fn config_change_blocker(&self) -> Option<&'static str> {
        self.pending_reply
            .pending
            .and_then(|pending| match pending.kind {
                PendingAgentReplyKind::ModelChange
                | PendingAgentReplyKind::ConfigReload
                | PendingAgentReplyKind::ProfileChange
                | PendingAgentReplyKind::McpReload => Some(pending.kind.label()),
                PendingAgentReplyKind::SessionLoad
                | PendingAgentReplyKind::Compact
                | PendingAgentReplyKind::ContextReport => None,
            })
    }

    /// Whether the agent may still load or save the active session: a turn
    /// is streaming, or a session-scoped reply (load, compaction, context
    /// report) is outstanding. Deleting the session now would be undone.
    pub(crate) fn session_in_use(&self) -> bool {
        self.turn.is_streaming
            || self.pending_reply.pending.is_some_and(|pending| {
                matches!(
                    pending.kind,
                    PendingAgentReplyKind::SessionLoad
                        | PendingAgentReplyKind::Compact
                        | PendingAgentReplyKind::ContextReport
                )
            })
    }

    pub(crate) fn abandon_agent_reply_wait(&mut self) -> Option<PendingAgentReplyKind> {
        let pending = self.pending_reply.pending.as_mut()?;
        pending.abandoned = true;
        Some(pending.kind)
    }

    pub(crate) fn invalidate_pending_agent_reply(&mut self) {
        self.pending_reply.generation = self.pending_reply.generation.saturating_add(1);
        if let Some(pending) = self.pending_reply.pending.as_mut() {
            pending.abandoned = true;
        }
    }

    pub(crate) fn finish_agent_reply(
        &mut self,
        generation: u64,
        kind: PendingAgentReplyKind,
    ) -> PendingReplyResolution {
        if generation != self.pending_reply.generation {
            if self
                .pending_reply
                .pending
                .is_some_and(|pending| pending.generation == generation && pending.kind == kind)
            {
                self.pending_reply.pending = None;
            }
            return PendingReplyResolution::Stale;
        }

        match self.pending_reply.pending {
            Some(pending) if pending.generation == generation && pending.kind == kind => {
                self.pending_reply.pending = None;
                if pending.abandoned {
                    PendingReplyResolution::Abandoned
                } else {
                    PendingReplyResolution::Active
                }
            }
            _ => PendingReplyResolution::Stale,
        }
    }

    /// Current thinking label for the active provider, derived from live
    /// capability state at the read site. `n/a` when the configured id carries
    /// no recognised provider — there is no per-provider level to report, and
    /// naming one would misreport which levels are in force.
    pub(crate) fn thinking_level(&self) -> String {
        self.settings.model.as_ref().map_or_else(
            || "n/a".to_string(),
            |model| capability_thinking::current_level(model.provider),
        )
    }

    /// The selection rendered for display — `none` when nothing is selected.
    /// Never parsed back; read `settings.model` for logic.
    pub(crate) fn model_label(&self) -> String {
        self.settings
            .model
            .as_ref()
            .map_or_else(|| "none".to_string(), ToString::to_string)
    }

    /// Current permission mode, derived from the live approval gateway state.
    pub(crate) fn permission_mode(&self) -> capability_permission::Mode {
        capability_permission::get_mode()
    }

    /// Append a finalized block to the source-of-truth transcript and
    /// drop the oldest entries when the cap is exceeded. Use this
    /// instead of pushing to `transcript_cells` directly so the cap is
    /// enforced in one place.
    pub(crate) fn push_transcript_cell(&mut self, block: TurnBlock) {
        self.conversation
            .transcript_cells
            .push(crate::turn::TranscriptCell::new(block));
        if self.conversation.transcript_cells.len() > TRANSCRIPT_CELL_CAP {
            let excess = self.conversation.transcript_cells.len() - TRANSCRIPT_CELL_CAP;
            self.conversation.transcript_cells.drain(0..excess);
        }
    }

    /// Toggle expand/collapse on EVERY settled `Thinking` and `RejectedDraft`
    /// block in the most recent turn — all cells after the last `UserBar` — as
    /// one unit. A single turn often has several thinking segments interleaved
    /// with tool calls, and `Ctrl+R` should reveal (or hide) the whole turn's
    /// reasoning and rejected drafts at once, not one segment at a time.
    /// Earlier turns are left untouched.
    ///
    /// Flips the turn-level [`TurnState::thinking_expanded`](crate::app::TurnState::thinking_expanded)
    /// intent and forces every
    /// current-turn block to it, so the flag and the visible blocks stay in
    /// sync. `flush_active` reads the same flag as blocks settle, so segments
    /// arriving after the press inherit the toggle too. Per-block/-turn view
    /// state only — no `app.settings.config` change. Returns whether any settled block
    /// changed, so the caller can skip a needless reflow (a block still
    /// streaming isn't in `transcript_cells` yet — it settles into the new
    /// state on its own). If no `UserBar` remains (the transcript cap dropped
    /// it), falls back to the whole transcript.
    pub(crate) fn toggle_current_turn_thinking(&mut self) -> bool {
        self.turn.thinking_expanded = !self.turn.thinking_expanded;
        let expand = self.turn.thinking_expanded;
        let cells = &mut self.conversation.transcript_cells;
        let turn_start = cells
            .iter()
            .rposition(|cell| matches!(cell.block, TurnBlock::UserBar { .. }))
            .map_or(0, |i| i + 1);
        let mut changed = false;
        for cell in &mut cells[turn_start..] {
            let flipped = match &mut cell.block {
                TurnBlock::Thinking { expanded, .. }
                | TurnBlock::RejectedDraft { expanded, .. }
                    if *expanded != expand =>
                {
                    *expanded = expand;
                    true
                }
                _ => false,
            };
            if flipped {
                // Mutating the block in place invalidates its cached render.
                cell.invalidate();
                changed = true;
            }
        }
        changed
    }

    /// Reset the TUI-side conversation source of truth for a new session.
    /// This mirrors the agent's `NewSession` history reset so terminal
    /// reflow cannot resurrect blocks that were visible before `/clear`.
    pub(crate) fn clear_conversation_view(&mut self) {
        self.conversation.pending_blocks.clear();
        self.conversation.transcript_cells.clear();
        self.conversation.active_block = None;
        self.conversation.last_pushed_was_blank = true;
        self.conversation.last_pushed_kind = None;
        self.turn.thinking_started_at = None;
        self.turn.thinking_expanded = false;
        self.conversation.last_response.clear();
        self.turn.pending_user_msgs.clear();
    }

    /// Apply a runtime settings mutation to both config views, then enqueue the
    /// GLOBAL doc for the single config writer. The merged runtime view stays
    /// current for the TUI/agent, but project-only keys are never persisted.
    pub(crate) fn persist_config(&mut self, _label: &str, mutate: impl Fn(&mut config::Config)) {
        let mut global = (*self.settings.global_config).clone();
        mutate(&mut global);
        let mut runtime = (*self.settings.config).clone();
        mutate(&mut runtime);

        self.settings.config_writer.save(global.clone());
        self.settings.global_config = Arc::new(global);
        self.settings.config = Arc::new(runtime);
        self.record_config_mtime();
    }

    /// Re-seed the external-edit watcher's mtime baseline from the on-disk
    /// config file. Call this after any TUI-initiated writer enqueue so the
    /// run-loop's mtime watcher (`maybe_reload_config`) doesn't see our own
    /// write and fire a redundant `ReloadConfig` on the next tick.
    pub(crate) fn record_config_mtime(&mut self) {
        if let Err(e) = self.settings.config_writer.flush() {
            tracing::warn!(error = %e, "failed to flush config writer");
        }
        self.settings.config_mtime = crate::app::file_mtime(&config::user_config_path());
    }

    /// Persist the active model to `~/.lulu/config.yaml` and update the
    /// in-memory `config`. Slash `/model` and the model picker do a live
    /// agent swap; without writing it back, the choice is lost on the next
    /// launch — `build_agent` reads `config.model`, and a missing model
    /// drops the agent onto the bare-model code path (wrong `base_url`, etc.).
    pub(crate) fn persist_model(&mut self, resolved: &model::ModelRef) {
        let resolved = resolved.clone();
        self.persist_config("model selection", move |c| c.model = Some(resolved.clone()));
    }

    /// Persist the thinking level to `~/.lulu/config.yaml` (the `thinking`
    /// capability's config slot). The write-back so the `/thinking` command +
    /// picker survive a restart; the live value is set via
    /// `capability_thinking::set_level` in [`Self::apply_thinking_level`].
    pub(crate) fn persist_thinking(&mut self, provider: &str, level: &str) {
        let (provider, level) = (provider.to_string(), level.to_string());
        self.persist_config("thinking level", |c| {
            c.set_thinking_effort(&provider, &level);
        });
    }

    /// Apply a thinking level for the ACTIVE model's provider: set the live
    /// capability state and persist it.
    /// Effort differs per provider, so this targets the selection's provider.
    /// No agent round-trip — the capability reads the level at request time.
    ///
    /// Persists and mirrors the capability's *canonical* spelling (not the raw
    /// arg), so mixed-case `/thinking HIGH` doesn't diverge config/status from
    /// the live level. Returns the user-facing confirmation, which notes when
    /// the thinking capability is disabled (saved but inert until re-enabled).
    pub(crate) fn apply_thinking_level(&mut self, level: &str) -> String {
        let Some(provider) = self.settings.model.as_ref().map(|m| m.provider) else {
            return "Cannot set thinking: no model selected. Pick one with /model first."
                .to_string();
        };
        capability_thinking::set_level(provider, level);
        let canon = capability_thinking::current_level(provider);
        self.persist_thinking(provider.as_str(), &canon);
        if self.settings.config.capability_enabled("thinking") {
            format!("Thinking set to: {canon}")
        } else {
            format!(
                "Thinking saved: {canon} (the thinking capability is disabled — \
                 enable it in /capabilities for this to take effect)"
            )
        }
    }

    /// Persist the permission mode to `~/.lulu/config.yaml`. The mode is
    /// also live-applied via `capability_permission::set_mode` by the caller; this is the
    /// write-back so `/permissions`, the picker, and Shift+Tab survive a
    /// restart.
    fn persist_permission_mode(&mut self, mode: &str) {
        self.persist_config("permission mode", |c| c.set_permission_mode(mode));
    }

    /// Apply a permission mode and persist it. `mode` must be a
    /// [`capability_permission::Mode`] spelling (its `as_str` form).
    pub(crate) fn apply_permission_mode(&mut self, mode: &str) {
        capability_permission::set_mode(capability_permission::Mode::from_config_str(mode));
        self.persist_permission_mode(mode);
    }

    /// Apply and persist the active agent convention profile. Profile affects
    /// project instruction discovery and skill roots, so callers should refresh
    /// the agent bundle after this succeeds.
    pub(crate) fn apply_profile(&mut self, profile: &str) -> String {
        let Some(profile) = capability_profile::Profile::parse(profile) else {
            return format!(
                "Unknown profile `{profile}`. Available: {}",
                capability_profile::Profile::ALL
                    .iter()
                    .map(|profile| profile.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
        };
        self.persist_config("profile", |cfg| {
            capability_profile::set_config_profile(cfg, profile);
        });
        capability_profile::format_status(profile)
    }

    /// Refresh live capability state after the active `config` Arc was swapped
    /// (external-editor reload, etc.).
    /// `model_name` is resynced separately from the agent's reload reply
    /// because the agent may resolve a different concrete model than the bare
    /// `config.model` string.
    pub(crate) fn resync_from_config(&mut self) {
        // Re-seed each provider's live thinking level from the reloaded config.
        for provider in config::Provider::ALL {
            capability_thinking::set_level(
                provider,
                &self.settings.config.thinking_effort(provider.as_str()),
            );
        }
        let mode = self
            .settings
            .config
            .permission_mode()
            .map_or(capability_permission::Mode::Default, |mode| {
                capability_permission::Mode::from_config_str(&mode)
            });
        capability_permission::set_mode(mode);
    }

    /// Advance to the next permission mode (see [`capability_permission::Mode::next`])
    /// and apply it. Shared by the Shift+Tab key action and `/permissions cycle`.
    pub(crate) fn cycle_permission_mode(&mut self) {
        let next = self.permission_mode().next();
        self.apply_permission_mode(next.as_str());
    }

    /// Mark a turn as actively streaming and reset the per-turn counters.
    pub(crate) fn start_stream(&mut self) {
        self.conversation.active_block = None;
        self.turn.is_streaming = true;
        self.turn.turn_output_done = false;
        self.turn.stream_start = Some(std::time::Instant::now());
        self.turn.stream_in_tokens = 0;
        self.turn.stream_out_tokens = 0;
        // A fresh turn starts with reasoning collapsed (the default); Ctrl+R
        // opts this turn into showing it. Scoping the intent to the turn keeps
        // old turns' expanded/collapsed state exactly as the user left it.
        self.turn.thinking_expanded = false;
    }

    /// Tear down streaming state when a turn reaches `TurnIdle` or errors.
    pub(crate) fn finish_stream(&mut self) {
        self.turn.is_streaming = false;
        self.turn.turn_output_done = false;
        self.turn.stream_start = None;
    }
}

#[cfg(test)]
mod tests;
