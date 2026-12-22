use std::io::{self, IsTerminal, Stdout, Write};
use std::sync::atomic::AtomicBool;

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
use ratatui::{
    backend::{Backend, CrosstermBackend},
    layout::Rect,
};

use super::{cursor, progress_bar, InlineTerminal};
use crate::theme::{self, Theme};

// ─── Setup / teardown ──────────────────────────────────────────────────────

pub(crate) fn setup(
    stdout: Stdout,
    ui: &UiSettings,
) -> Result<InlineTerminal<CrosstermBackend<Stdout>>> {
    enable_raw_mode()?;
    let result = (|| {
        // Pick the theme before anything is drawn. The background query
        // needs raw mode, and must run before the keyboard probe below so
        // crossterm's reader never sees its reply.
        theme::install(theme::detect(
            ui,
            theme::TerminalFacts::from_env(),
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
        let mut terminal = InlineTerminal::with_options(backend)?;
        start(&mut terminal, &theme::theme(), io::stdout().is_terminal())?;
        // The bar only where the terminal is known to draw it: an older iTerm2
        // reads the same sequence as a notification.
        if progress_bar::supported(io::stdout().is_terminal()) {
            terminal.enable_progress_bar();
        }
        Ok(terminal)
    })();
    if result.is_err() {
        restore_terminal();
    }
    result
}

/// The terminal as the first frame finds it: lulu's cursor (only on a
/// terminal) and the initial inline viewport.
pub(super) fn start<B>(
    terminal: &mut InlineTerminal<B>,
    theme: &Theme,
    is_terminal: bool,
) -> Result<()>
where
    B: Backend<Error = io::Error> + Write,
{
    if is_terminal {
        terminal.set_cursor_style(cursor::set_sequence(theme))?;
    }
    // Position the initial viewport right after the cursor. InlineTerminal::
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
    Ok(())
}

pub(crate) fn teardown<B>(terminal: &mut InlineTerminal<B>) -> Result<()>
where
    B: Backend<Error = io::Error> + Write,
{
    // The bar first: whatever else fails below, the shell is left no bar.
    let _ = terminal.clear_progress_bar();
    // Quitting from the detail view: the main screen first, so what is
    // cleared below is the live area, not the view.
    let _ = terminal.leave_alternate_screen();
    // Undo everything we set up so the user's shell doesn't inherit it
    // after lulu exits.
    undo_input_modes(terminal.backend_mut());
    let _ = terminal.reset_cursor_style();
    // Restore raw mode before any viewport I/O. A blocked/failed clear must
    // never leave the shell unusable.
    let raw_mode_result = disable_raw_mode();
    let clear_result = terminal.clear();
    let _ = execute!(terminal.backend_mut(), Print("\r\n"));
    raw_mode_result?;
    clear_result?;
    Ok(())
}

/// Minimal signal-path restoration. Do not clear/redraw the viewport: the
/// process is exiting and potentially-blocking cosmetic I/O should not delay
/// signal handling. `InlineTerminal`'s own `Drop` still restores cursor visibility.
pub(crate) fn teardown_after_signal() -> Result<()> {
    restore(&mut io::stdout())?;
    Ok(())
}

/// Best-effort terminal restore that needs no `InlineTerminal` handle — safe to
/// call from a panic hook. Mirrors [`teardown`]'s crossterm-level undo
/// so a panic mid-TUI doesn't leave the user's shell in raw mode with
/// paste/keyboard flags stuck on or lulu's cursor in place of theirs.
fn restore_terminal() {
    let _ = restore(&mut io::stdout());
}

/// The handle-free restore the signal path and the panic hook share: the
/// progress bar taken down (when one may be showing), the main screen back
/// (only when the detail view had the alternate one, as leaving a screen that
/// was never entered moves some terminals' cursor), the modes undone, raw mode
/// off.
pub(super) fn restore(out: &mut impl Write) -> io::Result<()> {
    restore_from(out, super::alternate_screen_shown(), &super::PROGRESS_SHOWN)
}

/// [`restore`] for the given screen and the bar's flag, which it takes: a test
/// passes its own instead of racing the process statics.
pub(super) fn restore_from(
    out: &mut impl Write,
    alternate_screen: bool,
    progress_shown: &AtomicBool,
) -> io::Result<()> {
    if super::take_progress_bar_shown(progress_shown) {
        let _ = execute!(out, Print(progress_bar::sequence(agent::turn::Signal::Off)));
    }
    if alternate_screen {
        let _ = execute!(out, LeaveAlternateScreen);
    }
    undo_input_modes(out);
    // No `InlineTerminal` here (a signal, a panic): give the cursor back
    // whatever was sent, as this path may run without `teardown`.
    let _ = execute!(out, Print(cursor::restore_sequence()));
    let raw_mode_result = disable_raw_mode();
    let _ = execute!(out, Print("\r\n"));
    raw_mode_result
}

/// Undo the input modes [`setup`] turned on, on every way out: bracketed
/// paste and the keyboard flags. Each step on its own, so one that fails
/// never skips the rest. The cursor is given back by each caller.
fn undo_input_modes(out: &mut impl Write) {
    let _ = execute!(out, DisableBracketedPaste);
    let _ = execute!(out, PopKeyboardEnhancementFlags);
}

/// Install a panic hook that restores the terminal before running the
/// previous hook. Without this, a panic anywhere under the TUI unwinds
/// with raw mode still enabled and the keyboard-enhancement/paste flags
/// still pushed — the user's shell is left unusable ("bricked") and the
/// panic message itself is mangled by raw mode. Call once, before
/// [`setup`].
///
/// A panic that a `catch_unwind` handles (a key store that blows up, a tool, a
/// capability hook: [`agent::panics`]) is not that panic: the program goes on
/// and the terminal stays as it is. The hook leaves it alone, and its message
/// goes to the log, not to a screen in raw mode.
pub(crate) fn install_panic_hook() {
    std::panic::set_hook(panic_hook(restore_terminal, std::panic::take_hook()));
}

pub(super) type PanicHook = Box<dyn Fn(&std::panic::PanicHookInfo<'_>) + Sync + Send + 'static>;

/// The hook [`install_panic_hook`] sets: `restore` the terminal, then `previous`,
/// for a panic nothing catches.
pub(super) fn panic_hook(
    restore: impl Fn() + Sync + Send + 'static,
    previous: PanicHook,
) -> PanicHook {
    Box::new(move |info| {
        if agent::panics::begin_handled() {
            tracing::warn!(panic = %info, "a panic was caught and handled");
            return;
        }
        restore();
        previous(info);
    })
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
///
/// On Windows the console's events stand for them: Ctrl-C for SIGINT, the
/// window closing for SIGHUP, a logoff or a shutdown for SIGTERM.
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

#[cfg(windows)]
pub(crate) struct TerminationSignals {
    interrupt: Option<tokio::signal::windows::CtrlC>,
    close: Option<tokio::signal::windows::CtrlClose>,
    shutdown: Option<tokio::signal::windows::CtrlShutdown>,
    logoff: Option<tokio::signal::windows::CtrlLogoff>,
}

#[cfg(windows)]
impl TerminationSignals {
    pub(crate) fn install() -> Self {
        use tokio::signal::windows::{ctrl_c, ctrl_close, ctrl_logoff, ctrl_shutdown};

        // As on Unix, one that cannot be registered leaves the others.
        Self {
            interrupt: ctrl_c().ok(),
            close: ctrl_close().ok(),
            shutdown: ctrl_shutdown().ok(),
            logoff: ctrl_logoff().ok(),
        }
    }

    pub(crate) async fn recv(&mut self) -> TerminationSignal {
        use tokio::signal::windows::{CtrlC, CtrlClose, CtrlLogoff, CtrlShutdown};

        // Each console event is a type of its own, so what is awaited here is
        // its `recv`.
        async fn receive(event: Option<impl std::future::Future<Output = Option<()>>>) {
            if let Some(event) = event {
                if event.await.is_some() {
                    return;
                }
            }
            std::future::pending::<()>().await;
        }

        tokio::select! {
            () = receive(self.interrupt.as_mut().map(CtrlC::recv)) => TerminationSignal::Interrupt,
            () = receive(self.close.as_mut().map(CtrlClose::recv)) => TerminationSignal::Hangup,
            () = receive(self.shutdown.as_mut().map(CtrlShutdown::recv)) => TerminationSignal::Terminate,
            () = receive(self.logoff.as_mut().map(CtrlLogoff::recv)) => TerminationSignal::Terminate,
        }
    }
}
