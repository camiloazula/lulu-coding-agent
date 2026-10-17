use agent::Part;

use crate::app::{App, Attachment};
use crate::file_picker;

const INPUT_HISTORY_CAP: usize = 2_000;

impl App {
    /// Ensure the file index is populated. The scan itself runs in the
    /// background from startup (see `App::new`); this just drains the result
    /// once it's ready, never blocking. If the background scan hasn't
    /// finished yet (a very fast first `@` on a huge repo), this returns
    /// whatever's cached so far — empty on the very first call — rather than
    /// stalling the event loop to wait for it.
    fn ensure_file_index(&mut self) -> &[file_picker::FileEntry] {
        if self.composer.file_index.is_none() {
            if let Some(rx) = &self.composer.file_index_rx {
                if let Ok(entries) = rx.try_recv() {
                    self.composer.file_index = Some(entries);
                    self.composer.file_index_rx = None;
                }
            }
        }
        self.composer.file_index.as_deref().unwrap_or(&[])
    }

    /// Recompute the `@`-mention picker entries from `input_buf` / `cursor_pos`.
    /// Called after every key — but only resets the selection index when the
    /// query string actually changed (i.e. the user typed or deleted), so
    /// arrow-key navigation in the picker isn't clobbered by the refresh.
    pub(crate) fn refresh_file_picker(&mut self) {
        let mention = if self.lists_closed() {
            None
        } else {
            file_picker::detect_at_mention(&self.composer.input_buf, self.composer.cursor_pos)
        };
        if let Some((at_char, query)) = mention {
            let files: Vec<file_picker::FileEntry> = {
                let idx = self.ensure_file_index();
                file_picker::query_files(idx, &query, 20)
            };
            let query_changed =
                self.composer.fp_at_char != Some(at_char) || self.composer.fp_last_query != query;
            self.composer.fp_entries = files;
            self.composer.fp_at_char = Some(at_char);
            self.composer.fp_last_query = query;
            if query_changed {
                self.composer.fp_idx = 0;
            } else {
                // Clamp in case the entry list shrank since last refresh.
                self.composer.fp_idx = self
                    .composer
                    .fp_idx
                    .min(self.composer.fp_entries.len().saturating_sub(1));
            }
        } else {
            self.composer.fp_entries.clear();
            self.composer.fp_idx = 0;
            self.composer.fp_at_char = None;
            self.composer.fp_last_query.clear();
        }
    }

    /// Whether `esc` closed the command list and the file picker at the
    /// current input text (they reopen as soon as the text changes).
    pub(crate) fn lists_closed(&self) -> bool {
        self.composer.closed_for.as_deref() == Some(self.composer.input_buf.as_str())
    }

    /// Close the command list and the file picker until the input changes
    /// (the esc ladder's second step, spec §6.2). The text stays.
    pub(crate) fn close_lists(&mut self) {
        self.composer.closed_for = Some(self.composer.input_buf.clone());
        self.composer.palette_idx = 0;
        self.refresh_file_picker();
    }

    /// Empty the input: text, attachments, caret and history walk (`ctrl+c`,
    /// or `esc` twice).
    pub(crate) fn clear_input(&mut self) {
        self.composer.input_buf.clear();
        self.composer.attachments.clear();
        self.composer.cursor_pos = 0;
        self.composer.palette_idx = 0;
        self.composer.history_idx = -1;
        self.disarm_double_presses();
    }

    /// Replace the active `@…` fragment with the selected entry's path. Adds
    /// a trailing `/` for dirs (keeps the picker open) or a space for files
    /// (closes the picker).
    pub(crate) fn complete_at_mention(
        &mut self,
        entry: &file_picker::FileEntry,
        with_trailing_space: bool,
    ) {
        let Some(at_char) = self.composer.fp_at_char else {
            return;
        };
        let chars: Vec<char> = self.composer.input_buf.chars().collect();
        let head: String = chars[..at_char].iter().collect();
        let tail: String = chars[self.composer.cursor_pos.min(chars.len())..]
            .iter()
            .collect();
        let suffix = if entry.is_dir {
            "/"
        } else if with_trailing_space {
            " "
        } else {
            ""
        };
        let insert = format!("@{}{}", entry.rel_path, suffix);
        let new_cursor = at_char + insert.chars().count();
        self.composer.input_buf = format!("{head}{insert}{tail}");
        self.composer.cursor_pos = new_cursor;
        if entry.is_dir {
            // Stay open so the user can drill in.
            self.refresh_file_picker();
        } else {
            self.composer.fp_entries.clear();
            self.composer.fp_at_char = None;
        }
    }

