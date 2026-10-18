//! The composer's long pastes (spec §9.1): holding a paste behind its chip,
//! putting the text back when the message is sent, and treating a chip as one
//! unit when it is deleted. The rules of a chip are `agent::paste`'s, the
//! same in every frontend.

use std::ops::Range;

use agent::paste::{self, PastedText};

use crate::app::App;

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
