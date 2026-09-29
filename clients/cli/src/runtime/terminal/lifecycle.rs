use std::io::{self, Stdout};

use agent::config::UiSettings;
use anyhow::Result;
use crossterm::{
    event::{
        DisableBracketedPaste, EnableBracketedPaste, KeyboardEnhancementFlags,
        PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute,
    style::Print,
    terminal::{
        disable_raw_mode, enable_raw_mode, supports_keyboard_enhancement, LeaveAlternateScreen,
    },
};
use ratatui::{backend::CrosstermBackend, layout::Rect};

use super::Terminal;
use crate::theme;

// ─── Setup / teardown ──────────────────────────────────────────────────────

pub(crate) fn setup(stdout: Stdout, ui: &UiSettings) -> Result<Terminal<CrosstermBackend<Stdout>>> {
    enable_raw_mode()?;
    let result = (|| {
        // Pick the theme before anything is drawn. The background query
        // needs raw mode, and must run before the keyboard probe below so
        // crossterm's reader never sees its reply.
        theme::install(theme::detect(
            ui,
            theme::Terminal::from_env(),
            theme::ask_background,
        ));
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
        let backend = CrosstermBackend::new(stdout);
        let mut terminal = Terminal::with_options(backend)?;
        // Position the initial viewport right after the cursor. Terminal::
        // with_options has already queried the cursor position and
        // stored it as viewport.y (with height 0). We use that as our anchor
        // when it fits; otherwise (the terminal had prior content and the
        // cursor sits near the bottom) we fall back to the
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
    })();
    if result.is_err() {
        restore_terminal();
    }
    result
}

pub(crate) fn teardown(terminal: &mut Terminal<CrosstermBackend<Stdout>>) -> Result<()> {
    // Quitting from the detail view: the main screen first, so what is
    // cleared below is the live area, not the view.
    let _ = terminal.leave_alternate_screen();
    // Undo everything we set up — keyboard flags and bracketed paste —
    // so the user's shell doesn't inherit them after lulu exits.
    let _ = execute!(io::stdout(), DisableBracketedPaste);
    let _ = execute!(io::stdout(), PopKeyboardEnhancementFlags);
    // Restore raw mode before any viewport I/O. A blocked/failed clear must
    // never leave the shell unusable.
    let raw_mode_result = disable_raw_mode();
    let clear_result = terminal.clear();
    let _ = execute!(io::stdout(), Print("\r\n"));
    raw_mode_result?;
    clear_result?;
    Ok(())
}

/// Minimal signal-path restoration. Do not clear/redraw the viewport: the
/// process is exiting and potentially-blocking cosmetic I/O should not delay
/// signal handling. Terminal's own Drop still restores cursor visibility/style.
pub(crate) fn teardown_after_signal() -> Result<()> {
    leave_alternate_screen();
    let _ = execute!(io::stdout(), DisableBracketedPaste);
    let _ = execute!(io::stdout(), PopKeyboardEnhancementFlags);
    disable_raw_mode()?;
    let _ = execute!(io::stdout(), Print("\r\n"));
    Ok(())
}

/// Best-effort terminal restore that needs no `Terminal` handle — safe to
/// call from a panic hook. Mirrors [`teardown`]'s crossterm-level undo
/// (bracketed paste, keyboard flags, raw mode) so a panic mid-TUI doesn't
/// leave the user's shell in raw mode with paste/keyboard flags stuck on.
fn restore_terminal() {
    leave_alternate_screen();
    let _ = execute!(io::stdout(), DisableBracketedPaste);
    let _ = execute!(io::stdout(), PopKeyboardEnhancementFlags);
    let _ = disable_raw_mode();
    let _ = execute!(io::stdout(), Print("\r\n"));
}

/// Back to the main screen when the detail view had the alternate one: only
/// then, as leaving a screen that was never entered moves some terminals'
/// cursor.
fn leave_alternate_screen() {
    if super::alternate_screen_shown() {
        let _ = execute!(io::stdout(), LeaveAlternateScreen);
    }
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

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum TerminationSignal {
    Hangup,
    Interrupt,
    Terminate,
}

impl TerminationSignal {
    pub(crate) const fn exit_code(self) -> u8 {
        match self {
            Self::Hangup => 129,
            Self::Interrupt => 130,
            Self::Terminate => 143,
        }
    }
}

/// Reusable terminating-signal receiver.
///
/// `teardown` and the panic hook cover a clean exit and an unwinding panic,
/// while this receiver lets the caller route SIGTERM, SIGHUP, and SIGINT
/// through that same clean-exit path. The streams are registered by
/// [`TerminationSignals::install`] before startup begins, and remain installed
/// after the first event so a repeated signal can escalate a stalled graceful
/// shutdown.
/// `kill -9` (SIGKILL) cannot be caught by any process.
#[cfg(unix)]
pub(crate) struct TerminationSignals {
    terminate: Option<tokio::signal::unix::Signal>,
    hangup: Option<tokio::signal::unix::Signal>,
    interrupt: Option<tokio::signal::unix::Signal>,
}

#[cfg(unix)]
impl TerminationSignals {
    pub(crate) fn install() -> Self {
        use tokio::signal::unix::{signal, SignalKind};

        // Failure to register one stream only removes coverage for that
        // signal; successfully registered streams remain active.
        Self {
            terminate: signal(SignalKind::terminate()).ok(),
            hangup: signal(SignalKind::hangup()).ok(),
            interrupt: signal(SignalKind::interrupt()).ok(),
        }
    }

    pub(crate) async fn recv(&mut self) -> TerminationSignal {
        use tokio::signal::unix::Signal;

        async fn receive(stream: &mut Option<Signal>) {
            if let Some(stream) = stream {
                if stream.recv().await.is_some() {
                    return;
                }
            }
            std::future::pending::<()>().await;
        }

        tokio::select! {
            () = receive(&mut self.terminate) => TerminationSignal::Terminate,
            () = receive(&mut self.hangup) => TerminationSignal::Hangup,
            () = receive(&mut self.interrupt) => TerminationSignal::Interrupt,
        }
    }
}

#[cfg(not(unix))]
pub(crate) struct TerminationSignals;

#[cfg(not(unix))]
impl TerminationSignals {
    pub(crate) fn install() -> Self {
        Self
    }

    pub(crate) async fn recv(&mut self) -> TerminationSignal {
        std::future::pending().await
    }
}
