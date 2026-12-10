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
use alacritty_terminal::vte::ansi::{CursorShape, CursorStyle};

use super::frame::Size;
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
pub(super) struct Session {
    pub(super) term: Arc<FairMutex<Term<Events>>>,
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
    pub(super) size: Size,
    /// The pixels of a cell, which a program that asks is told.
    pub(super) cell: (u16, u16),
}

/// The window the PTY is told about: the grid and its cells.
fn window_size(size: Size, cell: (u16, u16)) -> WindowSize {
    WindowSize {
        num_lines: u16::try_from(size.rows).unwrap_or(u16::MAX),
        num_cols: u16::try_from(size.columns).unwrap_or(u16::MAX),
        cell_width: cell.0,
        cell_height: cell.1,
    }
}

impl Session {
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
        // A thin beam that blinks, as the composer's caret, until a program asks
        // for another (DECSCUSR: an editor's block, a steady cursor).
        let config = Config {
            default_cursor_style: CursorStyle {
                shape: CursorShape::Beam,
                blinking: true,
            },
            ..Config::default()
        };
        let term = Term::new(config, &start.size, events.clone());
        let term = Arc::new(FairMutex::new(term));

        #[allow(
            clippy::needless_update,
            reason = "the options have one more field on Windows, which the default fills"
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
                writer,
                thread,
            },
            receiver,
        ))
    }

    /// Write `bytes` to the shell, as if typed. `false` when the thread that
    /// carries them is gone, so that they went nowhere.
    pub(super) fn write(&self, bytes: impl Into<std::borrow::Cow<'static, [u8]>>) -> bool {
        let bytes = bytes.into();
        bytes.is_empty() || self.writer.send(Msg::Input(bytes)).is_ok()
    }

    /// Whether the thread that runs the shell has ended, whether or not it
    /// said so.
    pub(super) fn is_finished(&self) -> bool {
        self.thread.is_finished()
    }

    /// Tell the shell its window is now `size`, in cells of `cell` pixels.
    pub(super) fn resize(&self, size: Size, cell: (u16, u16)) {
        self.term.lock().resize(size);
        let _ = self.writer.send(Msg::Resize(window_size(size, cell)));
    }

    /// The window as a program that asks is told it.
    pub(super) fn window(size: Size, cell: (u16, u16)) -> WindowSize {
        window_size(size, cell)
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // The thread hangs the shell up as it ends.
        let _ = self.writer.send(Msg::Shutdown);
    }
}
