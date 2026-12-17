//! The composer: its state, and the methods on `App` that work on it. The
//! composer's long pastes (spec §9.1): holding a paste behind its chip,
//! putting the text back when the message is sent, and treating a chip as one
//! unit when it is deleted. The rules of a chip are `agent::paste`'s, the
//! same in every frontend.

use std::collections::HashMap;
use std::ops::Range;
use std::path::PathBuf;
use std::time::Instant;

use agent::file_picker;
use agent::paste::{self, PastedText};
use agent::typed::{Newer, Recalled, SentHistory};
use agent::Part;

use crate::app::App;

/// An image attached in the composer via drag-drop. Held as structured state
/// (not text) so the path never has to be re-parsed out of the input: the
/// buffer shows a `[Image #id]` chip, and on submit the matching attachments
/// become real `Part::Image` content parts. Numbering is monotonic (ids are
/// never reused), so a chip's `[Image #id]` stays a stable, unambiguous handle.
#[derive(Clone)]
pub(crate) struct Attachment {
    pub(crate) id: usize,
    /// The encoded image (`Part::Image`).
    pub(crate) part: Part,
}

impl Attachment {
    /// The breadcrumb shown in the input buffer and matched on submit.
    pub(crate) fn chip(&self) -> String {
        agent::typed::image_chip(self.id)
    }
}

/// Composer, history, command-palette, and file-picker state.
pub(crate) struct ComposerState {
    pub(crate) input_buf: String,
    pub(crate) cursor_pos: usize,
    pub(crate) attachments: Vec<Attachment>,
    pub(crate) next_attachment_id: usize,
    /// The long pastes the input stands for with a chip, by the id in the chip
    /// (shared with `[Image #N]`, so no two chips ever repeat). Kept for the
    /// session: a chip recalled from history, queued behind a turn or sent
    /// back by a failed load still names its text.
    pub(crate) pastes: HashMap<usize, PastedText>,
    /// The messages sent, walked with `↑` and `↓`, and the images an entry
    /// brings back with it (see `App::keep_images_in_history`): a failed
    /// load's queued message returned while the input held other text. `↑` to
    /// the entry puts them back under their chips.
    pub(crate) history: SentHistory<Attachment>,
    /// The `/` palette's focus: rows moved from where it starts (`cmd_focus`).
    pub(crate) palette_idx: i32,
    /// The `@` picker's state (`agent::file_picker`): the files read, the
    /// mention it follows and its rows.
    pub(crate) picker: file_picker::Picker,
    pub(crate) file_index_rx: Option<std::sync::mpsc::Receiver<file_picker::Scan>>,
    /// The folder the file picker lists from, named on its title row.
    pub(crate) fp_root: PathBuf,
    /// The input text `esc` closed the command list or the file picker at:
    /// both stay closed until the text changes (the esc ladder, spec §6.2).
    pub(crate) closed_for: Option<String>,
    /// When a first `esc` on an idle input with text armed the clear the
    /// second one does (the esc ladder's last step, spec §6.2).
    pub(crate) esc_armed_at: Option<Instant>,
}

impl App {
    /// Hand the picker the files the background scan found, once it has
    /// finished. The scan itself runs from startup (see `App::new`); this just
    /// drains the result, never blocking: a very fast first `@` on a huge repo
    /// finds the picker empty until the scan lands.
    fn ensure_file_index(&mut self) {
        if !self.composer.picker.has_index() {
            if let Some(rx) = &self.composer.file_index_rx {
                if let Ok(scan) = rx.try_recv() {
                    self.composer.picker.set_scan(scan);
                    self.composer.file_index_rx = None;
                }
            }
        }
    }

    /// Let the `@`-mention picker follow `input_buf` / `cursor_pos`. Called
    /// after every key: the picker resets its selection only when the query
    /// changed (the user typed or deleted), so arrow-key navigation is not
    /// clobbered by the refresh.
    pub(crate) fn refresh_file_picker(&mut self) {
        self.ensure_file_index();
        self.composer
            .picker
            .follow(&self.composer.input_buf, self.composer.cursor_pos);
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
        self.composer.picker.close(&self.composer.input_buf);
        self.refresh_file_picker();
    }

