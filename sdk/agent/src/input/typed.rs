//! Typed text, classified the same wherever it is shown (tui.md §9.1, app.md
//! §9.1): the input, your message once sent, the queued row and the aside
//! card's question. A known `/command` is the verb, a `!cmd` is a shell
//! command (the `!` and its word bold), an `@path` is a path, an `[Image #N]`
//! an image chip and a `[Pasted text #N · …]` a paste chip; the rest is the
//! surface's own plain style.
//!
//! This decides *what* each char is; a frontend decides how that looks (the
//! TUI's `Style`, the app's `HighlightStyle`), from its own tokens.

use std::ops::Range;

use crate::input::paste;

mod sent_history;
pub use sent_history::{Newer, Recalled, SentHistory, SENT_HISTORY_CAP};

/// How many messages may wait behind a running turn (or a `/resume` load),
/// in every frontend. Without a bound a held `enter` or a paste loop queues
/// without end, growing memory and a stack of rows over the input; past it a
/// message is not queued, and the frontend says so.
pub const QUEUE_CAP: usize = 100;

/// A chip in typed text: what it stands for and its number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chip {
    /// `[Image #N]`, a dropped or pasted image.
    Image(usize),
    /// `[Pasted text #N · …]`, a long paste ([`paste`]).
    Paste(usize),
}

/// What one char of typed text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// The surface's own style.
    Plain,
    /// The known `/command` at the start.
    Verb,
    /// A `!cmd`: its arguments.
    Shell,
    /// A `!cmd`: the `!` and the command word.
    ShellWord,
    /// An `@path`.
    Path,
    /// An `[Image #N]` chip.
    ImageChip,
    /// A `[Pasted text #N · …]` chip.
    PasteChip,
}

/// Typed text and what its surface knows about it.
pub struct Typed<'a> {
    pub text: &'a str,
    /// The chars of the known `/command` at the start, `None` when it starts
    /// with none ([`known_verb_len`]).
    pub verb_len: Option<usize>,
    /// Whether a chip stands for content held: in the input only a held chip
    /// is coloured; once sent, every chip is ([`EVERY_CHIP`]), since the
    /// composer that held it is gone.
    pub held: &'a dyn Fn(Chip, &str) -> bool,
}

/// Every chip counts as held: for text already sent.
pub const EVERY_CHIP: &dyn Fn(Chip, &str) -> bool = &|_, _| true;

/// The chars of the known `/command` `text` starts with, `None` when it
/// starts with none; `is_known` says whether a verb (without its slash) is
/// one. Matches the complete verb only: partial typing has no highlight,
/// trailing arguments do not suppress it, and a chip glued to the verb
/// (`/compact[Pasted…`) is no verb at all.
pub fn known_verb_len(text: &str, is_known: impl Fn(&str) -> bool) -> Option<usize> {
    let first = text.lines().next()?;
    if !first.starts_with('/') {
        return None;
    }
    let verb_end = first.find(char::is_whitespace).unwrap_or(first.len());
    let bare = &first[1..verb_end];
    if bare.is_empty() || !is_known(bare) {
        return None;
    }
    // Slash commands are all ASCII, so byte and char counts agree.
    Some(verb_end)
}

/// What each char of `typed.text` is.
pub fn looks(typed: &Typed<'_>) -> Vec<Look> {
    let chars: Vec<char> = typed.text.chars().collect();
    let mut looks = vec![Look::Plain; chars.len()];
    if let Some(shell) = shell_ranges(&chars) {
        looks[shell.command.clone()].fill(Look::Shell);
        looks[shell.word].fill(Look::ShellWord);
    }
    for path in path_ranges(&chars) {
        looks[path].fill(Look::Path);
    }
    for (range, id) in image_chip_ranges(&chars) {
        let text: String = chars[range.clone()].iter().collect();
        if (typed.held)(Chip::Image(id), &text) {
            looks[range].fill(Look::ImageChip);
        }
    }
    for (range, id) in paste::chip_ranges(&chars) {
        let text: String = chars[range.clone()].iter().collect();
        if (typed.held)(Chip::Paste(id), &text) {
            looks[range].fill(Look::PasteChip);
        }
    }
    let verb = typed.verb_len.unwrap_or(0).min(chars.len());
    looks[..verb].fill(Look::Verb);
    looks
}

/// `looks` as runs of one look each, in char ranges, every char covered once.
pub fn runs(looks: &[Look]) -> Vec<(Range<usize>, Look)> {
    let mut out = Vec::new();
    let mut start = 0;
    while start < looks.len() {
        let look = looks[start];
        let end = looks[start..]
            .iter()
            .position(|other| *other != look)
            .map_or(looks.len(), |len| start + len);
        out.push((start..end, look));
        start = end;
    }
    out
}

/// A `!cmd`: the whole command on the first line, and the `!` with the
/// command word.
struct Shell {
    command: Range<usize>,
    word: Range<usize>,
}

/// The `!cmd` `chars` start with (after any blank), or `None`.
fn shell_ranges(chars: &[char]) -> Option<Shell> {
    let bang = chars.iter().position(|ch| !ch.is_whitespace())?;
    if chars[bang] != '!' {
        return None;
    }
    let line_end = chars[bang..]
        .iter()
        .position(|ch| *ch == '\n')
        .map_or(chars.len(), |len| bang + len);
    let word_end = chars[bang..line_end]
        .iter()
        .position(|ch| ch.is_whitespace())
        .map_or(line_end, |len| bang + len);
    Some(Shell {
        command: bang..line_end,
        word: bang..word_end,
    })
}

/// Each `@path`: an `@` at the start of a word with at least one more char
/// before the next blank (a `\ ` escape is not a blank), so an address like `a@b.c` stays plain.
fn path_ranges(chars: &[char]) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let word_start = at == 0 || chars[at - 1].is_whitespace();
        let has_path = chars.get(at + 1).is_some_and(|ch| !ch.is_whitespace());
        if chars[at] == '@' && word_start && has_path {
            // A backslash and the char after it are one escape (`\ ` is a
            // space in the path), as the loader reads a mention.
            let mut end = at + 1;
            while end < chars.len() && !chars[end].is_whitespace() {
                end += if chars[end] == '\\' && end + 1 < chars.len() {
                    2
                } else {
                    1
                };
            }
            found.push(at..end);
            at = end;
        } else {
            at += 1;
        }
    }
    found
}

/// The chip text of image attachment `id`.
pub fn image_chip(id: usize) -> String {
    format!("[Image #{id}]")
}

/// Each `[Image #N]` chip ([`image_chip`]) in `chars`, with its id.
pub fn image_chip_ranges(chars: &[char]) -> Vec<(Range<usize>, usize)> {
    let prefix: Vec<char> = "[Image #".chars().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        if !chars[at..].starts_with(&prefix) {
            at += 1;
            continue;
        }
        let digits_from = at + prefix.len();
        let digits = chars[digits_from..]
            .iter()
            .take_while(|ch| ch.is_ascii_digit())
            .count();
        let close = digits_from + digits;
        let id = chars[digits_from..close]
            .iter()
            .collect::<String>()
            .parse::<usize>();
        match id {
            Ok(id) if chars.get(close) == Some(&']') => {
                found.push((at..close + 1, id));
                at = close + 1;
            }
            _ => at += 1,
        }
    }
    found
}

#[cfg(test)]
mod tests;
