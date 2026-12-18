//! The Terminal tab (`app.md` §14, The Terminal tab): the person's own shell in the review
//! pane, drawn by the window.
//!
//! It is the person's and nobody else's: nothing here reaches the agent, a
//! tool, the permission gate or the conversation, nothing of `sdk/` or the
//! capabilities reads it or types into it, and its shell is not sandboxed
//! (as the composer's `!cmd`).
//! `session` runs the shell in a pseudo-terminal under Alacritty's emulator
//! and event loop; `frame` reads the emulator's grid into rows of text, styles
//! and fills in the colours of the theme's palette (`theme::terminal`); `keys`
//! turns a key press and a paste into the bytes a shell reads. This module is
//! the view: the entity that owns the shell, the element that measures a cell,
//! fits the grid to its box and paints, and what the window does with a key,
//! the wheel and the shell's own events. The text a key types reaches the
//! shell through the platform's text input (`EntityInputHandler`, registered
//! as the grid paints), not through `keys`: that is what makes `AltGr` and
//! `Option` characters, dead keys and an input method's commits come out as
//! the person typed them.

mod grid;
mod paint;
mod session;

use std::ops::Range;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use alacritty_terminal::event::Event;
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::Rgb;
use futures::StreamExt as _;
use gpui_kit::{
    div, point, px, size, AnyElement, App, Bounds, ClipboardItem, Context, Entity,
    EntityInputHandler, FocusHandle, Focusable, IntoElement, KeyDownEvent, Pixels,
    ScrollWheelEvent, Styled as _, Task, UTF16Selection, Window,
};

use self::grid::{GridSize, TerminalFrame};
use self::session::{Start, TerminalShell};
use crate::bridge::{drain_ready, Receiver};
use crate::keymap::{self, KeyName};
use crate::theme::terminal::Ansi;
use crate::theme::tokens;

/// How far the text is from the edge of the pane's body, in pixels.
const INSET: (f32, f32) = (10., 6.);

/// How long the cursor of a terminal that has the keyboard is on, and then
/// off: the composer's caret's beat (gpui-kit's input).
const BLINK: Duration = Duration::from_millis(500);

/// The width of a beam cursor, in pixels: gpui-kit's caret width (a whole
/// pixel off a Mac, where a half one blurs).
const BEAM: f32 = if cfg!(target_os = "macos") { 1.5 } else { 2. };

/// Where the shell is.
enum Phase {
    /// Running, or not started yet: it starts when the grid first has a box
    /// to fit.
    Running,
    /// The shell ended (its status code, when it gave one, is `Terminal::exit`).
    Exited,
    /// The shell could not be started: why.
    Failed(String),
}

/// The terminal of one session: its shell, and what the window needs to draw
/// it and to feed it.
pub(super) struct Terminal {
    focus: FocusHandle,
    /// Where the shell starts: the session's folder.
    folder: PathBuf,
    session: Option<TerminalShell>,
    phase: Phase,
    /// The grid and the cell, in pixels, the shell was last told it has.
    fitted: Option<(GridSize, (u16, u16))>,
    /// The cell last measured, width and height in pixels.
    cell: (f32, f32),
    /// The wheel's pixels not yet a whole line.
    wheel: f32,
    /// What the shell's thread says, for as long as this shell lives.
    hearing: Option<Task<()>>,
    /// The status code the shell gave when it ended, if it has. It is kept
    /// here, not read from a batch of events: the child's exit and the end of
    /// the thread can come in different batches, in either order of being
    /// noticed.
    exit: Option<i32>,
    /// The text an input method is composing (a dead key's accent, a
    /// candidate): not written until it is committed, and not drawn.
    marked: Option<String>,
    /// The cell the cursor was last drawn in, as row and column: where an
    /// input method puts its candidate window.
    cursor: Option<(usize, usize)>,
    /// Bytes a scripted window has this terminal show in place of a shell
    /// ([`Self::feed`]). Always `None` in the app: the shell starts as the
    /// tab first draws.
    fed: Option<Vec<u8>>,
    /// The cursor's beat while the terminal has the keyboard and the program
    /// has not asked for a steady one; `None` otherwise.
    blink: Option<Task<()>>,
    /// Whether the cursor is on in its beat.
    lit: bool,
    /// When the person last typed: the cursor stays on for a beat after.
    typed: Option<Instant>,
}

