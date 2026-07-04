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

mod frame;
mod paint;
mod scroll;
mod style;

use std::{
    env,
    io::{self, Stdout, Write},
};

use anyhow::Result;
use crossterm::{
    cursor::{MoveTo, SetCursorStyle},
    event::{
        DisableBracketedPaste, EnableBracketedPaste, KeyboardEnhancementFlags,
        PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute, queue,
    style::Print,
    terminal::{
        disable_raw_mode, enable_raw_mode, supports_keyboard_enhancement, Clear, ClearType,
    },
};
use ratatui::{
    backend::{Backend, ClearType as RClearType, CrosstermBackend},
    buffer::Buffer,
    layout::{Position, Rect, Size},
};
use scroll::{ResetScrollRegion, ScrollUp, SetScrollRegion};
use tracing::warn;

pub(crate) use frame::Frame;
pub(crate) use scroll::insert_before;

use paint::{diff_buffers, draw, DrawCommand};

const FINALTERM_COMMAND_FINISHED_OK: &[u8] = b"\x1b]133;D;0\x07";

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
    /// Area of the viewport. Resized per-frame via `set_viewport_area`.
    viewport_area: Rect,
    /// Last known screen size — used to detect resizes between draws.
    last_known_screen_size: Size,
    /// Last known cursor position — used by `insert_before` to restore the
    /// cursor after scroll-region manipulation.
    last_known_cursor_pos: Position,
}

