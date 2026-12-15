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
pub(super) const TRANSCRIPT_CELL_CAP: usize = 10_000;

mod effort;
mod input;
mod panel;
mod paste;
mod permission;
mod profile;
mod session_id;
#[cfg(test)]
pub(crate) use session_id::answering_agent;
pub(crate) use session_id::reserve_session_id;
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
    #[cfg(test)]
    pub(crate) fn engine_profile(&self) -> agent::model::EngineProfile {
        self.settings
            .model
            .as_ref()
            .map_or(agent::model::EngineProfile::UNKNOWN, |model| {
                agent::model_facts::ModelFacts::profile_of(model, &self.settings.config)
            })
    }

    /// The plan the gauge draws against a `window` the agent reported
    /// (`ModelFacts::gauge_plan`, which the app's meter reads too): the gauge's
    /// compaction point is where compaction fires.
    pub(crate) fn window_plan(
        &self,
        window: usize,
    ) -> agent::capabilities_core::budget::WindowPlan {
        agent::model_facts::ModelFacts::gauge_plan(
            self.settings.model.as_ref(),
            &self.settings.config,
            window,
        )
    }

    /// The selection rendered for display — `not set` when nothing is
    /// selected. Never parsed back; read `settings.model` for logic.
    pub(crate) fn model_label(&self) -> String {
        self.settings.model.as_ref().map_or_else(
            || crate::format::Unset::NotSet.render(),
            ToString::to_string,
        )
    }

    /// Record a printed block as taken: the source of truth a reflow rebuilds
    /// the scrollback from. The transcript drops the oldest past its cap.
    pub(crate) fn push_transcript_cell(&mut self, block: TurnBlock) {
        self.conversation.transcript.mark_taken(block);
    }

    /// Leave the conversation: empty the reducer and everything that reads
    /// it or was about it. `/copy`, `/copy N`, the detail view and the
    /// reflow's source of truth read the reducer; an aside (§9.17) and the
    /// `!cmd` runs asking or saved (§9.18) were about the conversation. Both
    /// ways out of one, `/clear` and a load of another session, do this; a
    /// load does it alone, as what it keeps (the screen's spacing, the
    /// messages queued for it, which go out under the session loaded) is
    /// not the old conversation's.
    pub(crate) fn forget_conversation(&mut self) {
        self.conversation.transcript.clear();
        self.conversation.render_cache = crate::turn::RenderCache::default();
        self.conversation.folds = crate::scrollback::resume::Folds::default();
        self.turn.redo = None;
        // The steps it showed are gone.
        self.detail = None;
        // An aside's answer still on its way is dropped by id.
        self.dismiss_aside();
        self.shell.clear();
    }

    /// Reset the TUI-side conversation source of truth for a new session.
    /// This mirrors the agent's `NewSession` history reset so terminal
    /// reflow cannot resurrect blocks that were visible before `/clear`.
    pub(crate) fn clear_conversation_view(&mut self) {
        self.forget_conversation();
        self.conversation.last_pushed_was_blank = true;
        self.conversation.last_pushed_kind = None;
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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
    /// launch — `build_bundle` reads `config.model`, and a missing model
    /// drops the agent onto the bare-model code path (wrong `base_url`, etc.).
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn persist_model(&mut self, resolved: &agent::ModelRef) {
        let resolved = resolved.clone();
        self.persist_config("model selection", move |c| c.model = Some(resolved.clone()));
    }

    /// Mark a turn as actively streaming and reset the per-turn counters.
    pub(crate) fn start_stream(&mut self) {
        self.begin_turn(None);
    }

    /// Begin the turn the person's `text` asks for: it opens the turn with
    /// their message, drawn as the input drew it.
    pub(crate) fn start_turn(&mut self, text: String, verb_len: Option<usize>) {
        self.begin_turn(Some(agent::turn::UserMessage { text, verb_len }));
    }

    fn begin_turn(&mut self, message: Option<agent::turn::UserMessage>) {
        self.conversation.transcript.begin(message);
        self.turn.is_streaming = true;
        // A press armed before the turn means nothing once it runs.
        self.disarm_double_presses();
        // A new turn answers the last one's problem, whatever it was.
        self.turn.redo = None;
        // The request is on its way: the engine reads it first.
        let now = std::time::Instant::now();
        self.turn.stream_start = Some(now);
        self.turn.stream_out_tokens = 0;
        self.turn.phase = crate::app::Phase::Reading;
        self.turn.phase_at = now;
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
        ) = (&self.conversation.transcript.active_block, at)
        {
            let started = agent::turn::Started {
                name: name.clone(),
                label: label.clone(),
                args: args.clone(),
                at,
            };
            let call_id = call_id.clone();
            self.conversation.transcript.live.phase = crate::app::Phase::Running;
            self.conversation.transcript.live.phase_at = at;
            self.conversation
                .transcript
                .record_started(call_id, started);
            self.turn.phase = crate::app::Phase::Running;
            self.turn.phase_at = at;
        }
    }

    /// Tear down streaming state when a turn reaches `TurnIdle` or errors.
    pub(crate) fn finish_stream(&mut self) {
        self.conversation.transcript.finish();
        self.turn.is_streaming = false;
        // The `!cmd` runs saved while it ran, after its own rows (§9.18).
        self.print_saved_shell_runs();
        self.turn.phase = crate::app::Phase::default();
        self.turn.stream_start = None;
    }
}

#[cfg(test)]
mod tests;