impl Focusable for Terminal {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Terminal {
    /// A terminal for a session working in `folder`. The shell starts when
    /// the tab first draws.
    pub(super) fn new(folder: PathBuf, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(),
            folder,
            session: None,
            phase: Phase::Running,
            fitted: None,
            cell: (8., 16.),
            wheel: 0.,
            hearing: None,
            exit: None,
            marked: None,
            cursor: None,
            fed: None,
            blink: None,
            lit: true,
            typed: None,
        }
    }

    /// Show `bytes` as a shell's output in place of a shell, from the next
    /// draw: the emulator, fed at the size the grid fits, with no pty and
    /// no process. For a scripted window (`SessionView::feed_terminal`).
    pub(super) fn feed(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.fed = Some(bytes);
        // Dropping a shell that ran hangs it up.
        self.session = None;
        self.hearing = None;
        self.phase = Phase::Running;
        self.fitted = None;
        cx.notify();
    }

    /// Whether the cursor blinks now: the terminal has the keyboard, its
    /// shell runs, and the program has not asked for a steady cursor.
    fn blinks(&self, focused: bool) -> bool {
        focused
            && matches!(self.phase, Phase::Running)
            && self
                .session
                .as_ref()
                .is_some_and(|session| session.term.lock().cursor_style().blinking)
    }

