//! State-mutating methods on `App`.

use std::sync::Arc;

use model::Part;

use crate::app::{
    App, Attachment, PendingEngineReply, PendingEngineReplyKind, PendingReplyResolution,
};
use crate::file_picker;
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

/// Cap on retained input-history entries (shell-style up/down recall).
/// Unlike `transcript_cells`/`pending_user_msgs`, this had no cap at all —
/// an extremely long session would grow it without bound. Dropped FIFO, same
/// rationale as `TRANSCRIPT_CELL_CAP`: recent entries matter more than the
/// session's oldest ones.
const INPUT_HISTORY_CAP: usize = 2_000;

impl App {
    pub(crate) fn begin_engine_reply(&mut self, kind: PendingEngineReplyKind) -> Option<u64> {
        if self.pending_engine_reply.is_some() {
            return None;
        }
        self.engine_reply_generation = self.engine_reply_generation.saturating_add(1);
        let generation = self.engine_reply_generation;
        self.pending_engine_reply = Some(PendingEngineReply {
            generation,
            kind,
            abandoned: false,
        });
        Some(generation)
    }

    pub(crate) fn pending_engine_reply_label(&self) -> Option<&'static str> {
        self.pending_engine_reply
            .map(|pending| pending.kind.label())
    }

    pub(crate) fn abandon_engine_reply_wait(&mut self) -> Option<PendingEngineReplyKind> {
        let pending = self.pending_engine_reply.as_mut()?;
        pending.abandoned = true;
        Some(pending.kind)
    }

    pub(crate) fn invalidate_pending_engine_reply(&mut self) {
        self.engine_reply_generation = self.engine_reply_generation.saturating_add(1);
        if let Some(pending) = self.pending_engine_reply.as_mut() {
            pending.abandoned = true;
        }
    }

    pub(crate) fn finish_engine_reply(
        &mut self,
        generation: u64,
        kind: PendingEngineReplyKind,
    ) -> PendingReplyResolution {
        if generation != self.engine_reply_generation {
            if self
                .pending_engine_reply
                .is_some_and(|pending| pending.generation == generation && pending.kind == kind)
            {
                self.pending_engine_reply = None;
            }
            return PendingReplyResolution::Stale;
        }

        match self.pending_engine_reply {
            Some(pending) if pending.generation == generation && pending.kind == kind => {
                self.pending_engine_reply = None;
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
    /// capability state at the read site.
    pub(crate) fn thinking_level(&self) -> String {
        capability_thinking::current_level(capability_thinking::provider_of(&self.model_name))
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
        self.transcript_cells
            .push(crate::turn::TranscriptCell::new(block));
        if self.transcript_cells.len() > TRANSCRIPT_CELL_CAP {
            let excess = self.transcript_cells.len() - TRANSCRIPT_CELL_CAP;
            self.transcript_cells.drain(0..excess);
        }
    }

    /// Toggle expand/collapse on EVERY settled `Thinking` block in the most
    /// recent turn — all cells after the last `UserBar` — as one unit. A single
    /// turn often has several thinking segments interleaved with tool calls,
    /// and `Ctrl+R` should reveal (or hide) the whole turn's reasoning at once,
    /// not one segment at a time. Earlier turns are left untouched.
    ///
    /// Flips the turn-level [`Self::thinking_expanded`] intent and forces every
    /// current-turn block to it, so the flag and the visible blocks stay in
    /// sync. `flush_active` reads the same flag as blocks settle, so segments
    /// arriving after the press inherit the toggle too. Per-block/-turn view
    /// state only — no `app.config` change. Returns whether any settled block
    /// changed, so the caller can skip a needless reflow (a block still
    /// streaming isn't in `transcript_cells` yet — it settles into the new
    /// state on its own). If no `UserBar` remains (the transcript cap dropped
    /// it), falls back to the whole transcript.
    pub(crate) fn toggle_current_turn_thinking(&mut self) -> bool {
        self.thinking_expanded = !self.thinking_expanded;
        let expand = self.thinking_expanded;
        let cells = &mut self.transcript_cells;
        let turn_start = cells
            .iter()
            .rposition(|cell| matches!(cell.block, TurnBlock::UserBar { .. }))
            .map_or(0, |i| i + 1);
        let mut changed = false;
        for cell in &mut cells[turn_start..] {
            let flipped = match &mut cell.block {
                TurnBlock::Thinking { expanded, .. } if *expanded != expand => {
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
    /// This mirrors the engine's `NewSession` history reset so terminal
    /// reflow cannot resurrect blocks that were visible before `/clear`.
    pub(crate) fn clear_conversation_view(&mut self) {
        self.pending_blocks.clear();
        self.transcript_cells.clear();
        self.active_block = None;
        self.stream_in_fence = false;
        self.last_pushed_was_blank = true;
        self.last_pushed_kind = None;
        self.thinking_started_at = None;
        self.thinking_expanded = false;
        self.last_response.clear();
        self.pending_user_msgs.clear();
    }

    /// Apply a runtime settings mutation to both config views, then enqueue the
    /// GLOBAL doc for the single config writer. The merged runtime view stays
    /// current for the TUI/engine, but project-only keys are never persisted.
    pub(crate) fn persist_config(&mut self, _label: &str, mutate: impl Fn(&mut config::Config)) {
        let mut global = (*self.global_config).clone();
        mutate(&mut global);
        let mut runtime = (*self.config).clone();
        mutate(&mut runtime);

        self.config_writer.save(global.clone());
        self.global_config = Arc::new(global);
        self.config = Arc::new(runtime);
        self.record_config_mtime();
    }

    /// Re-seed the external-edit watcher's mtime baseline from the on-disk
    /// config file. Call this after any TUI-initiated writer enqueue so the
    /// run-loop's mtime watcher (`maybe_reload_config`) doesn't see our own
    /// write and fire a redundant `ReloadConfig` on the next tick.
    pub(crate) fn record_config_mtime(&mut self) {
        if let Err(e) = self.config_writer.flush() {
            tracing::warn!(error = %e, "failed to flush config writer");
        }
        self.config_mtime = crate::app::file_mtime(&config::user_config_path());
    }

    /// Persist the active model to `~/.lulu/config.yaml` and update the
    /// in-memory `config`. Slash `/model` and the model picker do a live
    /// engine swap; without writing it back, the choice is lost on the next
    /// launch — `build_agent` reads `config.model`, and a missing model
    /// drops the agent onto the bare-model code path (wrong `base_url`, etc.).
    pub(crate) fn persist_model(&mut self, resolved: &str) {
        self.persist_config("model selection", |c| c.model = Some(resolved.to_string()));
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
    /// Effort differs per provider, so this targets `provider_of(model_name)`.
    /// No engine round-trip — the capability reads the level at request time.
    ///
    /// Persists and mirrors the capability's *canonical* spelling (not the raw
    /// arg), so mixed-case `/thinking HIGH` doesn't diverge config/status from
    /// the live level. Returns the user-facing confirmation, which notes when
    /// the thinking capability is disabled (saved but inert until re-enabled).
    pub(crate) fn apply_thinking_level(&mut self, level: &str) -> String {
        let provider = capability_thinking::provider_of(&self.model_name);
        capability_thinking::set_level(provider, level);
        let canon = capability_thinking::current_level(provider);
        self.persist_thinking(provider.as_str(), &canon);
        if self.config.capability_enabled("thinking") {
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

    /// Refresh live capability state after the active `config` Arc was swapped
    /// (external-editor reload, etc.).
    /// `model_name` is resynced separately from the engine's reload reply
    /// because the engine may resolve a different concrete model than the bare
    /// `config.model` string.
    pub(crate) fn resync_from_config(&mut self) {
        // Re-seed each provider's live thinking level from the reloaded config.
        for provider in config::Provider::ALL {
            capability_thinking::set_level(
                provider,
                &self.config.thinking_effort(provider.as_str()),
            );
        }
        let mode = self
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
        self.active_block = None;
        self.is_streaming = true;
        self.stream_start = Some(std::time::Instant::now());
        self.stream_in_tokens = 0;
        self.stream_out_tokens = 0;
        // A fresh turn starts with reasoning collapsed (the default); Ctrl+R
        // opts this turn into showing it. Scoping the intent to the turn keeps
        // old turns' expanded/collapsed state exactly as the user left it.
        self.thinking_expanded = false;
    }

    /// Tear down streaming state when a turn ends (Done or Error): stop the
    /// spinner.
    pub(crate) fn finish_stream(&mut self) {
        self.is_streaming = false;
        self.stream_start = None;
    }

    /// Ensure the file index is populated. The scan itself runs in the
    /// background from startup (see `App::new`); this just drains the result
    /// once it's ready, never blocking. If the background scan hasn't
    /// finished yet (a very fast first `@` on a huge repo), this returns
    /// whatever's cached so far — empty on the very first call — rather than
    /// stalling the event loop to wait for it.
    fn ensure_file_index(&mut self) -> &[file_picker::FileEntry] {
        if self.file_index.is_none() {
            if let Some(rx) = &self.file_index_rx {
                if let Ok(entries) = rx.try_recv() {
                    self.file_index = Some(entries);
                    self.file_index_rx = None;
                }
            }
        }
        self.file_index.as_deref().unwrap_or(&[])
    }

    /// Recompute the `@`-mention picker entries from `input_buf` / `cursor_pos`.
    /// Called after every key — but only resets the selection index when the
    /// query string actually changed (i.e. the user typed or deleted), so
    /// arrow-key navigation in the picker isn't clobbered by the refresh.
    pub(crate) fn refresh_file_picker(&mut self) {
        if let Some((at_char, query)) =
            file_picker::detect_at_mention(&self.input_buf, self.cursor_pos)
        {
            let files: Vec<file_picker::FileEntry> = {
                let idx = self.ensure_file_index();
                file_picker::query_files(idx, &query, 20)
            };
            let query_changed = self.fp_at_char != Some(at_char) || self.fp_last_query != query;
            self.fp_entries = files;
            self.fp_at_char = Some(at_char);
            self.fp_last_query = query;
            if query_changed {
                self.fp_idx = 0;
            } else {
                // Clamp in case the entry list shrank since last refresh.
                self.fp_idx = self.fp_idx.min(self.fp_entries.len().saturating_sub(1));
            }
        } else {
            self.fp_entries.clear();
            self.fp_idx = 0;
            self.fp_at_char = None;
            self.fp_last_query.clear();
        }
    }

    /// Replace the active `@…` fragment with the selected entry's path. Adds
    /// a trailing `/` for dirs (keeps the picker open) or a space for files
    /// (closes the picker).
    pub(crate) fn complete_at_mention(
        &mut self,
        entry: &file_picker::FileEntry,
        with_trailing_space: bool,
    ) {
        let Some(at_char) = self.fp_at_char else {
            return;
        };
        let chars: Vec<char> = self.input_buf.chars().collect();
        let head: String = chars[..at_char].iter().collect();
        let tail: String = chars[self.cursor_pos.min(chars.len())..].iter().collect();
        let suffix = if entry.is_dir {
            "/"
        } else if with_trailing_space {
            " "
        } else {
            ""
        };
        let insert = format!("@{}{}", entry.rel_path, suffix);
        let new_cursor = at_char + insert.chars().count();
        self.input_buf = format!("{head}{insert}{tail}");
        self.cursor_pos = new_cursor;
        if entry.is_dir {
            // Stay open so the user can drill in.
            self.refresh_file_picker();
        } else {
            self.fp_entries.clear();
            self.fp_at_char = None;
        }
    }

    pub(crate) fn insert_char(&mut self, ch: char) {
        let byte = self
            .input_buf
            .char_indices()
            .nth(self.cursor_pos)
            .map_or(self.input_buf.len(), |(i, _)| i);
        self.input_buf.insert(byte, ch);
        self.cursor_pos += 1;
    }

    /// Bulk-insert a string at the cursor (used for pasted text). `\r\n`
    /// and lone `\r` are normalised to `\n` so a paste from Windows /
    /// classic-Mac clipboards doesn't leave stray CRs in the buffer.
    pub(crate) fn insert_str(&mut self, s: &str) {
        let normalised: String = s.replace("\r\n", "\n").replace('\r', "\n");
        let byte = self
            .input_buf
            .char_indices()
            .nth(self.cursor_pos)
            .map_or(self.input_buf.len(), |(i, _)| i);
        self.input_buf.insert_str(byte, &normalised);
        self.cursor_pos += normalised.chars().count();
    }

    pub(crate) fn delete_before(&mut self) {
        if self.cursor_pos == 0 {
            return;
        }
        let byte = self
            .input_buf
            .char_indices()
            .nth(self.cursor_pos - 1)
            .map_or(0, |(i, _)| i);
        self.input_buf.remove(byte);
        self.cursor_pos -= 1;
    }

    pub(crate) fn delete_after(&mut self) {
        if self.cursor_pos >= self.input_buf.chars().count() {
            return;
        }
        let byte = self
            .input_buf
            .char_indices()
            .nth(self.cursor_pos)
            .map_or(self.input_buf.len(), |(i, _)| i);
        self.input_buf.remove(byte);
    }

    pub(crate) fn move_left(&mut self) {
        if self.cursor_pos > 0 {
            self.cursor_pos -= 1;
        }
    }
    pub(crate) fn move_right(&mut self) {
        if self.cursor_pos < self.input_buf.chars().count() {
            self.cursor_pos += 1;
        }
    }

    pub(crate) fn take_input(&mut self) -> String {
        let text = self.input_buf.clone();
        if !text.is_empty() && self.input_history.last().map(String::as_str) != Some(&text) {
            self.input_history.push(text.clone());
            if self.input_history.len() > INPUT_HISTORY_CAP {
                let excess = self.input_history.len() - INPUT_HISTORY_CAP;
                self.input_history.drain(0..excess);
            }
        }
        self.input_buf.clear();
        self.cursor_pos = 0;
        self.history_idx = -1;
        self.palette_idx = 0;
        text
    }

    /// Append `prompts` (chronological: oldest first) to the arrow-browsable
    /// input history — used when a saved session is loaded so its past user
    /// prompts recall exactly like the current session's. The session's most
    /// recent prompt lands at the end, so it's the first surfaced by Up. Mirrors
    /// [`Self::take_input`]'s dedup (skip empties and consecutive repeats),
    /// enforces the same cap, and resets the browse cursor.
    pub(crate) fn seed_input_history(&mut self, prompts: Vec<String>) {
        for p in prompts {
            if p.is_empty() || self.input_history.last() == Some(&p) {
                continue;
            }
            self.input_history.push(p);
        }
        if self.input_history.len() > INPUT_HISTORY_CAP {
            let excess = self.input_history.len() - INPUT_HISTORY_CAP;
            self.input_history.drain(0..excess);
        }
        self.history_idx = -1;
    }

    /// If `pasted` is a single dropped image file, capture it as an
    /// [`Attachment`] and return the `[Image #id]` chip text to insert into the
    /// buffer in place of the raw path. Returns `None` when the paste isn't a
    /// lone image (the caller then inserts it as ordinary text). Decoding lives
    /// in `engine::at_expand::load_dropped_image` — the single source of truth
    /// for "path string -> `Part::Image`".
    pub(crate) fn try_attach_dropped_image(&mut self, pasted: &str) -> Option<String> {
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        let (_name, part) = engine::at_expand::load_dropped_image(pasted, &cwd)?;
        let id = self.next_attachment_id;
        self.next_attachment_id += 1;
        let att = Attachment { id, part };
        let chip = att.chip();
        self.attachments.push(att);
        Some(chip)
    }

    /// Drain the attachments whose `[Image #id]` chip still appears in `text`
    /// (the user kept the chip), returning their image parts in attachment
    /// order. Attachments whose chip was edited out of the text are dropped.
    /// Clears the attachment list either way — a submit consumes the composer.
    pub(crate) fn take_attachments_for(&mut self, text: &str) -> Vec<Part> {
        let taken = self
            .attachments
            .iter()
            .filter(|a| text.contains(&a.chip()))
            .map(|a| a.part.clone())
            .collect();
        self.attachments.clear();
        taken
    }

    pub(crate) fn history_up(&mut self) {
        let max = self.input_history.len() as i32 - 1;
        if max < 0 {
            return;
        }
        if self.history_idx < max {
            self.history_idx += 1;
        }
        let idx = (self.input_history.len() as i32 - 1 - self.history_idx) as usize;
        self.input_buf = self.input_history[idx].clone();
        self.cursor_pos = self.input_buf.chars().count();
    }

    pub(crate) fn history_down(&mut self) {
        if self.history_idx <= 0 {
            self.history_idx = -1;
            self.input_buf.clear();
            self.cursor_pos = 0;
            return;
        }
        self.history_idx -= 1;
        let idx = (self.input_history.len() as i32 - 1 - self.history_idx) as usize;
        self.input_buf = self.input_history[idx].clone();
        self.cursor_pos = self.input_buf.chars().count();
    }

    /// Finalize the active block. For Text/Thinking, the trailing partial
    /// line (if any) is pushed to `pending_blocks`. The joiner pass in
    /// `flush_pending` is responsible for the blank line that separates
    /// this block from the next — uniform Codex/Claude-style spacing
    /// applied at the join site, not baked into each renderer.
    pub(crate) fn flush_active(&mut self) {
        let Some(mut block) = self.active_block.take() else {
            return;
        };
        let drop_empty = match &block {
            TurnBlock::Text { text } => text.is_empty(),
            TurnBlock::Thinking { text, .. } => text.is_empty(),
            _ => false,
        };
        // Settle a Thinking block: stamp the elapsed wall-clock so the
        // compact `◇ Thought for Xs` row in scrollback shows real time.
        // The turn-total token count is recorded separately by the Done
        // event via the Stats block.
        if let TurnBlock::Thinking {
            elapsed_ms,
            expanded,
            ..
        } = &mut block
        {
            if elapsed_ms.is_none() {
                if let Some(start) = self.thinking_started_at.take() {
                    *elapsed_ms = Some(start.elapsed().as_millis() as u64);
                }
            }
            // Inherit the turn's current view state so a block settling after a
            // mid-turn `Ctrl+R` comes in expanded (or collapsed) to match.
            *expanded = self.thinking_expanded;
        }
        if !drop_empty {
            self.pending_blocks.push(block);
        }
        // Spacing between this finalized block and whatever lands next
        // is handled by the joiner in `flush_pending`. No trailing
        // separator pushed here.
        self.stream_in_fence = false;
    }

    /// Append `data` to the active block when it's already Text, or finalize
    /// whatever else was active and start a new Text block. The accumulated
    /// `text` is just the *partial trailing line* — `drain_streaming_lines`
    /// peels off complete lines and pushes them to scrollback as they form.
    pub(crate) fn append_text(&mut self, data: &str) {
        let starting_new = !matches!(self.active_block, Some(TurnBlock::Text { .. }));
        if starting_new {
            self.flush_active();
            self.active_block = Some(TurnBlock::Text {
                text: String::new(),
            });
            self.stream_in_fence = false;
            // Reset the /copy buffer so it captures just this Text block's
            // content, not whatever was in a previous turn.
            self.last_response.clear();
        }
        if let Some(TurnBlock::Text { text }) = &mut self.active_block {
            text.push_str(data);
            self.last_response.push_str(data);
        }
    }

    /// Same shape as `append_text`, for Thinking deltas. Thinking blocks default
    /// to collapsed; `Ctrl+R` expands an individual block. (There is no global
    /// compact/expanded preference — see `capability-thinking`.)
    pub(crate) fn append_thinking(&mut self, data: &str) {
        if !matches!(self.active_block, Some(TurnBlock::Thinking { .. })) {
            self.flush_active();
            let expanded = false;
            self.active_block = Some(TurnBlock::Thinking {
                text: String::new(),
                elapsed_ms: None,
                expanded,
            });
            self.thinking_started_at = Some(std::time::Instant::now());
        }
        if let Some(TurnBlock::Thinking { text, .. }) = &mut self.active_block {
            text.push_str(data);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn img(id: usize) -> Attachment {
        Attachment {
            id,
            part: Part::Image {
                media_type: "image/png".into(),
                data: "AAAA".into(),
            },
        }
    }

    fn test_app() -> App {
        App::new(
            "test:model".into(),
            Arc::new(config::Config::default()),
            Arc::new(config::Config::default()),
            None,
            Vec::new(),
        )
    }

    fn unique_tmp_path() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        static CTR: AtomicU64 = AtomicU64::new(0);
        let n = CTR.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        std::env::temp_dir().join(format!("lulu-app-config-{pid}-{nanos}-{n}.yaml"))
    }

    #[test]
    fn runtime_save_persists_global_doc_not_project_merged_view() {
        let global = config::Config {
            model: Some("anthropic:global".into()),
            ..config::Config::default()
        };

        let mut merged = global.clone();
        merged.model = Some("openai:project".into());
        merged
            .providers
            .entry("openai".into())
            .or_default()
            .base_url = Some("http://project-only.invalid/v1".into());

        let mut app = App::new(
            "openai:project".into(),
            Arc::new(merged),
            Arc::new(global),
            None,
            Vec::new(),
        );
        let path = unique_tmp_path();
        app.config_writer = crate::config_writer::ConfigWriter::new(path.clone());

        app.persist_permission_mode("bypass");

        assert_eq!(
            app.config.model.as_deref(),
            Some("openai:project"),
            "runtime merged view keeps the project model"
        );
        assert_eq!(
            app.global_config.model.as_deref(),
            Some("anthropic:global"),
            "global write authority must not adopt the project model"
        );
        assert!(
            app.global_config
                .providers
                .get("openai")
                .and_then(|p| p.base_url.as_deref())
                .is_none(),
            "project provider base_url must not leak into global doc"
        );
        assert_eq!(
            app.global_config.permission_mode().as_deref(),
            Some("bypass"),
            "the touched setting is still persisted to the global doc"
        );
        let raw = std::fs::read_to_string(&path).expect("global config written");
        assert!(raw.contains("bypass"));
        assert!(!raw.contains("openai:project"));
        assert!(!raw.contains("project-only.invalid"));
        std::fs::remove_file(path).ok();
    }

    #[test]
    fn take_attachments_keeps_only_surviving_chips_and_clears() {
        let mut app = test_app();
        app.attachments = vec![img(1), img(2), img(10)];
        // The user kept chips #1 and #10 but deleted #2's chip from the text.
        let parts = app.take_attachments_for("look at [Image #1] and [Image #10]");
        assert_eq!(
            parts.len(),
            2,
            "only attachments whose chip survives attach"
        );
        assert!(app.attachments.is_empty(), "submit consumes the composer");
    }

    #[test]
    fn chip_one_is_not_matched_inside_chip_ten() {
        // The `]` anchors the chip: `[Image #1]` must not match in `[Image #10]`.
        let mut app = test_app();
        app.attachments = vec![img(1)];
        let parts = app.take_attachments_for("only [Image #10] is here");
        assert!(parts.is_empty(), "#1 must not match inside #10");
    }

    #[test]
    fn no_chips_in_text_drops_all_attachments() {
        let mut app = test_app();
        app.attachments = vec![img(1), img(2)];
        let parts = app.take_attachments_for("plain message, chips were deleted");
        assert!(parts.is_empty());
        assert!(app.attachments.is_empty());
    }

    fn thinking(text: &str, expanded: bool) -> TurnBlock {
        TurnBlock::Thinking {
            text: text.to_string(),
            elapsed_ms: Some(1),
            expanded,
        }
    }

    fn thinking_states(app: &App) -> Vec<bool> {
        app.transcript_cells
            .iter()
            .filter_map(|c| match &c.block {
                TurnBlock::Thinking { expanded, .. } => Some(*expanded),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn toggle_thinking_expands_then_collapses_the_whole_turn() {
        let mut app = test_app();
        // Prior turn — must stay untouched.
        app.push_transcript_cell(thinking("prior", false));
        app.push_transcript_cell(TurnBlock::UserBar { text: "ask".into() });
        // Current turn — two thinking segments split by a tool call.
        app.push_transcript_cell(thinking("a", false));
        app.push_transcript_cell(TurnBlock::ToolCall {
            call_id: "c".into(),
            name: "bash".into(),
            args: serde_json::Value::Null,
            status: crate::turn::ToolStatus::Done,
            result: None,
            elapsed_ms: Some(5),
        });
        app.push_transcript_cell(thinking("b", false));

        // First press: expand every thinking block in the current turn only.
        assert!(app.toggle_current_turn_thinking());
        assert_eq!(
            thinking_states(&app),
            vec![false, true, true],
            "prior-turn block stays collapsed; both current-turn blocks expand"
        );

        // Second press: collapse them all again.
        assert!(app.toggle_current_turn_thinking());
        assert_eq!(thinking_states(&app), vec![false, false, false]);
    }

    #[test]
    fn toggle_thinking_from_mixed_state_forces_one_unified_state() {
        let mut app = test_app();
        app.push_transcript_cell(TurnBlock::UserBar { text: "ask".into() });
        app.push_transcript_cell(thinking("a", false));
        app.push_transcript_cell(thinking("b", true));
        // First press flips the (false) turn intent to expanded and forces
        // every block to it — no per-block flip that would leave segments out
        // of sync.
        assert!(app.toggle_current_turn_thinking());
        assert_eq!(thinking_states(&app), vec![true, true]);
    }

    #[test]
    fn toggle_thinking_is_a_noop_without_thinking_blocks() {
        let mut app = test_app();
        app.push_transcript_cell(TurnBlock::UserBar { text: "ask".into() });
        assert!(!app.toggle_current_turn_thinking());
    }

    #[test]
    fn thinking_settling_after_expand_inherits_the_expanded_state() {
        // The reported bug: Ctrl+R mid-turn expanded the settled blocks, but a
        // thinking segment that settled *afterwards* came in collapsed.
        let mut app = test_app();
        app.push_transcript_cell(TurnBlock::UserBar { text: "ask".into() });
        app.push_transcript_cell(thinking("a", false));
        assert!(app.toggle_current_turn_thinking(), "user expands the turn");

        // A later thinking segment streams in and settles.
        app.append_thinking("later reasoning");
        app.flush_active();

        match app.pending_blocks.last() {
            Some(TurnBlock::Thinking { expanded, text, .. }) => {
                assert_eq!(text.as_str(), "later reasoning");
                assert!(*expanded, "a late block inherits the turn's expanded state");
            }
            other => panic!("expected a settled thinking block, got {other:?}"),
        }
    }

    #[test]
    fn new_turn_resets_thinking_to_collapsed() {
        let mut app = test_app();
        app.thinking_expanded = true;
        app.start_stream();
        assert!(
            !app.thinking_expanded,
            "each turn starts with reasoning collapsed by default"
        );
    }
}
