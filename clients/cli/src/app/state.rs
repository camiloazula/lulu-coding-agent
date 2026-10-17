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
mod panel;
mod paste;
mod permission;
mod profile;
mod session;
#[cfg(test)]
pub(crate) use session::answering_agent;
pub(crate) use session::reserve_session_id;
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
                | PendingAgentReplyKind::McpReload
                | PendingAgentReplyKind::ConfigRead
                | PendingAgentReplyKind::ProviderKey => Some(pending.kind.label()),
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

    /// Whether a `/resume` is switching to `session_id` and has not landed:
    /// the session is about to be the active one, so it is in use like it.
    pub(crate) fn session_being_loaded(&self, session_id: &str) -> bool {
        self.pending_reply
            .loading
            .as_ref()
            .is_some_and(|loading| loading.id == session_id)
    }

    pub(crate) fn abandon_agent_reply_wait(&mut self) -> Option<PendingAgentReplyKind> {
        let pending = self.pending_reply.pending.as_mut()?;
        pending.abandoned = true;
        Some(pending.kind)
    }

    pub(crate) fn invalidate_pending_agent_reply(&mut self) {
        // A load whose reply no longer lands switches to nothing.
        self.pending_reply.loading = None;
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

    /// The profile of the engine behind the selected model, the one the agent
    /// plans from (`ModelFacts::profile_of`): the gauge and the agent never
    /// read different ones (#328).
    pub(crate) fn engine_profile(&self) -> agent::model::EngineProfile {
        self.settings
            .model
            .as_ref()
            .map_or(agent::model::EngineProfile::UNKNOWN, |model| {
                agent::model_facts::ModelFacts::profile_of(model, &self.settings.config)
            })
    }

    /// The plan the gauge draws against a `window` the agent reported: the
    /// selected model's other limits (an engine's input limit, one learned
    /// from an out-of-memory refusal) shape it as they shape the budget, so
    /// the gauge's compaction point is where compaction fires.
    pub(crate) fn window_plan(
        &self,
        window: usize,
    ) -> agent::capabilities_core::budget::WindowPlan {
        let model = self.settings.model.as_ref();
        let mut limits = model.map_or(agent::model::ModelLimits::UNKNOWN, |model| {
            agent::providers::model_limits(model, &self.settings.config)
        });
        limits.window = (window > 0).then(|| {
            let source = limits
                .window
                .map_or(agent::model::LimitSource::Engine, |limit| limit.source);
            agent::model::Limit::new(window, source)
        });
        agent::capabilities_core::budget::WindowPlan::compute(&limits, &self.engine_profile())
    }

    /// The selection rendered for display — `not set` when nothing is
    /// selected. Never parsed back; read `settings.model` for logic.
    pub(crate) fn model_label(&self) -> String {
        self.settings.model.as_ref().map_or_else(
            || crate::format::Unset::NotSet.render(),
            ToString::to_string,
        )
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

    /// Reset the TUI-side conversation source of truth for a new session.
    /// This mirrors the agent's `NewSession` history reset so terminal
    /// reflow cannot resurrect blocks that were visible before `/clear`.
    pub(crate) fn clear_conversation_view(&mut self) {
        self.conversation.pending_blocks.clear();
        self.conversation.transcript_cells.clear();
        self.conversation.active_block = None;
        self.conversation.held_steps.clear();
        self.conversation.running_steps.clear();
        self.turn.redo = None;
        self.conversation.last_pushed_was_blank = true;
        self.conversation.last_pushed_kind = None;
        self.turn.thinking_started_at = None;
        // The steps it showed are gone, and so is the conversation an aside
        // was about (§9.17); an answer still on its way is dropped by id.
        self.detail = None;
        self.aside = None;
        // `!cmd` runs asking or saved went with that conversation (§9.18).
        self.shell = crate::app::shell::ShellRuns::default();
        self.conversation.last_response.clear();
        self.conversation.copy_continues = false;
        self.turn.pending_user_msgs.clear();
    }

    /// Apply a runtime settings mutation to both config views, then enqueue the
    /// GLOBAL doc for the single config writer. The merged runtime view stays
    /// current for the TUI/agent, but project-only keys are never persisted.
    pub(crate) fn persist_config(&mut self, _label: &str, mutate: impl Fn(&mut agent::Config)) {
        let mut global = (*self.settings.global_config).clone();
        mutate(&mut global);
        let mut runtime = (*self.settings.config).clone();
        mutate(&mut runtime);

        self.settings.config_writer.save(global.clone());
        self.settings.global_config = Arc::new(global);
        self.settings.config = Arc::new(runtime);
        self.record_config_stamp();
    }

    /// Move the external-edit watcher's baseline past this process's own
    /// saves. Call this after any TUI-initiated writer enqueue so the run-loop's
    /// watcher (`maybe_reload_config`) doesn't see our own write and fire
    /// a redundant `ReloadConfig` on the next tick.
    ///
    /// The baseline takes the stamp (modification time and inode) our saves LEFT
    /// the file with, and only when they found it with the stamp the watcher
    /// last saw: if the file had another stamp when a save read it, another
    /// process wrote in between, and the baseline stays so the next tick reloads
    /// (a baseline read back from disk after the save would take that edit for
    /// ours for good, and the watcher does not run while a turn streams, so the
    /// edit could wait a whole session). A flush that wrote nothing (every panel
    /// key calls this) leaves the baseline alone for the same reason, and so does
    /// a save whose stamp could not be read: the baseline then stays the old one
    /// (the next tick may reload once for our own write, which costs nothing),
    /// never `None`, which the watcher takes for "not sampled yet" and seeds
    /// from the file as it is, an edit that went by included. The reload reads
    /// what the save merged over the edit; settings the edit changed that this
    /// save carried are still the save's (the writer's "Not guaranteed").
    pub(crate) fn record_config_stamp(&mut self) {
        match self.settings.config_writer.flush() {
            // The write is done: the live documents take what it put on disk.
            Ok(()) => self
                .settings
                .config_writer
                .settle_documents(&mut self.settings.global_config, &mut self.settings.config),
            Err(e) => {
                tracing::warn!(error = %e, "failed to flush config writer");
                self.settings
                    .config_writer
                    .abandon_claims(&mut self.settings.global_config, &mut self.settings.config);
            }
        }
        if let Some(writes) = self.settings.config_writer.take_writes() {
            self.settings.config_stamp = writes.baseline_after(self.settings.config_stamp);
        }
    }

    /// Persist the active model to `~/.lulu/config.yaml` and update the
    /// in-memory `config`. Slash `/model` and the model picker do a live
    /// agent swap; without writing it back, the choice is lost on the next
    /// launch — `build_agent` reads `config.model`, and a missing model
    /// drops the agent onto the bare-model code path (wrong `base_url`, etc.).
    pub(crate) fn persist_model(&mut self, resolved: &agent::ModelRef) {
        let resolved = resolved.clone();
        self.persist_config("model selection", move |c| c.model = Some(resolved.clone()));
    }

    /// Mark a turn as actively streaming and reset the per-turn counters.
    pub(crate) fn start_stream(&mut self) {
        self.conversation.active_block = None;
        self.turn.is_streaming = true;
        // A press armed before the turn means nothing once it runs.
        self.disarm_double_presses();
        self.turn.stream_start = Some(std::time::Instant::now());
        self.turn.stream_out_tokens = 0;
        // The request is on its way: the engine reads it first.
        self.turn.phase = crate::app::Phase::Reading;
        self.turn.phase_at = std::time::Instant::now();
        self.turn.started_tools.clear();
        self.turn.settled_calls.clear();
        // What `/copy` carried on belonged to the last turn.
        self.conversation.copy_continues = false;
        // A new turn answers the last one's problem, whatever it was.
        self.turn.redo = None;
    }

    /// Move the turn to `phase` (§7). A new word restarts the light's sweep;
    /// the same word (a second call being written) carries it on.
    pub(crate) fn set_phase(&mut self, phase: crate::app::Phase) {
        if phase.label() != self.turn.phase.label() {
            self.turn.phase_at = std::time::Instant::now();
        }
        self.turn.phase = phase;
    }

    /// Put the light on the live line's word at rest, half a rest from either
    /// sweep, so a test that reads the word's colours reads them still.
    #[cfg(test)]
    pub(crate) fn rest_the_light(&mut self) {
        let frames = crate::tui::resting_frame(self.turn.phase.label().chars().count());
        let ago = std::time::Duration::from_millis(crate::tui::FRAME_MS * frames as u64);
        if let Some(at) = std::time::Instant::now().checked_sub(ago) {
            self.turn.phase_at = at;
        }
    }

    /// Record the active step as started at `at`, as its `ToolStart` would.
    #[cfg(test)]
    pub(crate) fn start_active_tool_at(&mut self, at: Option<std::time::Instant>) {
        if let (
            Some(TurnBlock::ToolCall {
                call_id,
                name,
                label,
                args,
                ..
            }),
            Some(at),
        ) = (&self.conversation.active_block, at)
        {
            self.turn.phase = crate::app::Phase::Running;
            self.turn.phase_at = at;
            self.turn.started_tools.insert(
                call_id.clone(),
                crate::app::StartedTool {
                    name: name.clone(),
                    label: label.clone(),
                    args: args.clone(),
                    at,
                },
            );
        }
    }

    /// Tear down streaming state when a turn reaches `TurnIdle` or errors.
    pub(crate) fn finish_stream(&mut self) {
        self.release_running_steps();
        self.turn.is_streaming = false;
        // The `!cmd` runs saved while it ran, after its own rows (§9.18).
        self.print_saved_shell_runs();
        self.turn.phase = crate::app::Phase::default();
        self.turn.started_tools.clear();
        self.turn.settled_calls.clear();
        self.turn.stream_start = None;
    }
}

#[cfg(test)]
mod tests;