    pub(crate) fn insert_char(&mut self, ch: char) {
        let byte = self
            .composer
            .input_buf
            .char_indices()
            .nth(self.composer.cursor_pos)
            .map_or(self.composer.input_buf.len(), |(i, _)| i);
        self.composer.input_buf.insert(byte, ch);
        self.composer.cursor_pos += 1;
    }

    /// Bulk-insert a string at the cursor (used for pasted text). `\r\n`
    /// and lone `\r` are normalised to `\n` so a paste from Windows /
    /// classic-Mac clipboards doesn't leave stray CRs in the buffer.
    pub(crate) fn insert_str(&mut self, s: &str) {
        let normalised: String = s.replace("\r\n", "\n").replace('\r', "\n");
        let byte = self
            .composer
            .input_buf
            .char_indices()
            .nth(self.composer.cursor_pos)
            .map_or(self.composer.input_buf.len(), |(i, _)| i);
        self.composer.input_buf.insert_str(byte, &normalised);
        self.composer.cursor_pos += normalised.chars().count();
        // A paste between two presses is not a double press.
        self.disarm_double_presses();
    }

    /// Forget a first `esc` (clear) or `ctrl+c` (quit) press: the second
    /// must follow it with nothing in between.
    pub(crate) fn disarm_double_presses(&mut self) {
        self.composer.esc_armed_at = None;
        self.turn.ctrl_c_armed_at = None;
    }

    pub(crate) fn delete_before(&mut self) {
        if self.composer.cursor_pos == 0 {
            return;
        }
        if let Some(chip) = self.chip_at_caret(true) {
            self.remove_chars(chip);
            return;
        }
        let byte = self
            .composer
            .input_buf
            .char_indices()
            .nth(self.composer.cursor_pos - 1)
            .map_or(0, |(i, _)| i);
        self.composer.input_buf.remove(byte);
        self.composer.cursor_pos -= 1;
    }

    pub(crate) fn delete_after(&mut self) {
        if self.composer.cursor_pos >= self.composer.input_buf.chars().count() {
            return;
        }
        if let Some(chip) = self.chip_at_caret(false) {
            self.remove_chars(chip);
            return;
        }
        let byte = self
            .composer
            .input_buf
            .char_indices()
            .nth(self.composer.cursor_pos)
            .map_or(self.composer.input_buf.len(), |(i, _)| i);
        self.composer.input_buf.remove(byte);
    }

    pub(crate) fn move_left(&mut self) {
        if self.composer.cursor_pos > 0 {
            self.composer.cursor_pos -= 1;
        }
    }
    pub(crate) fn move_right(&mut self) {
        if self.composer.cursor_pos < self.composer.input_buf.chars().count() {
            self.composer.cursor_pos += 1;
        }
    }

