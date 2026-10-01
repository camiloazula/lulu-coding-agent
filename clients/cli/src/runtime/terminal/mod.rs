//! Custom inline-viewport `Terminal` ported (slim) from Codex's
//! `custom_terminal.rs`.
//!
//! Portions of this module (and its [`paint`] and [`scroll`] submodules) are
//! adapted from the `OpenAI` Codex CLI (<https://github.com/openai/codex>),
//! Copyright `OpenAI`, licensed under the Apache License, Version 2.0. See
//! the NOTICE file at the repository root.
//!
//! The reason this exists: stock `ratatui::Terminal`
//! pins the inline viewport height at construction. We want to grow/shrink
//! the viewport per-frame so the input row can wrap to multiple lines, a
//! slash-command palette can appear above the input, and a file-picker
//! overlay can expand beyond a fixed height without leaving a permanent
//! blank gap.
//!
//! Compared to Codex's version (964 lines) we drop a number of features we
//! don't need:
//!   * `clear_scrollback`, `clear_visible_screen`,
//!     `clear_scrollback_and_visible_screen_ansi`
//!   * `visible_history_rows` tracking
//!   * OSC link width handling (we do not emit OSC links in this pipeline)
//!   * `HistoryLineWrapPolicy::PreWrap` adaptive wrap inside `insert_before`
//!     (our caller pre-wraps via `ratatui::Paragraph::wrap`, so this file
//!     just streams lines verbatim)
//!
//! What we keep:
//!   * Double-buffered diff render backed by `Buffer::diff_iter` semantics
//!   * Dynamic `set_viewport_area` that resizes both buffers in place
//!   * Cursor management (`hide_cursor`, `show_cursor`,
//!     `set_cursor_position`)
//!   * `clear()` of the current viewport with full-redraw invalidation
//!   * `insert_before(terminal, lines)` — pushes lines above the viewport
//!     into native terminal scrollback using `\x1b[r` scroll-region tricks
//!
//! Module map:
//!   * [`frame`] — per-draw widget-rendering façade
//!   * [`paint`] — cell-level diff renderer (hot path)
//!   * [`scroll`] — `insert_before` + scroll-region escapes
//!   * [`style`] — modifier-diff helper shared by `paint` + `scroll`
//!   * [`cursor`] — the cursor's shape and colour, set and restored

mod cursor;
mod frame;
mod paint;
mod prompt_marks;
mod scroll;
mod style;

use std::io::{self, Write};