impl<B> Drop for Terminal<B>
where
    B: Backend<Error = io::Error> + Write,
{
    #[allow(clippy::print_stderr)]
    fn drop(&mut self) {
        // Reset the cursor style so the shell prompt isn't left with our
        // overridden block/bar shape.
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
            // Viewport starts empty at the current cursor row; the caller
            // is expected to call `set_viewport_area` before the first draw.
            viewport_area: Rect::new(0, cursor_pos.y, 0, 0),
            last_known_screen_size: screen_size,
            last_known_cursor_pos: cursor_pos,
        })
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
    /// scroll-region escapes directly through the backend writer.
    pub(crate) fn backend_mut(&mut self) -> &mut B {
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
    /// Different from [`set_viewport_area`]: that method assumes the SCREEN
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
        self.flush()?;

        match cursor_position {
            None => self.hide_cursor()?,
            Some(position) => {
                self.show_cursor()?;
                self.set_cursor_position(position)?;
            }
        }

        self.swap_buffers();
        Backend::flush(&mut self.backend)?;
        Ok(())
    }

    /// Diff the previous buffer against the current and write changes.
    pub(crate) fn flush(&mut self) -> io::Result<()> {
        let updates = diff_buffers(self.previous_buffer(), self.current_buffer());
        // Track the last put position so external operations (insert_before)
        // can restore the cursor sensibly.
        if let Some(&DrawCommand::Put { x, y, .. }) = updates.iter().rfind(|c| c.is_put()) {
            self.last_known_cursor_pos = Position { x, y };
        }
        draw(&mut self.backend, updates.into_iter())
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

    pub(crate) fn reset_cursor_style(&mut self) -> io::Result<()> {
        queue!(self.backend, SetCursorStyle::DefaultUserShape)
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
        self.backend
            .set_cursor_position(self.viewport_area.as_position())?;
        self.backend.clear_region(RClearType::AfterCursor)?;
        // Reset back buffer so the next diff repaints everything.
        self.previous_buffer_mut().reset();
        Ok(())
    }

    /// Wipe the entire terminal screen, drop both diff buffers, and
    /// re-anchor the inline viewport to row 0. Triggered by Ctrl+L (or
    /// Cmd+K when the terminal forwards it). Without this, a previous
    /// bottom-anchored chrome would leave the input stranded mid-screen
    /// with stale rows bleeding through above — diff-based rendering only
    /// refreshes cells inside the viewport rect, so anything that lived
    /// above stays put.
    pub(crate) fn clear_and_anchor_top(&mut self) -> io::Result<()> {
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
        // for "erase saved lines"; crossterm exposes this as Purge.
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

// ─── Setup / teardown ──────────────────────────────────────────────────────

pub(crate) fn setup(mut stdout: Stdout) -> Result<Terminal<CrosstermBackend<Stdout>>> {
    enable_raw_mode()?;
    // Push the Kitty keyboard enhancement flags so Shift+Enter, Ctrl+Enter,
    // Alt+Backspace, etc. arrive with their full modifier set. Without
    // these, many terminals collapse Shift+Enter to a plain Enter byte
    // and the multi-line keybind silently breaks. The `supports_*` probe
    // returns Ok(false) on terminals that don't speak the protocol —
    // we no-op there and our binding still works for the ones that do
    // (Ghostty, kitty, WezTerm, Alacritty with kitty proto, modern iTerm).
    if supports_keyboard_enhancement().unwrap_or(false) {
        // REPORT_ALTERNATE_KEYS is critical alongside REPORT_ALL_KEYS:
        // without it, Shift+a arrives as KeyCode::Char('a') + SHIFT
        // modifier (no shifted codepoint), and crossterm's parser
        // doesn't apply the shift — the input handler ends up inserting
        // lowercase. With REPORT_ALTERNATE_KEYS, the terminal sends the
        // shifted codepoint after a `:` in the CSI sequence, and
        // crossterm resolves it to KeyCode::Char('A') as expected.
        let _ = execute!(
            io::stdout(),
            PushKeyboardEnhancementFlags(
                KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
                    | KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
                    | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS,
            ),
        );
    }
    // Bracketed paste: tell the terminal to wrap pasted content in
    // ESC[200~ … ESC[201~ so we receive it as a single `Event::Paste`
    // string instead of character-by-character keystrokes. This is what
    // tells macOS / iTerm / Ghostty that we handle paste ourselves, so
    // the "Pasting this text to the terminal may be dangerous" modal
    // also stops firing for multi-line pastes.
    let _ = execute!(io::stdout(), EnableBracketedPaste);
    let _ = finish_terminal_app_shell_command_mark(&mut stdout);
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::with_options(backend)?;
    // Position the initial viewport right after the banner. Terminal::
    // with_options has already queried the post-banner cursor position and
    // stored it as viewport.y (with height 0). We use that as our anchor
    // when it fits; otherwise (the terminal had prior content and the
    // banner scrolled the cursor near the bottom) we fall back to the
    // bottom of the screen.
    let screen = terminal.size()?;
    let initial_h: u16 = 5_u16.min(screen.height).max(1);
    let cursor_y = terminal.viewport_area().y;
    let y = if cursor_y.saturating_add(initial_h) <= screen.height {
        cursor_y
    } else {
        screen.height.saturating_sub(initial_h)
    };
    terminal.set_viewport_area(Rect::new(0, y, screen.width, initial_h));
    Ok(terminal)
}

fn finish_terminal_app_shell_command_mark<W: Write>(writer: &mut W) -> io::Result<()> {
    let term_program = env::var("TERM_PROGRAM").ok();
    write_shell_command_finished_for_terminal_app(writer, term_program.as_deref())
}

fn write_shell_command_finished_for_terminal_app<W: Write>(
    writer: &mut W,
    term_program: Option<&str>,
) -> io::Result<()> {
    if term_program != Some("Apple_Terminal") {
        return Ok(());
    }

    // Terminal.app shows bracket-like margin marks for the active OSC 133
    // command range. LULU deliberately draws on the normal screen, so close
    // that semantic range before the inline TUI owns the display.
    writer.write_all(FINALTERM_COMMAND_FINISHED_OK)?;
    writer.flush()
}

pub(crate) fn teardown(terminal: &mut Terminal<CrosstermBackend<Stdout>>) -> Result<()> {
    // Undo everything we set up — keyboard flags and bracketed paste —
    // so the user's shell doesn't inherit them after lulu exits.
    let _ = execute!(io::stdout(), DisableBracketedPaste);
    let _ = execute!(io::stdout(), PopKeyboardEnhancementFlags);
    terminal.clear()?;
    disable_raw_mode()?;
    let _ = execute!(io::stdout(), Print("\r\n"));
    Ok(())
}

/// Best-effort terminal restore that needs no `Terminal` handle — safe to
/// call from a panic hook. Mirrors [`teardown`]'s crossterm-level undo
/// (bracketed paste, keyboard flags, raw mode) so a panic mid-TUI doesn't
/// leave the user's shell in raw mode with paste/keyboard flags stuck on.
fn restore_terminal() {
    let _ = execute!(io::stdout(), DisableBracketedPaste);
    let _ = execute!(io::stdout(), PopKeyboardEnhancementFlags);
    let _ = disable_raw_mode();
    let _ = execute!(io::stdout(), Print("\r\n"));
}

/// Install a panic hook that restores the terminal before running the
/// previous hook. Without this, a panic anywhere under the TUI unwinds
/// with raw mode still enabled and the keyboard-enhancement/paste flags
/// still pushed — the user's shell is left unusable ("bricked") and the
/// panic message itself is mangled by raw mode (C7). Call once, before
/// [`setup`].
pub(crate) fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore_terminal();
        previous(info);
    }));
}

