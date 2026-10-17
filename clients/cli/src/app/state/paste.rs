//! The composer's long pastes (spec §9.1): holding a paste behind its chip,
//! putting the text back when the message is sent, and treating a chip as one
//! unit when it is deleted.

use std::ops::Range;

use crate::app::paste::{self, PastedText};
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
    /// text it stands for. One pass, left to right: a chip written inside a
    /// pasted text is that text, not another paste. A chip that was edited, or
    /// that names no paste, stays as it is.
    pub(crate) fn expand_pastes(&self, text: &str) -> String {
        if self.composer.pastes.is_empty() {
            return text.to_string();
        }
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::with_capacity(text.len());
        let mut from = 0;
        for range in self.paste_chip_ranges(&chars) {
            let held = self.held_paste_in(&chars[range.clone()]);
            let Some(held) = held else { continue };
            out.extend(&chars[from..range.start]);
            out.push_str(&held.text);
            from = range.end;
        }
        out.extend(&chars[from..]);
        out
    }

    /// A slash command with its pastes put back in the arguments. The verb is
    /// what was typed: when a chip touches it (`/` then a paste, `/compact`
    /// then a paste that starts the next word), the text is left as typed, so a
    /// paste can never pick the command.
    pub(crate) fn expand_pastes_after_verb(&self, text: &str) -> String {
        let chars: Vec<char> = text.chars().collect();
        let chips = self.paste_chip_ranges(&chars);
        let in_chip = |at: usize| chips.iter().any(|chip| chip.contains(&at));
        let verb_end = (0..chars.len())
            .find(|&at| chars[at].is_whitespace() && !in_chip(at))
            .unwrap_or(chars.len());
        if chips.iter().any(|chip| chip.start < verb_end) {
            return text.to_string();
        }
        let verb: String = chars[..verb_end].iter().collect();
        let rest: String = chars[verb_end..].iter().collect();
        format!("{verb}{}", self.expand_pastes(&rest))
    }

    /// Where the chips of held pastes sit in `chars`.
    pub(crate) fn paste_chip_ranges(&self, chars: &[char]) -> Vec<Range<usize>> {
        paste::chip_ranges(chars)
            .into_iter()
            .filter(|(range, _)| self.held_paste_in(&chars[range.clone()]).is_some())
            .map(|(range, _)| range)
            .collect()
    }

    /// The paste whose chip is exactly `chip`.
    fn held_paste_in(&self, chip: &[char]) -> Option<&PastedText> {
        let id = paste::chip_ranges(chip)
            .into_iter()
            .find(|(range, _)| range.start == 0 && range.end == chip.len())
            .map(|(_, id)| id)?;
        let held = self.composer.pastes.get(&id)?;
        (held.chip.chars().eq(chip.iter().copied())).then_some(held)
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