    /// Empty the input: text, attachments, caret and history walk (`ctrl+c`,
    /// or `esc` twice).
    pub(crate) fn clear_input(&mut self) {
        self.composer.input_buf.clear();
        self.composer.attachments.clear();
        self.composer.cursor_pos = 0;
        self.composer.palette_idx = 0;
        self.composer.history.stop_browsing();
        self.disarm_double_presses();
    }

    /// Replace the active `@…` fragment with the focused entry's mention: a
    /// folder ends in `/` (the picker goes into it), a file in a space with
    /// `with_trailing_space`.
    pub(crate) fn complete_at_mention(&mut self, with_trailing_space: bool) {
        let Some(done) = self.composer.picker.choose(
            &self.composer.input_buf,
            self.composer.cursor_pos,
            with_trailing_space,
        ) else {
            return;
        };
        self.composer.input_buf = done.text;
        self.composer.cursor_pos = done.cursor;
        self.refresh_file_picker();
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
    pub(crate) fn insert_str(&mut self, text: &str) {
        let normalised: String = text.replace("\r\n", "\n").replace('\r', "\n");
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
        self.composer.history.record(&text);
        self.composer.input_buf.clear();
        self.composer.cursor_pos = 0;
        self.composer.palette_idx = 0;
        text
    }

    /// Append `prompts` (chronological: oldest first) to the arrow-browsable
    /// input history — used when a saved session is loaded so its past user
    /// prompts recall exactly like the current session's. The session's most
    /// recent prompt lands at the end, so it's the first surfaced by Up. Skips
    /// empties and consecutive repeats as [`Self::take_input`] does, keeps the
    /// same cap, and resets the browse cursor (`SentHistory::seed`).
    pub(crate) fn seed_input_history(&mut self, prompts: Vec<String>) {
        self.composer.history.seed(prompts);
    }

    /// Keep `attachments` with the history entry `text` (added when it is not
    /// there), so recalling it with `↑` puts the images back under their chips.
    /// Entries are found by their exact text: an identical older entry (one
    /// seeded from a saved session can repeat a chip) would bring these images
    /// back too.
    pub(crate) fn keep_images_in_history(&mut self, text: &str, attachments: Vec<Attachment>) {
        self.composer.history.keep_attachments(text, attachments);
    }

    /// If `pasted` is a single dropped image file, capture it as an
    /// [`Attachment`] and return the `[Image #id]` chip text to insert into the
    /// buffer in place of the raw path. Returns `None` when the paste isn't a
    /// lone image (the caller then inserts it as ordinary text). Decoding lives
    /// in `agent::capabilities_core::attach::load_dropped_image` — the single source of
    /// truth for "path string -> `Part::Image`", shared with the agent's
    /// `@`-expansion rather than reached for through the orchestrator crate.
    pub(crate) fn try_attach_dropped_image(&mut self, pasted: &str) -> Option<String> {
        let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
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
            .filter(|attachment| text.contains(&attachment.chip()))
            .map(|attachment| attachment.part.clone())
            .collect();
        self.composer.attachments.clear();
        taken
    }

    pub(crate) fn history_up(&mut self) {
        let composer = &mut self.composer;
        if let Some(recalled) = composer.history.older() {
            recall_history_entry(
                &recalled,
                &mut composer.input_buf,
                &mut composer.cursor_pos,
                &mut composer.attachments,
            );
        }
    }

    pub(crate) fn history_down(&mut self) {
        let composer = &mut self.composer;
        match composer.history.newer() {
            Some(Newer::Entry(recalled)) => recall_history_entry(
                &recalled,
                &mut composer.input_buf,
                &mut composer.cursor_pos,
                &mut composer.attachments,
            ),
            // Past the newest, or not walking: an empty input.
            Some(Newer::Present) | None => {
                composer.input_buf.clear();
                composer.cursor_pos = 0;
            }
        }
    }
}

/// Show a history entry in the input, with the images kept for it that the
/// input does not hold already.
fn recall_history_entry(
    recalled: &Recalled<'_, Attachment>,
    input_buf: &mut String,
    cursor_pos: &mut usize,
    held: &mut Vec<Attachment>,
) {
    recalled.text.clone_into(input_buf);
    *cursor_pos = input_buf.chars().count();
    for attachment in recalled.attachments {
        if !held.iter().any(|kept| kept.id == attachment.id) {
            held.push(attachment.clone());
        }
    }
}

impl App {
    /// A paste into the main input: a lone dropped image becomes its
    /// `[Image #N]` chip, a long text its `[Pasted text #N · …]` chip, and
    /// anything else goes in as it is.
    pub(crate) fn paste_into_input(&mut self, pasted: &str) {
        if let Some(chip) = self.try_attach_dropped_image(pasted) {
            self.insert_str(&chip);
            return;
        }
        let text = paste::normalise_newlines(pasted);
        if paste::is_long(&text) {
            let chip = self.hold_paste(text);
            self.insert_str(&chip);
        } else {
            self.insert_str(pasted);
        }
    }

