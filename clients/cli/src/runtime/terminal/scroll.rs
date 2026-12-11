//! Push lines above the inline viewport into the terminal's native
//! scrollback using ANSI scroll-region tricks.
//!
//! This is what lets a chat session feel like a normal scrollable log
//! even though the actual TUI viewport is a fixed strip at the bottom
//! of the screen. Codex calls this "insert history lines" — we use the
//! same name.
//!
//! Three building blocks live here:
//!
//!   * [`SetScrollRegion`] / [`ResetScrollRegion`] — the `\x1b[r`
//!     escape pair that restricts where line feeds cause scrolling.
//!   * [`insert_before`] — the public entry. Makes room above the
//!     viewport, writes the lines into that region, then resets the
//!     scroll region and restores the cursor.
//!   * [`write_history_line`] / [`write_spans`] — emit one styled line
//!     with line-level fg/bg merged into each span. Used only by
//!     `insert_before`.

use std::fmt;
use std::io::{self, Write};

use crossterm::{
    cursor::MoveTo,
    queue,
    style::{
        Color as CColor, Colors, Print, SetAttribute, SetBackgroundColor, SetColors,
        SetForegroundColor,
    },
    terminal::{Clear as TerminalClear, ClearType as CrosstermClearType},
    Command,
};
use ratatui::{
    backend::{Backend, IntoCrossterm},
    layout::Size,
    style::{Color, Modifier},
    text::{Line, Span},
};

use super::style::ModifierDiff;
use super::Terminal;
use crate::sanitize::sanitize_text;

/// `CSI top;bottom r` — restrict the terminal's scroll region to the given
/// 1-based inclusive range. Subsequent line feeds at the bottom of the
/// region scroll only within it, leaving the viewport (which lives below
/// the region) untouched.
#[derive(Debug, Clone)]
pub(super) struct SetScrollRegion(pub std::ops::Range<u16>);

impl Command for SetScrollRegion {
    fn write_ansi(&self, f: &mut impl fmt::Write) -> fmt::Result {
        write!(f, "\x1b[{};{}r", self.0.start, self.0.end)
    }
    #[cfg(windows)]
    fn execute_winapi(&self) -> std::io::Result<()> {
        // Never called: `is_ansi_code_supported` says the ANSI form works.
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "SetScrollRegion is ANSI-only; lulu does not run on Windows consoles",
        ))
    }
    #[cfg(windows)]
    fn is_ansi_code_supported(&self) -> bool {
        true
    }
}

/// `CSI {n} S` — scroll the active scroll region up by `n` lines. When
/// the scroll region's top is row 1, the lines that fall off the top go
/// into the terminal's native scrollback (xterm convention); otherwise
/// they're discarded. We use this to preserve content that's about to
/// be overwritten by chrome growing upward.
#[derive(Debug, Clone, Copy)]
pub(super) struct ScrollUp(pub u16);

impl Command for ScrollUp {
    fn write_ansi(&self, f: &mut impl fmt::Write) -> fmt::Result {
        write!(f, "\x1b[{}S", self.0)
    }
    #[cfg(windows)]
    fn execute_winapi(&self) -> std::io::Result<()> {
        // Never called: `is_ansi_code_supported` says the ANSI form works.
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "ScrollUp is ANSI-only; lulu does not run on Windows consoles",
        ))
    }
    #[cfg(windows)]
    fn is_ansi_code_supported(&self) -> bool {
        true
    }
}

/// `CSI r` — drop any scroll-region restriction.
#[derive(Debug, Clone, Copy)]
pub(super) struct ResetScrollRegion;

impl Command for ResetScrollRegion {
    fn write_ansi(&self, f: &mut impl fmt::Write) -> fmt::Result {
        write!(f, "\x1b[r")
    }
    #[cfg(windows)]
    fn execute_winapi(&self) -> std::io::Result<()> {
        // Never called: `is_ansi_code_supported` says the ANSI form works.
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "ResetScrollRegion is ANSI-only; lulu does not run on Windows consoles",
        ))
    }
    #[cfg(windows)]
    fn is_ansi_code_supported(&self) -> bool {
        true
    }
}

