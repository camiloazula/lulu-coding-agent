//! State-mutating methods on `App`.

use std::sync::Arc;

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

mod effort;
mod input;
mod permission;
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

    /// The selection rendered for display — `none` when nothing is selected.
    /// Never parsed back; read `settings.model` for logic.
    pub(crate) fn model_label(&self) -> String {
        self.settings
            .model
            .as_ref()
            .map_or_else(|| "none".to_string(), ToString::to_string)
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