/// Restore the terminal when the process is *signalled* to quit, then exit.
///
/// `teardown` and the panic hook cover a clean exit and an unwinding panic,
/// but a terminating signal (SIGTERM from `kill`, SIGHUP from a closing pane,
/// SIGINT) kills the process without running either — leaving the shell in raw
/// mode with the Kitty keyboard-enhancement flags stuck on, so every keypress
/// comes back as a `CSI … u` escape sequence ("bricked" keyboard). We listen
/// on the tokio runtime: the handler body runs in normal task context (not the
/// async-signal-unsafe handler itself), so the crossterm restore writes are
/// safe. `kill -9` (SIGKILL) cannot be caught by any process and is the one
/// case this can't cover. Call once, from within the runtime, before [`setup`].
#[cfg(unix)]
pub(crate) fn install_signal_restore() {
    use tokio::signal::unix::{signal, SignalKind};

    for kind in [
        SignalKind::terminate(),
        SignalKind::hangup(),
        SignalKind::interrupt(),
    ] {
        tokio::spawn(async move {
            // A failure to register just means we don't cover that signal —
            // the clean-exit and panic paths still restore in their cases.
            if let Ok(mut stream) = signal(kind) {
                if stream.recv().await.is_some() {
                    restore_terminal();
                    // We must terminate here so the process dies as the signal
                    // intended; returning would just drop this task and leave
                    // lulu running. 130 ≈ 128 + SIGINT, a conventional
                    // signal-termination code shells report sensibly.
                    #[allow(clippy::exit)]
                    std::process::exit(130);
                }
            }
        });
    }
}

#[cfg(not(unix))]
pub(crate) fn install_signal_restore() {}