/// Push `lines` into the terminal scrollback above the inline viewport.
///
/// Implementation notes (adapted from Codex's `insert_history_lines`):
///   1. If the viewport isn't anchored at the bottom of the screen, we
///      have to make room first. Set a scroll region covering the screen
///      from the viewport top to the bottom, then emit `\x1bM` (RI) once
///      per row we want to push down. The viewport slides down by the
///      same amount.
///   2. Then set a scroll region from the top of the screen to the row
///      just above the viewport. Park the cursor at the bottom of that
///      region and `Print("\r\n")` per line — each newline scrolls the
///      region up, pushing the previous bottom row into the OS terminal's
///      native scrollback (where the user can scroll back to find it).
///   3. Reset the scroll region, restore the cursor, and update our
///      `viewport_area` so the next `draw()` paints in the right place.
///
/// The caller is responsible for wrapping lines to the viewport width —
/// our scrollback flush pipeline does that via `Paragraph::wrap`. Here
/// we just treat each `Line` as a single physical row.
pub(crate) fn insert_before<B>(
    terminal: &mut Terminal<B>,
    lines: Vec<Line<'static>>,
) -> io::Result<()>
where
    B: Backend<Error = io::Error> + Write,
{
    if lines.is_empty() {
        return Ok(());
    }
    let screen_size = terminal.backend().size().unwrap_or(Size::new(0, 0));
    let mut area = terminal.viewport_area();
    let last_cursor_pos = terminal.last_known_cursor_pos();
    // Hidden while the lines go out (the cursor walks every one of them);
    // the draw that follows shows it in place again, and sends all of it.
    terminal.hide_while_writing()?;
    let writer = terminal.pending_mut();

    let wrap_width = area.width.max(1) as usize;
    let wrapped_lines = lines.len() as u16;
    let mut should_update_area = false;

    // Phase 1: scroll the viewport down to make room (if it's not already
    // at the very bottom of the screen).
    let cursor_top = if area.bottom() < screen_size.height {
        let scroll_amount = wrapped_lines.min(screen_size.height - area.bottom());
        let top_1based = area.top() + 1;
        queue!(writer, SetScrollRegion(top_1based..screen_size.height))?;
        queue!(writer, MoveTo(0, area.top()))?;
        for _ in 0..scroll_amount {
            queue!(writer, Print("\x1bM"))?; // RI — reverse index
        }
        queue!(writer, ResetScrollRegion)?;
        let cursor_top = area.top().saturating_sub(1);
        area.y += scroll_amount;
        should_update_area = true;
        cursor_top
    } else {
        area.top().saturating_sub(1)
    };

    // Phase 2: write the lines into the region above the viewport. Each
    // `\r\n` inside the scroll region pushes the top line up into the
    // terminal's native scrollback.
    //
    //     ┌─Screen────────────────────────┐
    //     │┌╌Scroll region╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌┐│
    //     │┆                             ┆│
    //     │█╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌╌┘│  ← cursor parks here
    //     │╭─Viewport────────────────────╮│
    //     ││                             ││
    //     │╰─────────────────────────────╯│
    //     └───────────────────────────────┘
    queue!(writer, SetScrollRegion(1..area.top()))?;
    // NB: use MoveTo (not Terminal::set_cursor_position) so we don't
    // overwrite `last_known_cursor_pos` — we want to restore it after.
    queue!(writer, MoveTo(0, cursor_top))?;
    for line in &lines {
        queue!(writer, Print("\r\n"))?;
        write_history_line(writer, line, wrap_width)?;
    }
    queue!(writer, ResetScrollRegion)?;
    queue!(writer, MoveTo(last_cursor_pos.x, last_cursor_pos.y))?;

    if should_update_area {
        terminal.note_history_inserted_shift(area);
    }
    Ok(())
}

/// Write a single history line: apply line-level fg/bg, then emit each
/// styled span. Caller positions the cursor first.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn write_history_line<W: Write>(writer: &mut W, line: &Line, _wrap_width: usize) -> io::Result<()> {
    // Apply line-level colors as the baseline for the row, then clear to
    // the end of the line so any leftover characters from the cell we just
    // scrolled into get wiped before we print.
    queue!(
        writer,
        SetColors(Colors::new(
            line.style
                .fg
                .map_or(CColor::Reset, IntoCrossterm::into_crossterm),
            line.style
                .bg
                .map_or(CColor::Reset, IntoCrossterm::into_crossterm),
        ))
    )?;
    queue!(writer, TerminalClear(CrosstermClearType::UntilNewLine))?;
    // Merge line-level style into each span so colors propagate to spans
    // that didn't set their own fg/bg (e.g. blockquote prefix).
    let merged: Vec<Span> = line
        .spans
        .iter()
        .map(|s| Span {
            style: s.style.patch(line.style),
            content: s.content.clone(),
        })
        .collect();
    write_spans(writer, merged.iter())
}

fn write_spans<'a, I, W>(writer: &mut W, content: I) -> io::Result<()>
where
    I: IntoIterator<Item = &'a Span<'a>>,
    W: Write,
{
    let mut fg = Color::Reset;
    let mut bg = Color::Reset;
    let mut last_modifier = Modifier::empty();
    for span in content {
        let mut modifier = Modifier::empty();
        modifier.insert(span.style.add_modifier);
        modifier.remove(span.style.sub_modifier);
        if modifier != last_modifier {
            ModifierDiff {
                from: last_modifier,
                to: modifier,
            }
            .queue(writer)?;
            last_modifier = modifier;
        }
        let next_fg = span.style.fg.unwrap_or(Color::Reset);
        let next_bg = span.style.bg.unwrap_or(Color::Reset);
        if next_fg != fg || next_bg != bg {
            queue!(
                writer,
                SetColors(Colors::new(
                    next_fg.into_crossterm(),
                    next_bg.into_crossterm()
                ))
            )?;
            fg = next_fg;
            bg = next_bg;
        }
        // Defense in depth: `block_to_lines` already strips terminal
        // controls, but this is the last stop before raw bytes reach the
        // terminal, so nothing that bypassed the block renderer gets through.
        queue!(writer, Print(sanitize_text(&span.content)))?;
    }
    queue!(
        writer,
        SetForegroundColor(CColor::Reset),
        SetBackgroundColor(CColor::Reset),
        SetAttribute(crossterm::style::Attribute::Reset),
    )
}
