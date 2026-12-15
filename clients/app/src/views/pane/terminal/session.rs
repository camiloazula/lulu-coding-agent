//! A shell running in a pseudo-terminal (`app.md` §14, The Terminal tab): the emulator's
//! state, the PTY and the thread that moves bytes between them, which are
//! Alacritty's (`alacritty_terminal`: a Unix pty, Windows' `ConPTY`). What the
//! thread has to tell the window crosses in a [`bridge::channel`]; the window
//! reads the grid itself, under the emulator's lock, when it paints.

use std::io;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread::JoinHandle;

use alacritty_terminal::event::{Event, EventListener, WindowSize};
use alacritty_terminal::event_loop::{EventLoop, EventLoopSender, Msg, State};
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::tty;
use alacritty_terminal::vte::ansi::Processor;
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle};

use super::grid::GridSize;
use crate::bridge::{channel, Receiver, Sender};

/// What the emulator's thread lets the window know: its events, as they are.
#[derive(Clone)]
pub(super) struct Events(Sender<Event>);

impl EventListener for Events {
    fn send_event(&self, event: Event) {
        let _ = self.0.send(event);
    }
}

/// One shell: the emulator, the way to write to it and the thread that runs
/// it. Dropping it ends the shell.
pub(super) struct TerminalShell {
    pub(super) term: Arc<FairMutex<Term<Events>>>,
    /// The shell's side. None for a session that is only fed bytes
    /// ([`TerminalShell::fed`]), which has no shell to end or to write to.
    process: Option<Process>,
}

/// The pty's side of a [`TerminalShell`].
struct Process {
    writer: EventLoopSender,
    /// The thread that moves bytes. It is kept (and never joined) to tell
    /// whether it is still there: it can end on an error without having said
    /// that the shell is gone.
    thread: JoinHandle<(EventLoop<tty::Pty, Events>, State)>,
}

/// Where a session starts and how big its grid is to begin with.
pub(super) struct Start {
    /// The folder the shell starts in.
    pub(super) folder: PathBuf,
    pub(super) size: GridSize,
    /// The pixels of a cell, which a program that asks is told.
    pub(super) cell: (u16, u16),
}

/// The window the PTY is told about: the grid and its cells.
fn window_size(size: GridSize, cell: (u16, u16)) -> WindowSize {
    WindowSize {
        num_lines: u16::try_from(size.rows).unwrap_or(u16::MAX),
        num_cols: u16::try_from(size.columns).unwrap_or(u16::MAX),
        cell_width: cell.0,
        cell_height: cell.1,
    }
}