// ─── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::backend::WindowSize;
    use ratatui::buffer::Cell;
    use ratatui::text::Line;

    struct CaptureBackend {
        output: Vec<u8>,
        size: Size,
        cursor: Position,
    }

    impl CaptureBackend {
        fn new(width: u16, height: u16) -> Self {
            Self {
                output: Vec::new(),
                size: Size { width, height },
                cursor: Position { x: 0, y: 0 },
            }
        }
    }

    impl Write for CaptureBackend {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            self.output.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl Backend for CaptureBackend {
        type Error = io::Error;
        fn draw<'a, I>(&mut self, _content: I) -> io::Result<()>
        where
            I: Iterator<Item = (u16, u16, &'a Cell)>,
        {
            Ok(())
        }
        fn append_lines(&mut self, _line_count: u16) -> io::Result<()> {
            Ok(())
        }
        fn hide_cursor(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn show_cursor(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn get_cursor_position(&mut self) -> io::Result<Position> {
            Ok(self.cursor)
        }
        fn set_cursor_position<P: Into<Position>>(&mut self, position: P) -> io::Result<()> {
            self.cursor = position.into();
            Ok(())
        }
        fn clear(&mut self) -> io::Result<()> {
            Ok(())
        }
        fn clear_region(&mut self, _clear_type: RClearType) -> io::Result<()> {
            Ok(())
        }
        fn size(&self) -> io::Result<Size> {
            Ok(self.size)
        }
        fn window_size(&mut self) -> io::Result<WindowSize> {
            Ok(WindowSize {
                columns_rows: self.size,
                pixels: self.size,
            })
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    #[test]
    fn set_viewport_area_resizes_both_buffers() {
        let mut term = Terminal::with_options(CaptureBackend::new(20, 10)).unwrap();
        term.set_viewport_area(Rect::new(0, 5, 20, 5));
        assert_eq!(term.viewport_area(), Rect::new(0, 5, 20, 5));
        assert_eq!(term.current_buffer().area, Rect::new(0, 5, 20, 5));
        assert_eq!(term.previous_buffer().area, Rect::new(0, 5, 20, 5));

        // Grow it.
        term.set_viewport_area(Rect::new(0, 3, 20, 7));
        assert_eq!(term.viewport_area(), Rect::new(0, 3, 20, 7));
        assert_eq!(term.current_buffer().area, Rect::new(0, 3, 20, 7));
        assert_eq!(term.previous_buffer().area, Rect::new(0, 3, 20, 7));
    }

    #[test]
    fn insert_before_shifts_viewport_when_not_at_bottom() {
        let mut term = Terminal::with_options(CaptureBackend::new(20, 10)).unwrap();
        // Viewport in the middle of the screen.
        term.set_viewport_area(Rect::new(0, 4, 20, 3));
        let lines = vec![Line::from("one"), Line::from("two")];
        insert_before(&mut term, lines).unwrap();
        // Viewport.y should have shifted down by 2.
        assert_eq!(term.viewport_area().y, 6);
        assert_eq!(term.viewport_area().height, 3);
    }

    #[test]
    fn insert_before_emits_every_row_when_content_exceeds_screen() {
        // M8: the resize rebuild (`reflow_now` → `emit_wrapped` →
        // `insert_before`) must push EVERY retained row into scrollback even
        // when the transcript is taller than the screen. A short screen with
        // the viewport anchored at the top is the exact geometry
        // `clear_scrollback_and_anchor_top` leaves behind before a reflow;
        // the rows that don't fit on screen must scroll into native
        // scrollback rather than being dropped on the floor (the ED3 purge
        // already wiped the old copy, so a dropped row is gone for good).
        let mut term = Terminal::with_options(CaptureBackend::new(20, 6)).unwrap();
        term.set_viewport_area(Rect::new(0, 0, 20, 2));
        let lines: Vec<Line<'static>> = (0..10).map(|i| Line::from(format!("L{i:02}"))).collect();
        insert_before(&mut term, lines).unwrap();

        let written = String::from_utf8_lossy(&term.backend().output);
        for i in 0..10 {
            assert!(
                written.contains(&format!("L{i:02}")),
                "row L{i:02} was dropped from the scrollback emit (only {} bytes written)",
                term.backend().output.len()
            );
        }
    }

    #[test]
    fn terminal_app_mark_finish_is_apple_terminal_only() {
        let mut apple_terminal = Vec::new();
        write_shell_command_finished_for_terminal_app(&mut apple_terminal, Some("Apple_Terminal"))
            .unwrap();
        assert_eq!(apple_terminal, FINALTERM_COMMAND_FINISHED_OK);

        let mut ghostty = Vec::new();
        write_shell_command_finished_for_terminal_app(&mut ghostty, Some("ghostty")).unwrap();
        assert!(ghostty.is_empty());

        let mut unknown = Vec::new();
        write_shell_command_finished_for_terminal_app(&mut unknown, None).unwrap();
        assert!(unknown.is_empty());
    }
}