    /// Keep `text` under a new chip and return the chip. The id comes from the
    /// counter `[Image #N]` uses, so a chip is never repeated.
    fn hold_paste(&mut self, text: String) -> String {
        let id = self.composer.next_attachment_id;
        self.composer.next_attachment_id += 1;
        let chip = paste::chip_label(id, &text);
        self.composer.pastes.insert(
            id,
            PastedText {
                chip: chip.clone(),
                text,
            },
        );
        chip
    }

    /// `text` with each chip of a paste this composer holds swapped for the
    /// text it stands for (`agent::paste::expand`).
    pub(crate) fn expand_pastes(&self, text: &str) -> String {
        paste::expand(text, &self.composer.pastes)
    }

    /// Whether `chip`, written as `text`, stands for content this composer
    /// holds: an image attachment still here, a paste whose chip reads exactly
    /// so (`tui::typed`, the input colours only a held chip).
    pub(crate) fn holds_chip(&self, chip: agent::typed::Chip, text: &str) -> bool {
        match chip {
            agent::typed::Chip::Image(id) => {
                self.composer.attachments.iter().any(|held| held.id == id)
            }
            agent::typed::Chip::Paste(id) => paste::holds(id, text, &self.composer.pastes),
        }
    }

    /// Where the chips of held pastes sit in `chars`.
    pub(crate) fn paste_chip_ranges(&self, chars: &[char]) -> Vec<Range<usize>> {
        paste::held_ranges(chars, &self.composer.pastes)
    }

    /// The chip of a held paste that ends at the caret (`backspace`) or starts
    /// at it (`delete`), as char positions: a chip goes whole, since half of
    /// one would be neither the text nor words.
    pub(crate) fn chip_at_caret(&self, backwards: bool) -> Option<Range<usize>> {
        if self.composer.pastes.is_empty() {
            return None;
        }
        let chars: Vec<char> = self.composer.input_buf.chars().collect();
        let caret = self.composer.cursor_pos;
        self.paste_chip_ranges(&chars).into_iter().find(|range| {
            if backwards {
                range.end == caret
            } else {
                range.start == caret
            }
        })
    }

    /// Remove the chars in `range` from the buffer and put the caret where
    /// they began.
    pub(crate) fn remove_chars(&mut self, range: Range<usize>) {
        let buf = &mut self.composer.input_buf;
        let byte_at = |buf: &str, n: usize| buf.char_indices().nth(n).map_or(buf.len(), |(i, _)| i);
        let (from, to) = (byte_at(buf, range.start), byte_at(buf, range.end));
        buf.replace_range(from..to, "");
        self.composer.cursor_pos = range.start;
    }
}
