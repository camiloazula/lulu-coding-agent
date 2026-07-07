use std::io::{self, Stdout};

use anyhow::Result;
use crossterm::{
    event::{
        DisableBracketedPaste, EnableBracketedPaste, KeyboardEnhancementFlags,
        PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
    },
    execute,
    style::Print,
    terminal::{disable_raw_mode, enable_raw_mode, supports_keyboard_enhancement},
};
use ratatui::{backend::CrosstermBackend, layout::Rect};

use super::shell_mark::finish_terminal_app_shell_command_mark;
use super::Terminal;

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