use crossterm::{
    cursor::MoveTo,
    queue,
    terminal::{Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::{Backend, ClearType as RClearType},
    buffer::Buffer,
    layout::{Position, Rect, Size},
};
use scroll::{ResetScrollRegion, ScrollUp, SetScrollRegion};
use tracing::warn;

pub(crate) use frame::Frame;
pub(crate) use prompt_marks::should_repaint_prompt_mark;
pub(crate) use scroll::insert_before;

use paint::{diff_buffers, draw, DrawCommand};

/// Slim inline-viewport terminal. Owns the backend, two diff buffers, and
/// the viewport rect.
pub(crate) struct Terminal<B>
where
    B: Backend<Error = io::Error> + Write,
{
    /// The backend used to interface with the terminal.
    backend: B,
    /// Front/back diff buffers — current frame is compared against the
    /// previous frame, only changed cells are written to the backend.
    buffers: [Buffer; 2],
    /// Index of the current buffer in `buffers`.
    current: usize,
    /// Whether the cursor is currently hidden.
    hidden_cursor: bool,
    /// Whether the terminal's cursor is as the last draw left it: at
    /// `last_known_cursor_pos`, shown unless `hidden_cursor`. Whatever
    /// else writes to the terminal clears it, so the next draw sends the
    /// cursor again. While it holds, a draw that writes no cell sends
    /// nothing for the cursor: showing or moving it restarts its blink, and
    /// an idle prompt redraws about once a blink period.
    cursor_synced: bool,
    /// Area of the viewport. Resized per-frame via `set_viewport_area`.
    viewport_area: Rect,
    /// Last known screen size — used to detect resizes between draws.
    last_known_screen_size: Size,
    /// Last known cursor position — used by `insert_before` to restore the
    /// cursor after scroll-region manipulation.
    last_known_cursor_pos: Position,
    /// The inline viewport's area while the alternate screen is shown (the
    /// detail view, §9.15): where the live area goes back to.
    inline_area: Option<Rect>,
    /// What sets lulu's cursor ([`cursor::set_sequence`]); empty until
    /// [`Self::set_cursor_style`] (only on a terminal) and again once
    /// [`Self::reset_cursor_style`] gave the user's back. Sent again on every
    /// switch of screen.
    cursor_style: String,
}

/// Whether some terminal shows the alternate screen: the panic hook and the
/// signal path leave it before restoring the shell.
static ALTERNATE_SCREEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether the alternate screen may be showing (see [`ALTERNATE_SCREEN`]).
pub(crate) fn alternate_screen_shown() -> bool {
    ALTERNATE_SCREEN.load(std::sync::atomic::Ordering::Relaxed)
}

impl<B> Drop for Terminal<B>
where
    B: Backend<Error = io::Error> + Write,
{
    #[allow(clippy::print_stderr)]
    fn drop(&mut self) {
        // The shell gets its main screen back, whatever was open.
        let _ = self.leave_alternate_screen();
        // Reset the cursor style so the shell prompt isn't left with our
        // blinking accent block.
        let _ = self.reset_cursor_style();
        if self.hidden_cursor {
            let _ = self.show_cursor();
        }
    }
}

impl<B> Terminal<B>
where
    B: Backend<Error = io::Error> + Write,
{
    /// Construct a new `Terminal`. Queries the backend for screen size and
    /// the current cursor position so the inline viewport can anchor itself
    /// correctly on the first draw.
    pub(crate) fn with_options(mut backend: B) -> io::Result<Self> {
        let screen_size = backend.size()?;
        // Some PTYs don't answer CPR (`\x1b[6n`) — fall back to (0,0) and
        // log a warning rather than failing TUI startup.
        let cursor_pos = backend.get_cursor_position().unwrap_or_else(|err| {
            warn!("failed to read initial cursor position; defaulting to origin: {err}");
            Position { x: 0, y: 0 }
        });
        Ok(Self {
            backend,
            buffers: [Buffer::empty(Rect::ZERO), Buffer::empty(Rect::ZERO)],
            current: 0,
            hidden_cursor: false,
            cursor_synced: false,
            // Viewport starts empty at the current cursor row; the caller
            // is expected to call `set_viewport_area` before the first draw.
            viewport_area: Rect::new(0, cursor_pos.y, 0, 0),
            last_known_screen_size: screen_size,
            last_known_cursor_pos: cursor_pos,
            inline_area: None,
            cursor_style: String::new(),
        })
    }

    /// Show the alternate screen, the whole of it the viewport: the detail
    /// view (§9.15). The inline viewport's area is kept for
    /// [`Self::leave_alternate_screen`]; scrollback and the live area stay
    /// on the main screen, untouched. Called every frame the view is open:
    /// a screen that changed size is cleared and redrawn whole.
    pub(crate) fn show_alternate_screen(&mut self) -> io::Result<()> {
        let screen = self.backend.size()?;
        let full = Rect::new(0, 0, screen.width, screen.height);
        if self.inline_area.is_none() {
            queue!(self.backend, EnterAlternateScreen)?;
            self.backend.write_all(self.cursor_style.as_bytes())?;
            ALTERNATE_SCREEN.store(true, std::sync::atomic::Ordering::Relaxed);
            self.inline_area = Some(self.viewport_area);
        } else if self.viewport_area == full {
            return Ok(());
        }
        self.cursor_synced = false;
        queue!(self.backend, Clear(ClearType::All))?;
        <B as Write>::flush(&mut self.backend)?;
        self.current_buffer_mut().reset();
        self.previous_buffer_mut().reset();
        self.current_buffer_mut().resize(full);
        self.previous_buffer_mut().resize(full);
        self.viewport_area = full;
        self.last_known_screen_size = screen;
        self.last_known_cursor_pos = Position { x: 0, y: 0 };
        Ok(())
    }

    /// Back to the main screen and the inline viewport where it was (on a
    /// screen that shrank meanwhile, as low as still fits). Its rows are
    /// cleared and the next frame repaints them whole. Nothing when the
    /// alternate screen is not shown.
    pub(crate) fn leave_alternate_screen(&mut self) -> io::Result<()> {
        let Some(inline) = self.inline_area.take() else {
            return Ok(());
        };
        self.cursor_synced = false;
        queue!(self.backend, LeaveAlternateScreen)?;
        self.backend.write_all(self.cursor_style.as_bytes())?;
        <B as Write>::flush(&mut self.backend)?;
        ALTERNATE_SCREEN.store(false, std::sync::atomic::Ordering::Relaxed);
        let screen = self.backend.size()?;
        let height = inline.height.min(screen.height);
        let area = Rect::new(
            0,
            inline.y.min(screen.height.saturating_sub(height)),
            screen.width,
            height,
        );
        self.viewport_area = inline;
        self.reanchor_for_resize(area)
    }

    /// Whether the alternate screen is shown.
    pub(crate) const fn in_alternate_screen(&self) -> bool {
        self.inline_area.is_some()
    }

    /// The current viewport rectangle.
    pub(crate) fn viewport_area(&self) -> Rect {
        self.viewport_area
    }

    /// Last known cursor position. Used by [`scroll::insert_before`] to
    /// restore the cursor after scroll-region manipulation. Pub-restricted
    /// to the sibling modules — external callers have no business poking
    /// at this.
    pub(super) fn last_known_cursor_pos(&self) -> Position {
        self.last_known_cursor_pos
    }

    /// Set the viewport area. Resizes both diff buffers in place — this
    /// is the headline feature that stock ratatui doesn't expose.
    ///
    /// Three direction-specific side-effects, then a "stale state" pass
    /// that runs unconditionally on any rect change:
    ///
    ///   * **Bottom moved up** (chrome shrank from the bottom — palette
    ///     closed, picker collapsed) → clear the freed rows so the
    ///     dropdown's last frame doesn't linger as fake scrollback.
    ///   * **Top moved down without bottom moving** (chrome shrank from
    ///     the top, NOT an `insert_before` scroll) → clear the freed rows.
    ///   * **Top moved up** (chrome grew upward — dropdown opened near
    ///     the screen bottom and `resize_viewport` had to anchor the
    ///     bottom) → scroll the region above the OLD viewport up by
    ///     `delta`. Rows that fall off the top go into native scrollback
    ///     (CSI S behavior with scroll-region top at row 1); rows from
    ///     `new_top..old_top` become blank for the new chrome to draw
    ///     into. Naively clearing them would destroy the scrollback
    ///     content visible there an instant ago.
    ///
    /// Stale-state pass: any rect change wipes the new viewport rows on
    /// the wire and resets `previous_buffer`. Together these guarantee
    /// the next draw repaints every cell — necessary because (a) the
    /// diff doesn't write blank-default cells, leaving column 0 of
    /// fully-blank rows untouched, and (b) `previous_buffer` is indexed
    /// by Vec position, so a `resize` can desynchronize cells from the
    /// terminal rows they were rendered into.
    pub(crate) fn set_viewport_area(&mut self, area: Rect) {
        let old_area = self.viewport_area;
        if area == old_area {
            return;
        }
        self.cursor_synced = false;
        let old_top = old_area.top();
        let old_bottom = old_area.bottom();
        let new_top = area.top();
        let new_bottom = area.bottom();
        self.current_buffer_mut().resize(area);
        self.previous_buffer_mut().resize(area);
        self.viewport_area = area;

        if new_bottom < old_bottom && new_top >= old_top {
            let _ = self.clear_rows(new_bottom, old_bottom);
        }
        if new_top > old_top && new_bottom <= old_bottom {
            let _ = self.clear_rows(old_top, new_top);
        }
        if new_top < old_top {
            let _ = self.scroll_above_viewport_up(old_top, old_top - new_top);
        }

        let _ = self.clear_rows(new_top, new_bottom);
        self.last_known_cursor_pos = Position { x: 0, y: new_top };
        self.previous_buffer_mut().reset();
    }

    /// Scroll the region `[0, region_bottom)` up by `delta` rows. Used
    /// when the inline viewport grows upward: the chrome is about to
    /// claim the bottom `delta` rows of that region, so we scroll the
    /// content up first — the top `delta` rows fall into the terminal's
    /// native scrollback (preserved), and the bottom `delta` rows become
    /// blank (ready for chrome to draw into).
    fn scroll_above_viewport_up(&mut self, region_bottom: u16, delta: u16) -> io::Result<()> {
        if delta == 0 || region_bottom == 0 {
            return Ok(());
        }
        self.cursor_synced = false;
        // SetScrollRegion uses 1-based inclusive top..exclusive bottom
        // (matches our `insert_before` usage). Region top at 1 is what
        // makes content scroll into native scrollback rather than
        // disappear.
        queue!(self.backend, SetScrollRegion(1..region_bottom))?;
        queue!(self.backend, ScrollUp(delta))?;
        queue!(self.backend, ResetScrollRegion)?;
        <B as Write>::flush(&mut self.backend)?;
        Ok(())
    }

    /// Move the cursor to (0, y) for each row in [`start`, `end`) and clear
    /// the line. Used by `set_viewport_area` on shrink to wipe abandoned
    /// rows.
    fn clear_rows(&mut self, start: u16, end: u16) -> io::Result<()> {
        if start < end {
            self.cursor_synced = false;
        }
        for y in start..end {
            queue!(self.backend, MoveTo(0, y), Clear(ClearType::CurrentLine))?;
        }
        // Disambiguate from ratatui's `Backend::flush` — we want the
        // underlying writer flush.
        <B as Write>::flush(&mut self.backend)?;
        Ok(())
    }

    /// Get a `Frame` to render this draw call into.
    pub(crate) fn get_frame(&mut self) -> Frame<'_> {
        Frame {
            cursor_position: None,
            viewport_area: self.viewport_area,
            buffer: self.current_buffer_mut(),
        }
    }

    fn current_buffer(&self) -> &Buffer {
        &self.buffers[self.current]
    }
    fn current_buffer_mut(&mut self) -> &mut Buffer {
        &mut self.buffers[self.current]
    }
    fn previous_buffer(&self) -> &Buffer {
        &self.buffers[1 - self.current]
    }
    fn previous_buffer_mut(&mut self) -> &mut Buffer {
        &mut self.buffers[1 - self.current]
    }

    /// Immutable backend access — needed by `insert_before` to query the
    /// screen size before manipulating scroll regions.
    pub(crate) fn backend(&self) -> &B {
        &self.backend
    }
    /// Mutable backend access — needed by `insert_before` to write
    /// scroll-region escapes directly through the backend writer. What is
    /// written through it moves the cursor: the next draw sends it again.
    pub(crate) fn backend_mut(&mut self) -> &mut B {
        self.cursor_synced = false;
        &mut self.backend
    }

    /// Query backend screen size.
    pub(crate) fn size(&self) -> io::Result<Size> {
        self.backend.size()
    }

    /// If the backend size has changed since the last draw, update the
    /// `last_known_screen_size` so the next `set_viewport_area` can clamp
    /// to the new screen height. (We don't auto-resize the viewport itself
    /// — callers compute the desired viewport rect each frame.)
    pub(crate) fn autoresize(&mut self) -> io::Result<()> {
        let screen_size = self.size()?;
        if screen_size != self.last_known_screen_size {
            self.last_known_screen_size = screen_size;
        }
        Ok(())
    }

    /// Cached screen size from the last `autoresize` call. Cheaper than
    /// re-querying the backend and lets the run loop detect terminal
    /// resizes between draws without an extra syscall.
    pub(crate) fn last_known_screen_size(&self) -> Size {
        self.last_known_screen_size
    }

    /// Re-anchor the viewport after a terminal-screen resize.
    ///
    /// Different from [`Self::set_viewport_area`]: that method assumes the SCREEN
    /// is stable and only the viewport rect is changing (palette opens,
    /// `insert_before` shifts, etc.). When the terminal itself resizes the
    /// old viewport position may end up entirely outside the new viewport
    /// rect with stale chrome glyphs left behind, AND the new viewport rows
    /// may hold terminal-rewrapped scrollback content rather than blanks —
    /// neither of which `set_viewport_area`'s conditional cleanup catches.
    ///
    /// Strategy: clear from the higher of the two viewport tops down to
    /// the FRESH screen bottom (queried right now, not the cached
    /// `last_known_screen_size` which is stale until the next `draw`
    /// runs `autoresize`), wiping any old chrome ghosts at narrower /
    /// shorter previous geometries plus any rewrapped content that
    /// landed in the new viewport rect. Anything above stays visible
    /// (terminal-rewrapped scrollback). Reset the previous buffer so the
    /// next draw repaints every cell.
    pub(crate) fn reanchor_for_resize(&mut self, area: Rect) -> io::Result<()> {
        // The screen changed under the cursor: the next draw places it.
        self.cursor_synced = false;
        let old_top = self.viewport_area.top();
        let new_top = area.top();
        // Use the FRESH screen size. The cached one is only refreshed by
        // `draw → autoresize`, so during a continuous drag-resize it
        // lags one frame behind — `clear_rows` would stop short of the
        // actual screen bottom and leave a band of ghost chrome at the
        // newly-grown rows.
        let screen = self.size()?;
        self.last_known_screen_size = screen;
        let clear_from = old_top.min(new_top);
        if clear_from < screen.height {
            self.clear_rows(clear_from, screen.height)?;
        }
        self.current_buffer_mut().resize(area);
        self.previous_buffer_mut().resize(area);
        self.previous_buffer_mut().reset();
        self.viewport_area = area;
        self.last_known_cursor_pos = Position {
            x: 0,
            y: area.top(),
        };
        Ok(())
    }

    /// Draw a single frame: autoresize → run callback → diff → flush → swap.
    pub(crate) fn draw<F>(&mut self, render_callback: F) -> io::Result<()>
    where
        F: FnOnce(&mut Frame),
    {
        self.autoresize()?;

        let mut frame = self.get_frame();
        render_callback(&mut frame);
        let cursor_position = frame.cursor_position;

        // Write diff to the backend.
        let wrote = self.flush()?;
        self.place_cursor(cursor_position, wrote)?;

        self.swap_buffers();
        Backend::flush(&mut self.backend)?;
        Ok(())
    }

    /// Diff the previous buffer against the current and write changes;
    /// whether anything was written (and so the terminal's cursor moved).
    pub(crate) fn flush(&mut self) -> io::Result<bool> {
        let updates = diff_buffers(self.previous_buffer(), self.current_buffer());
        if updates.is_empty() {
            // Not even the closing style reset: an idle frame writes nothing.
            return Ok(false);
        }
        // Track the last put position so external operations (insert_before)
        // can restore the cursor sensibly.
        if let Some(&DrawCommand::Put { x, y, .. }) = updates.iter().rfind(|c| c.is_put()) {
            self.last_known_cursor_pos = Position { x, y };
        }
        draw(&mut self.backend, updates.into_iter())?;
        Ok(true)
    }

    /// Show the cursor at `position`, or hide it, sending only what the
    /// terminal does not have yet: a terminal restarts the cursor's blink
    /// each time it is shown or moved, so an idle redraw that sent it every
    /// frame would hold it solid. Sent again when the frame `wrote` cells
    /// (writing moves the terminal's cursor), when the position or the
    /// visibility changes, or after anything else wrote to the terminal.
    fn place_cursor(&mut self, position: Option<Position>, wrote: bool) -> io::Result<()> {
        let synced = self.cursor_synced;
        match position {
            None if synced && self.hidden_cursor => {}
            None => self.hide_cursor()?,
            Some(position)
                if synced
                    && !wrote
                    && !self.hidden_cursor
                    && position == self.last_known_cursor_pos => {}
            Some(position) => {
                self.show_cursor()?;
                self.set_cursor_position(position)?;
            }
        }
        self.cursor_synced = true;
        Ok(())
    }

    /// Clear the inactive buffer and swap front/back.
    pub(crate) fn swap_buffers(&mut self) {
        self.previous_buffer_mut().reset();
        self.current = 1 - self.current;
    }

    // ─── Cursor management ────────────────────────────────────────────────

    pub(crate) fn hide_cursor(&mut self) -> io::Result<()> {
        self.backend.hide_cursor()?;
        self.hidden_cursor = true;
        Ok(())
    }

    pub(crate) fn show_cursor(&mut self) -> io::Result<()> {
        self.backend.show_cursor()?;
        self.hidden_cursor = false;
        Ok(())
    }

    /// Draw with lulu's cursor ([`cursor::set_sequence`]): sent now, and
    /// again on every switch of screen, as some terminals keep a cursor
    /// per screen.
    pub(crate) fn set_cursor_style(&mut self, sequence: String) -> io::Result<()> {
        self.cursor_synced = false;
        self.cursor_style = sequence;
        self.backend.write_all(self.cursor_style.as_bytes())?;
        <B as Write>::flush(&mut self.backend)
    }

    /// The user's cursor shape and colour back ([`cursor::restore_sequence`]),
    /// once, and only when lulu set its own: a pipe keeps what it had, and a
    /// quit (`teardown`) and the `Drop` after it send it one time between them.
    pub(crate) fn reset_cursor_style(&mut self) -> io::Result<()> {
        if self.cursor_style.is_empty() {
            return Ok(());
        }
        self.cursor_synced = false;
        self.backend
            .write_all(cursor::restore_sequence().as_bytes())?;
        <B as Write>::flush(&mut self.backend)?;
        // Given back: a later `Drop` sends nothing. A failed write leaves it
        // owed, so `Drop` tries again.
        self.cursor_style.clear();
        Ok(())
    }

    pub(crate) fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
        let position = position.into();
        self.backend.set_cursor_position(position)?;
        self.last_known_cursor_pos = position;
        Ok(())
    }

    /// Clear the viewport region and force a full redraw on the next frame.
    pub(crate) fn clear(&mut self) -> io::Result<()> {
        if self.viewport_area.is_empty() {
            return Ok(());
        }
        self.cursor_synced = false;
        self.backend
            .set_cursor_position(self.viewport_area.as_position())?;
        self.backend.clear_region(RClearType::AfterCursor)?;
        // Reset back buffer so the next diff repaints everything.
        self.previous_buffer_mut().reset();
        Ok(())
    }

    /// Wipe the entire terminal screen, drop both diff buffers, and
    /// re-anchor the inline viewport to row 0, for `ctrl+l` (§6.1). Without this, a previous
    /// bottom-anchored chrome would leave the input stranded mid-screen
    /// with stale rows bleeding through above — diff-based rendering only
    /// refreshes cells inside the viewport rect, so anything that lived
    /// above stays put.
    pub(crate) fn clear_and_anchor_top(&mut self) -> io::Result<()> {
        // What is cleared is the conversation's screen, never the detail
        // view's (a queued `/clear` can run while it is open).
        self.leave_alternate_screen()?;
        self.cursor_synced = false;
        queue!(self.backend, Clear(ClearType::All), MoveTo(0, 0))?;
        <B as Write>::flush(&mut self.backend)?;
        let screen = self.backend.size()?;
        self.anchor_top_to(screen);
        Ok(())
    }

    /// Shared tail of the screen-clearing anchors: reset both diff buffers from
    /// scratch (we can't trust either copy after wiping the screen), resize
    /// them to a fresh top-anchored viewport at `screen`, and re-point the
    /// viewport / cursor / cached screen size. The caller emits its own
    /// distinct escape sequence (ED2, or ED3+ED2) and flushes *before*
    /// calling this — `screen` is the size queried after that flush.
    fn anchor_top_to(&mut self, screen: Size) {
        let h = self.viewport_area.height.max(1).min(screen.height.max(1));
        let new_area = Rect::new(0, 0, screen.width, h);
        self.current_buffer_mut().reset();
        self.previous_buffer_mut().reset();
        self.current_buffer_mut().resize(new_area);
        self.previous_buffer_mut().resize(new_area);
        self.viewport_area = new_area;
        self.last_known_cursor_pos = Position { x: 0, y: 0 };
        self.last_known_screen_size = screen;
    }

    /// Purge terminal scrollback AND wipe the visible screen, then
    /// anchor the inline viewport to row 0. Used by the transcript
    /// reflow path: after this returns, the caller re-emits every
    /// retained block via `insert_before` so the terminal's native
    /// scrollback is rebuilt from the source-of-truth blocks at the
    /// current width.
    ///
    /// Without the scrollback purge (ED3 = `CSI 3J`), the user could
    /// scroll up and find the pre-reflow wrapping sitting above the
    /// freshly-emitted version — every reflow would double the visible
    /// transcript. The cost is that anything the user had in their
    /// terminal before launching lulu also disappears, but inline mode
    /// already isn't promising scrollback preservation across us.
    pub(crate) fn clear_scrollback_and_anchor_top(&mut self) -> io::Result<()> {
        // ED3 + ED2 + cursor home — match the `clear`(1) sequence so
        // terminals that are picky about order (Terminal.app, some
        // serial consoles) behave consistently. ED3 is xterm's CSI 3J
        // for "erase saved lines"; crossterm exposes this as Purge. The
        // scrollback rebuilt is the main screen's, never the detail view's.
        self.leave_alternate_screen()?;
        self.cursor_synced = false;
        queue!(
            self.backend,
            MoveTo(0, 0),
            Clear(ClearType::Purge),
            Clear(ClearType::All),
            MoveTo(0, 0),
        )?;
        <B as Write>::flush(&mut self.backend)?;
        let screen = self.backend.size()?;
        self.anchor_top_to(screen);
        Ok(())
    }

    /// Used by [`scroll::insert_before`] to update viewport.y when
    /// scrolling shifted us. Sibling-restricted: not part of the public
    /// surface.
    pub(super) fn note_history_inserted_shift(&mut self, new_area: Rect) {
        self.set_viewport_area(new_area);
    }
}

mod lifecycle;

pub(crate) use lifecycle::{
    install_panic_hook, setup, teardown, teardown_after_signal, TerminationSignal,
    TerminationSignals,
};

// ─── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
pub(crate) mod tests;