    /// Start or stop the cursor's beat as [`Self::blinks`] says; a cursor
    /// that does not blink is on.
    fn beat(&mut self, blinks: bool, cx: &mut Context<Self>) {
        if !blinks {
            self.blink = None;
            self.lit = true;
            return;
        }
        if self.blink.is_some() {
            return;
        }
        self.lit = true;
        self.blink = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(BLINK).await;
            if this.update(cx, Terminal::tick).is_err() {
                break;
            }
        }));
    }

    /// A beat of the cursor: on and off, but on for a beat after a key.
    fn tick(&mut self, cx: &mut Context<Self>) {
        let typing = self.typed.is_some_and(|at| at.elapsed() < BLINK);
        self.lit = typing || !self.lit;
        cx.notify();
    }

    /// Whether a shell is running in it: started, and not ended. What a
    /// session's close asks about, as a job in it would be lost.
    pub(super) fn is_running(&self) -> bool {
        self.session.is_some() && matches!(self.phase, Phase::Running)
    }

    /// The keyboard's place in it.
    pub(super) fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    /// Start the shell with a grid of `size`, or say why it did not start.
    fn start(&mut self, size: GridSize, cell: (u16, u16), cx: &mut Context<Self>) {
        if let Some(bytes) = &self.fed {
            self.session = Some(TerminalShell::fed(size, bytes));
            self.phase = Phase::Running;
            self.fitted = Some((size, cell));
            return;
        }
        let start = Start {
            folder: self.folder.clone(),
            size,
            cell,
        };
        match TerminalShell::start(&start) {
            Ok((session, events)) => {
                self.session = Some(session);
                self.phase = Phase::Running;
                self.fitted = Some((size, cell));
                self.listen(events, cx);
            }
            Err(error) => {
                tracing::warn!(%error, "the terminal's shell did not start");
                self.session = None;
                self.fitted = None;
                self.phase = Phase::Failed(error.to_string());
            }
        }
    }

    /// Hear the shell's thread: apply what it says, a burst at a time.
    fn listen(&mut self, mut events: Receiver<Event>, cx: &mut Context<Self>) {
        self.hearing = Some(cx.spawn(async move |this, cx| {
            while let Some(first) = events.next().await {
                let batch = drain_ready(first, &mut events);
                if this
                    .update(cx, |terminal, cx| terminal.hear(batch, cx))
                    .is_err()
                {
                    break;
                }
            }
        }));
    }

    /// What the shell's thread said: a program asking the terminal a
    /// question is answered, the shell ending is noted, and the grid is drawn
    /// again.
    fn hear(&mut self, events: Vec<Event>, cx: &mut Context<Self>) {
        for event in events {
            match event {
                Event::PtyWrite(text) => {
                    self.write(text.into_bytes());
                }
                Event::ColorRequest(index, answer) => {
                    let ansi = Ansi::of(tokens(cx));
                    let colour = match index {
                        0..=255 => ansi.indexed(index as u8),
                        257 => ansi.background,
                        258 => ansi.cursor,
                        _ => ansi.foreground,
                    };
                    let [red, green, blue] = Ansi::bytes(colour);
                    self.write(
                        answer(Rgb {
                            r: red,
                            g: green,
                            b: blue,
                        })
                        .into_bytes(),
                    );
                }
                Event::TextAreaSizeRequest(answer) => {
                    if let Some((size, cell)) = self.fitted {
                        self.write(answer(TerminalShell::window(size, cell)).into_bytes());
                    }
                }
                Event::ClipboardStore(_, text) => {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
                Event::ChildExit(status) => self.exit = status.code(),
                Event::Exit => self.phase = Phase::Exited,
                _ => {}
            }
        }
        self.check_alive();
        cx.notify();
    }

    /// A thread that ended without saying the shell is gone (an error in the
    /// event loop) is the shell ending.
    fn check_alive(&mut self) {
        let finished = self
            .session
            .as_ref()
            .is_some_and(TerminalShell::is_finished);
        if finished && matches!(self.phase, Phase::Running) {
            self.phase = Phase::Exited;
        }
    }

    /// Write `bytes` to the shell, if it runs; `false` when they went
    /// nowhere. A thread that cannot be written to has ended: so has the
    /// shell.
    fn write(&mut self, bytes: Vec<u8>) -> bool {
        let delivered = match (&self.session, &self.phase) {
            (Some(session), Phase::Running) => session.write(bytes),
            _ => return false,
        };
        if !delivered {
            self.phase = Phase::Exited;
        }
        delivered
    }

    /// What the person typed or pasted, written to the shell, and the grid
    /// back at its bottom.
    fn type_bytes(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.lit = true;
        self.typed = Some(Instant::now());
        if self.write(bytes) {
            if let Some(session) = &self.session {
                session.term.lock().scroll_display(Scroll::Bottom);
            }
        }
        cx.notify();
    }

    /// What the program running in the terminal asked for.
    fn mode(&self) -> TermMode {
        self.session
            .as_ref()
            .map_or(TermMode::NONE, |session| *session.term.lock().mode())
    }

    /// Start a new shell where the last one was.
    fn restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Dropping the old one hangs it up.
        self.session = None;
        self.hearing = None;
        self.phase = Phase::Running;
        self.exit = None;
        self.marked = None;
        self.cursor = None;
        self.blink = None;
        self.lit = true;
        self.fitted = None;
        window.focus(&self.focus, cx);
        cx.notify();
    }

    /// The grid for a box of `bounds` and a cell of `cell`: the shell is
    /// started or told its window changed first, and what it holds is read
    /// into a frame. A block cursor is in the frame while the terminal has the
    /// keyboard and the cursor is on in its beat (`lit`).
    fn prepare(
        &mut self,
        bounds: Bounds<Pixels>,
        cell: (f32, f32),
        ansi: &Ansi,
        (focused, lit): (bool, bool),
        cx: &mut Context<Self>,
    ) -> TerminalFrame {
        self.cell = cell;
        let size = GridSize::fit(
            bounds.size.width.as_f32(),
            bounds.size.height.as_f32(),
            cell,
        );
        let pixels = (cell.0.round() as u16, cell.1.round() as u16);
        // A box that holds not one cell (the pane collapsing, a first layout
        // pass) is not a size to start a shell at or to resize it to.
        let room = bounds.size.width.as_f32() >= cell.0 && bounds.size.height.as_f32() >= cell.1;
        if room && self.session.is_none() && matches!(self.phase, Phase::Running) {
            self.start(size, pixels, cx);
            cx.notify();
        }
        self.check_alive();
        if !focused {
            self.marked = None;
        }
        let Some(session) = &self.session else {
            return TerminalFrame::default();
        };
        if room && self.fitted != Some((size, pixels)) {
            session.resize(size, pixels);
            self.fitted = Some((size, pixels));
        }
        let term = session.term.lock();
        let frame = grid::frame(&term, ansi, focused && lit);
        drop(term);
        self.cursor = frame.cursor.map(|cursor| (cursor.row, cursor.column));
        frame
    }

    /// A key pressed while the terminal has the keyboard: a named key or a
    /// chord is written here; a key that types text is not, and goes on to
    /// the text input (`EntityInputHandler`), which writes it.
    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let keystroke = &event.keystroke;
        let modifiers = keystroke.modifiers;
        if !matches!(self.phase, Phase::Running) {
            // A shell that ended starts again with return.
            if KeyName::Enter.is(keystroke) && !modifiers.modified() {
                self.restart(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.session.is_none() {
            return;
        }
        if keymap::terminal_bytes::is_paste(keystroke) {
            let text = cx.read_from_clipboard().and_then(|item| item.text());
            if let Some(text) = text {
                let bytes = keymap::terminal_bytes::paste(&text, self.mode());
                self.type_bytes(bytes, cx);
            }
            cx.stop_propagation();
            return;
        }
        // Copying is for a selection, which the terminal does not have:
        // the key is not a `^C`.
        if keymap::terminal_bytes::is_copy(keystroke) {
            cx.stop_propagation();
            return;
        }
        if let Some(bytes) = keymap::terminal_bytes::encode(keystroke, self.mode()) {
            self.type_bytes(bytes, cx);
            cx.stop_propagation();
        }
    }

    /// The wheel: back through what scrolled off, or, on a screen that has
    /// none (`less`, an editor) and asked for it, the arrow keys.
    fn scrolled(&mut self, event: &ScrollWheelEvent, cx: &mut Context<Self>) {
        let Some(session) = &self.session else {
            return;
        };
        let line = self.cell.1.max(1.);
        self.wheel += event.delta.pixel_delta(px(line)).y.as_f32() / line;
        let lines = self.wheel.trunc();
        self.wheel -= lines;
        let lines = lines as i32;
        if lines == 0 {
            return;
        }
        let mode = *session.term.lock().mode();
        if mode.contains(TermMode::ALT_SCREEN)
            && mode.contains(TermMode::ALTERNATE_SCROLL)
            && !mode.intersects(TermMode::MOUSE_MODE)
        {
            let key = if lines > 0 { "up" } else { "down" };
            if let Ok(stroke) = gpui_kit::Keystroke::parse(key) {
                if let Some(bytes) = keymap::terminal_bytes::encode(&stroke, mode) {
                    for _ in 0..lines.unsigned_abs() {
                        session.write(bytes.clone());
                    }
                }
            }
        } else {
            session.term.lock().scroll_display(Scroll::Delta(lines));
        }
        cx.notify();
        cx.stop_propagation();
    }
}

/// The platform's text input, for what a key types: written to the shell as
/// it is committed. An input method's composition (a dead key, a candidate)
/// is held and not drawn, and its commit is typed text like any other.
impl EntityInputHandler for Terminal {
    fn text_for_range(
        &mut self,
        _: Range<usize>,
        _: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        None
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let at = self
            .marked
            .as_deref()
            .map_or(0, |text| text.encode_utf16().count());
        Some(UTF16Selection {
            range: at..at,
            reversed: false,
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked
            .as_deref()
            .map(|text| 0..text.encode_utf16().count())
    }

    fn unmark_text(&mut self, _: &mut Window, _: &mut Context<Self>) {
        self.marked = None;
    }

    fn paste(&mut self, item: ClipboardItem, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = item.text() {
            let bytes = keymap::terminal_bytes::paste(&text, self.mode());
            self.type_bytes(bytes, cx);
        }
    }

    fn replace_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = None;
        if !text.is_empty() {
            let bytes = text.replace("\r\n", "\r").replace('\n', "\r").into_bytes();
            self.type_bytes(bytes, cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        _: Option<Range<usize>>,
        new_text: &str,
        _: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.marked = (!new_text.is_empty()).then(|| new_text.to_string());
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let (row, column) = self.cursor?;
        let (width, height) = self.cell;
        Some(Bounds::new(
            point(
                element_bounds.origin.x + px(column as f32 * width),
                element_bounds.origin.y + px(row as f32 * height),
            ),
            size(px(width), px(height)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _: gpui_kit::Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }

    /// Text is taken while the shell runs; after it ended the keys are the
    /// window's (return starts another).
    fn accepts_text_input(&self, _: &mut Window, _: &mut Context<Self>) -> bool {
        self.is_running()
    }
}

/// The tab's body: the terminal, once the pane has made it.
pub(super) fn tab(terminal: Option<&Entity<Terminal>>) -> AnyElement {
    terminal.map_or_else(
        || div().flex_1().into_any_element(),
        |terminal| terminal.clone().into_any_element(),
    )
}