    pub(crate) fn take_input(&mut self) -> String {
        let text = self.composer.input_buf.clone();
        if !text.is_empty() && self.composer.input_history.last().map(String::as_str) != Some(&text)
        {
            self.composer.input_history.push(text.clone());
            self.cap_input_history();
        }
        self.composer.input_buf.clear();
        self.composer.cursor_pos = 0;
        self.composer.history_idx = -1;
        self.composer.palette_idx = 0;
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
            if p.is_empty() || self.composer.input_history.last() == Some(&p) {
                continue;
            }
            self.composer.input_history.push(p);
        }
        self.cap_input_history();
        self.composer.history_idx = -1;
    }

    /// Drop the oldest history entries past the cap, and the images kept with
    /// them.
    fn cap_input_history(&mut self) {
        if self.composer.input_history.len() > INPUT_HISTORY_CAP {
            let excess = self.composer.input_history.len() - INPUT_HISTORY_CAP;
            self.composer.input_history.drain(0..excess);
            let history = &self.composer.input_history;
            self.composer
                .history_images
                .retain(|text, _| history.contains(text));
        }
    }

    /// Keep `attachments` with the history entry `text` (added when it is not
    /// there), so recalling it with `↑` puts the images back under their chips.
    /// Entries are found by their exact text: an identical older entry (one
    /// seeded from a saved session can repeat a chip) would bring these images
    /// back too.
    pub(crate) fn keep_images_in_history(&mut self, text: &str, attachments: Vec<Attachment>) {
        if attachments.is_empty() {
            return;
        }
        if !self
            .composer
            .input_history
            .iter()
            .any(|entry| entry == text)
        {
            self.composer.input_history.push(text.to_string());
            self.cap_input_history();
        }
        self.composer
            .history_images
            .insert(text.to_string(), attachments);
    }

    /// Show history entry `idx` in the input, with the images kept for it.
    fn recall_history_entry(&mut self, idx: usize) {
        self.composer.input_buf = self.composer.input_history[idx].clone();
        self.composer.cursor_pos = self.composer.input_buf.chars().count();
        let kept = self.composer.history_images.get(&self.composer.input_buf);
        for attachment in kept.into_iter().flatten() {
            let held = self
                .composer
                .attachments
                .iter()
                .any(|held| held.id == attachment.id);
            if !held {
                self.composer.attachments.push(attachment.clone());
            }
        }
    }

    /// If `pasted` is a single dropped image file, capture it as an
    /// [`Attachment`] and return the `[Image #id]` chip text to insert into the
    /// buffer in place of the raw path. Returns `None` when the paste isn't a
    /// lone image (the caller then inserts it as ordinary text). Decoding lives
    /// in `agent::capabilities_core::attach::load_dropped_image` — the single source of
    /// truth for "path string -> `Part::Image`", shared with the agent's
    /// `@`-expansion rather than reached for through the orchestrator crate.
    pub(crate) fn try_attach_dropped_image(&mut self, pasted: &str) -> Option<String> {
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        let (_name, part) = agent::capabilities_core::attach::load_dropped_image(pasted, &cwd)?;
        let id = self.composer.next_attachment_id;
        self.composer.next_attachment_id += 1;
        let att = Attachment { id, part };
        let chip = att.chip();
        self.composer.attachments.push(att);
        Some(chip)
    }

    /// Drain the attachments whose `[Image #id]` chip still appears in `text`
    /// (the user kept the chip), returning their image parts in attachment
    /// order. Attachments whose chip was edited out of the text are dropped.
    /// Clears the attachment list either way — a submit consumes the composer.
    pub(crate) fn take_attachments_for(&mut self, text: &str) -> Vec<Part> {
        let taken = self
            .composer
            .attachments
            .iter()
            .filter(|a| text.contains(&a.chip()))
            .map(|a| a.part.clone())
            .collect();
        self.composer.attachments.clear();
        taken
    }

    pub(crate) fn history_up(&mut self) {
        let max = self.composer.input_history.len() as i32 - 1;
        if max < 0 {
            return;
        }
        if self.composer.history_idx < max {
            self.composer.history_idx += 1;
        }
        let idx =
            (self.composer.input_history.len() as i32 - 1 - self.composer.history_idx) as usize;
        self.recall_history_entry(idx);
    }

    pub(crate) fn history_down(&mut self) {
        if self.composer.history_idx <= 0 {
            self.composer.history_idx = -1;
            self.composer.input_buf.clear();
            self.composer.cursor_pos = 0;
            return;
        }
        self.composer.history_idx -= 1;
        let idx =
            (self.composer.input_history.len() as i32 - 1 - self.composer.history_idx) as usize;
        self.recall_history_entry(idx);
    }
}
