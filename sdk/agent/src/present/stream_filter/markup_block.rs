//! A block of leaked markup (`<thinking>…</thinking>`): held out of sight
//! until its closing tag, and what becomes of it when that never comes.

use super::scan::{self, Angle, Tag};
use super::{tick_run, Cursor, FilterNext, FilterState, Held, StreamFilter, MAX_TICKS};

/// Why a block that has not closed is let go.
pub(super) enum Release {
    /// The text ended, or a fence line cut the prose short: no closing tag
    /// follows in it.
    Unclosed,
    /// It ran past the cap on what is held.
    Cap,
}

impl StreamFilter {
    /// A block that does not close is a mention: its opening tag is hidden
    /// alone, and the text after it is read again as prose, so a block that
    /// closes inside it is still hidden.
    pub(super) fn release_block(&mut self, cursor: &mut Cursor, why: Release) {
        let Some(mut held) = self.held.take() else {
            return;
        };
        match (why, self.mode) {
            (Release::Cap, _) => self.gave_up_blocks = true,
            (Release::Unclosed, FilterState::Suppress(tag)) => self.unclosed.push(tag),
            (Release::Unclosed, _) => {}
        }
        self.mode = FilterState::Prose;
        self.had_leaked = true;
        let after = held.text.split_off(held.open_len);
        self.reread(cursor, Held::of(after, false));
    }

    /// The block ended at the closing tag met inside a span that never
    /// closed: it was no code. What follows the tag is read again as prose.
    fn end_block_at_closer(&mut self, cursor: &mut Cursor) {
        let Some(mut held) = self.held.take() else {
            return;
        };
        let after = held.text.split_off(held.closer.unwrap_or(held.text.len()));
        self.mode = FilterState::Prose;
        self.had_leaked = true;
        self.reread(cursor, Held::of(after, false));
    }

    /// The text is over, or a fence line cut the prose the block is in short.
    pub(super) fn settle_block(&mut self, cursor: &mut Cursor) {
        if self.held.as_ref().is_some_and(|held| held.closer.is_some()) {
            self.end_block_at_closer(cursor);
        } else {
            self.release_block(cursor, Release::Unclosed);
        }
    }

    pub(super) fn suppress(&mut self, cursor: &mut Cursor, tag: &'static Tag) -> FilterNext {
        match self.opens_fence(cursor) {
            Err(step) => return step,
            Ok(Some(_)) => {
                // The sanitizer reads the prose on each side of a fence apart.
                self.settle_block(cursor);
                return FilterNext::Again;
            }
            Ok(None) => {}
        }
        let rest = cursor.rest();
        let Some(event) = rest.find(['<', '`', '\n']) else {
            self.sink(cursor, rest.len());
            return self.cap_held(cursor);
        };
        self.sink(cursor, event);
        let rest = cursor.rest();
        let span = self.held.as_ref().and_then(|held| held.span);
        match rest.as_bytes()[0] {
            b'<' => match scan::angle(rest, cursor.last) {
                Angle::Close(closing, len) if closing.is(tag) => {
                    let Some(held) = self.held.as_mut() else {
                        return FilterNext::Again;
                    };
                    if span.is_none() {
                        self.held = None;
                        self.mode = FilterState::Prose;
                        self.hide(cursor, len);
                        return FilterNext::Again;
                    }
                    // In a span: code, unless the span turns out never to close.
                    held.closer.get_or_insert(held.text.len() + len);
                    self.sink(cursor, len);
                }
                Angle::Partial => return FilterNext::Stop,
                _ => self.sink(cursor, 1),
            },
            b'`' => {
                let run = tick_run(rest);
                if run == rest.len() && run < MAX_TICKS && !cursor.last {
                    return FilterNext::Stop;
                }
                self.sink(cursor, run);
                if let Some(held) = self.held.as_mut() {
                    match held.span {
                        None => held.span = Some(run),
                        Some(ticks) if ticks == run => {
                            held.span = None;
                            held.closer = None;
                        }
                        Some(_) => {}
                    }
                }
            }
            _ if span.is_some() => match scan::blank_line_follows(&rest[1..], cursor.last) {
                None => return FilterNext::Stop,
                Some(blank) => {
                    self.sink(cursor, 1);
                    if blank {
                        // A span ends with its paragraph.
                        if let Some(held) = self.held.as_mut() {
                            held.span = None;
                            if held.closer.is_some() {
                                self.end_block_at_closer(cursor);
                            }
                        }
                    }
                }
            },
            _ => self.sink(cursor, 1),
        }
        self.cap_held(cursor)
    }
}