impl TerminalShell {
    /// Start the person's shell in `start.folder` (`$SHELL`, else the login
    /// shell of the account; on Windows, the `powershell` Alacritty starts
    /// when it is given none), and the receiver of what its thread tells the
    /// window.
    ///
    /// # Errors
    /// When the PTY or the shell cannot be started, or the thread that runs
    /// it.
    pub(super) fn start(start: &Start) -> io::Result<(Self, Receiver<Event>)> {
        let (sender, receiver) = channel();
        let events = Events(sender);
        let term = Term::new(config(true), &start.size, events.clone());
        let term = Arc::new(FairMutex::new(term));

        #[cfg_attr(
            not(windows),
            expect(
                clippy::needless_update,
                reason = "the options have one more field on Windows, which the default fills"
            )
        )]
        let options = tty::Options {
            shell: None,
            working_directory: Some(start.folder.clone()),
            drain_on_exit: true,
            env: [
                ("TERM".to_string(), "xterm-256color".to_string()),
                ("COLORTERM".to_string(), "truecolor".to_string()),
            ]
            .into_iter()
            .collect(),
            ..tty::Options::default()
        };
        let pty = tty::new(&options, window_size(start.size, start.cell), 0)?;
        let event_loop =
            EventLoop::new(Arc::clone(&term), events, pty, options.drain_on_exit, false)?;
        let writer = event_loop.channel();
        // The thread ends when the shell does or when it is told to; nothing
        // waits for it.
        let thread = event_loop.spawn();
        Ok((
            Self {
                term,
                process: Some(Process { writer, thread }),
            },
            receiver,
        ))
    }

    /// A session with no shell: the emulator at `size`, fed `bytes` as a
    /// shell's output would be. For a scripted window (the Terminal board
    /// of `app.md` §11), whose grid must not depend on a shell; nothing
    /// production starts goes this way.
    pub(super) fn fed(size: GridSize, bytes: &[u8]) -> Self {
        // Nobody hears the emulator's answers, so the receiver is dropped.
        let (sender, _) = channel();
        // The shell's beam, held steady: a board is one frame, not a beat.
        let mut term = Term::new(config(false), &size, Events(sender));
        let mut parser: Processor = Processor::new();
        parser.advance(&mut term, bytes);
        Self {
            term: Arc::new(FairMutex::new(term)),
            process: None,
        }
    }

    /// Write `bytes` to the shell, as if typed. `false` when the thread that
    /// carries them is gone, so that they went nowhere. A fed session has no
    /// shell, and what is typed into it is dropped, as delivered.
    pub(super) fn write(&self, bytes: impl Into<std::borrow::Cow<'static, [u8]>>) -> bool {
        let bytes = bytes.into();
        bytes.is_empty()
            || self
                .process
                .as_ref()
                .is_none_or(|process| process.writer.send(Msg::Input(bytes)).is_ok())
    }

    /// Whether the thread that runs the shell has ended, whether or not it
    /// said so.
    pub(super) fn is_finished(&self) -> bool {
        self.process
            .as_ref()
            .is_some_and(|process| process.thread.is_finished())
    }

    /// Tell the shell its window is now `size`, in cells of `cell` pixels.
    pub(super) fn resize(&self, size: GridSize, cell: (u16, u16)) {
        self.term.lock().resize(size);
        if let Some(process) = &self.process {
            let _ = process.writer.send(Msg::Resize(window_size(size, cell)));
        }
    }

    /// The window as a program that asks is told it.
    pub(super) fn window(size: GridSize, cell: (u16, u16)) -> WindowSize {
        window_size(size, cell)
    }
}

impl Drop for TerminalShell {
    fn drop(&mut self) {
        // The thread hangs the shell up as it ends.
        if let Some(process) = &self.process {
            let _ = process.writer.send(Msg::Shutdown);
        }
    }
}

/// The emulator's settings: a thin beam, as the composer's caret, blinking
/// when `blinking`, until a program asks for another (DECSCUSR: an editor's
/// block, a steady cursor).
fn config(blinking: bool) -> Config {
    Config {
        default_cursor_style: CursorStyle {
            shape: CursorShape::Beam,
            blinking,
        },
        ..Config::default()
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use alacritty_terminal::grid::Dimensions as _;

    use super::super::grid::frame;
    use super::*;
    use crate::theme::terminal::Ansi;
    use crate::theme::Tokens;

    #[test]
    fn a_fed_session_holds_the_bytes_and_has_no_shell() {
        let size = GridSize {
            columns: 20,
            rows: 3,
        };
        let session = TerminalShell::fed(size, b"$ ls\r\n\x1b[31mred\x1b[0m");
        let ansi = Ansi::of(&Tokens::dark());
        let drawn = frame(&session.term.lock(), &ansi, true);
        assert_eq!(drawn.rows.len(), 3);
        assert_eq!(drawn.rows[0].text.trim_end(), "$ ls");
        assert_eq!(drawn.rows[1].text.trim_end(), "red");
        assert_eq!(drawn.cursor.map(|c| (c.row, c.column)), Some((1, 3)));
        // Nothing runs, so nothing ends, and what is typed goes nowhere
        // without the session reading that as a shell that is gone.
        assert!(!session.is_finished());
        assert!(session.write(b"x".to_vec()));
        session.resize(
            GridSize {
                columns: 30,
                rows: 4,
            },
            (8, 16),
        );
        assert_eq!(session.term.lock().columns(), 30);
    }
}
