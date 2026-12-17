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
mod key_bytes;
mod session;
#[cfg(test)]
mod tests;

use std::ops::Range;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use alacritty_terminal::event::Event;
use alacritty_terminal::grid::Scroll;
use alacritty_terminal::term::TermMode;
use alacritty_terminal::vte::ansi::{CursorShape, Rgb};
use futures::StreamExt as _;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    canvas, div, fill, outline, point, px, size, AnyElement, App, BorderStyle, Bounds,
    ClipboardItem, Context, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, ParentElement as _,
    Pixels, Render, ScrollWheelEvent, SharedString, StrikethroughStyle, Styled as _, Task,
    TestSupportExt as _, TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window,
};

use self::grid::{GridSize, TerminalFrame};
use self::session::{Start, TerminalShell};
use super::widgets;
use crate::bridge::{drain_ready, Receiver};
use crate::keymap::{self, KeyName};
use crate::theme::terminal::{face, Ansi, TerminalMetrics};
use crate::theme::{space, tokens, TextRole, Type as _};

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
        if is_paste(keystroke) {
            let text = cx.read_from_clipboard().and_then(|item| item.text());
            if let Some(text) = text {
                let bytes = key_bytes::paste(&text, self.mode());
                self.type_bytes(bytes, cx);
            }
            cx.stop_propagation();
            return;
        }
        // Copying is for a selection, which the terminal does not have:
        // the key is not a `^C`.
        if is_copy(keystroke) {
            cx.stop_propagation();
            return;
        }
        if let Some(bytes) = key_bytes::encode(keystroke, self.mode()) {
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
                if let Some(bytes) = key_bytes::encode(&stroke, mode) {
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
            let bytes = key_bytes::paste(&text, self.mode());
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

/// Whether `keystroke` is a paste: `⌘V` on a Mac, `Ctrl+Shift+V` and
/// `Shift+Insert` elsewhere (`Ctrl+V` is the shell's).
fn is_paste(keystroke: &gpui_kit::Keystroke) -> bool {
    let modifiers = keystroke.modifiers;
    match keystroke.key.as_str() {
        "v" if cfg!(target_os = "macos") => {
            modifiers.platform && !modifiers.control && !modifiers.alt && !modifiers.shift
        }
        "v" => modifiers.control && modifiers.shift && !modifiers.alt,
        "insert" => {
            !cfg!(target_os = "macos") && modifiers.shift && !modifiers.control && !modifiers.alt
        }
        _ => false,
    }
}

/// `Ctrl+Shift+C`, off a Mac, the key that copies in a terminal.
fn is_copy(keystroke: &gpui_kit::Keystroke) -> bool {
    let modifiers = keystroke.modifiers;
    !cfg!(target_os = "macos")
        && modifiers.control
        && modifiers.shift
        && !modifiers.alt
        && keystroke.key == "c"
}

/// What the grid's canvas hands from measuring to painting.
struct Painted {
    frame: TerminalFrame,
    lines: Vec<Option<gpui_kit::ShapedLine>>,
    cell: (f32, f32),
    ansi: Ansi,
    focused: bool,
    /// The cursor is on in its beat.
    lit: bool,
}

impl Render for Terminal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *tokens(cx);
        let ansi = Ansi::of(&tokens);
        let this = cx.entity();
        let focused = self.focus.is_focused(window);
        let blinks = self.blinks(focused);
        self.beat(blinks, cx);
        let lit = self.lit;
        let ended: Option<AnyElement> = match &self.phase {
            Phase::Running => None,
            Phase::Exited => {
                let words = match self.exit {
                    Some(0) | None => "[process exited]".to_string(),
                    Some(code) => format!("[process exited with code {code}]"),
                };
                Some(ended(words, &tokens, cx))
            }
            Phase::Failed(why) => Some(ended(
                format!("Could not start the shell: {why}"),
                &tokens,
                cx,
            )),
        };
        v_flex()
            .id("pane-terminal")
            .test_support()
            .key_context(keymap::TERMINAL)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key_down))
            // A press in the grid gives it the keyboard, and the pane's own
            // press (which would take it) is not told.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|terminal, _, window, cx| {
                    window.focus(&terminal.focus, cx);
                    cx.stop_propagation();
                }),
            )
            .on_scroll_wheel(cx.listener(|terminal, event, _, cx| terminal.scrolled(event, cx)))
            .flex_1()
            .min_h_0()
            .bg(ansi.background)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .px(px(INSET.0))
                    .pt(px(INSET.1))
                    .child(grid(this, self.focus.clone(), focused, lit)),
            )
            .children(ended)
    }
}

/// The line under the grid when the shell is gone: what happened, and a way
/// to start another.
fn ended(words: String, tokens: &crate::theme::Tokens, cx: &mut Context<Terminal>) -> AnyElement {
    let tokens = *tokens;
    h_flex()
        .id("pane-terminal-ended")
        .test_support()
        .flex_none()
        .items_center()
        .gap(px(space::MEDIUM))
        .px(px(space::LARGE))
        .py(px(space::SMALL))
        .border_t_1()
        .border_color(tokens.line)
        .bg(tokens.surface)
        .slot(TextRole::Ui, &tokens)
        .text_color(tokens.muted)
        .child(div().flex_1().min_w_0().child(SharedString::from(words)))
        .child(widgets::button(
            "pane-terminal-restart",
            "Restart",
            widgets::ButtonLook::Plain,
            true,
            &tokens,
            cx.listener(|terminal, _, window, cx| terminal.restart(window, cx)),
        ))
        .into_any_element()
}

/// The grid: measures a cell in the mono face, fits the shell's window to
/// its box, reads the frame and paints it. The palette is read from the
/// theme as it paints, so a change of theme is the next frame.
fn grid(
    terminal: Entity<Terminal>,
    focus: FocusHandle,
    focused: bool,
    lit: bool,
) -> impl IntoElement {
    let typing = terminal.clone();
    canvas(
        move |bounds, window, cx| {
            let tokens = *tokens(cx);
            let ansi = Ansi::of(&tokens);
            let metrics = TerminalMetrics::at(tokens.size);
            let regular = face(false, false, cx);
            let text = window.text_system();
            let advance = text
                .advance(text.resolve_font(&regular), px(metrics.font), 'm')
                .map_or(metrics.font * 0.6, |advance| advance.width.as_f32());
            let cell = (advance, metrics.line);
            let frame = terminal.update(cx, |terminal, cx| {
                terminal.prepare(bounds, cell, &ansi, (focused, lit), cx)
            });
            let lines = frame
                .rows
                .iter()
                .map(|row| shape(row, metrics.font, advance, window, cx))
                .collect();
            Painted {
                frame,
                lines,
                cell,
                ansi,
                focused,
                lit,
            }
        },
        move |bounds, painted: Painted, window, cx| {
            // The platform's text input is this grid's while it has the
            // keyboard: what is typed, composed or committed arrives there.
            window.handle_input(&focus, ElementInputHandler::new(bounds, typing.clone()), cx);
            paint(bounds, &painted, window, cx);
        },
    )
    .size_full()
}

/// A row as a shaped line, its cells held to the grid; `None` for a row with
/// nothing to draw.
fn shape(
    row: &grid::GridRow,
    font: f32,
    advance: f32,
    window: &mut Window,
    cx: &mut App,
) -> Option<gpui_kit::ShapedLine> {
    let blank = row.text.chars().all(|ch| ch == ' ')
        && row
            .spans
            .iter()
            .all(|span| !span.style.underline && !span.style.strikethrough);
    if blank {
        return None;
    }
    let runs: Vec<TextRun> = row
        .spans
        .iter()
        .map(|span| {
            let style = span.style;
            TextRun {
                len: span.len,
                font: face(style.bold, style.italic, cx),
                color: style.foreground,
                background_color: None,
                underline: style.underline.then(|| UnderlineStyle {
                    thickness: px(1.),
                    color: Some(style.foreground),
                    wavy: false,
                }),
                strikethrough: style.strikethrough.then(|| StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(style.foreground),
                }),
            }
        })
        .collect();
    Some(window.text_system().shape_line(
        SharedString::from(row.text.clone()),
        px(font),
        &runs,
        Some(px(advance)),
    ))
}

/// Paint the grid: the grounds behind runs of cells, the text, then the
/// cursor that is not a filled block, unless it is off in its beat.
fn paint(bounds: Bounds<Pixels>, painted: &Painted, window: &mut Window, cx: &mut App) {
    let (width, height) = painted.cell;
    let origin = bounds.origin;
    let at = |row: usize, column: usize| {
        point(
            origin.x + px(column as f32 * width),
            origin.y + px(row as f32 * height),
        )
    };
    for (row, drawn) in painted.frame.rows.iter().enumerate() {
        for ground in &drawn.fills {
            window.paint_quad(fill(
                Bounds::new(
                    at(row, ground.column),
                    size(px(ground.cells as f32 * width), px(height)),
                ),
                ground.colour,
            ));
        }
    }
    for (row, line) in painted.lines.iter().enumerate() {
        if let Some(line) = line {
            // A line that cannot paint (a missing glyph run) leaves its row
            // bare; there is nothing more to do for it.
            let _ = line.paint(at(row, 0), px(height), TextAlign::Left, None, window, cx);
        }
    }
    let Some(cursor) = painted
        .frame
        .cursor
        .filter(|_| !painted.focused || painted.lit)
    else {
        return;
    };
    let cells = if cursor.wide { 2. } else { 1. };
    let place = Bounds::new(
        at(cursor.row, cursor.column),
        size(px(cells * width), px(height)),
    );
    let colour = painted.ansi.cursor;
    match cursor.shape {
        _ if !painted.focused => window.paint_quad(outline(place, colour, BorderStyle::Solid)),
        CursorShape::Beam => window.paint_quad(fill(
            Bounds::new(place.origin, size(px(BEAM), px(height))),
            colour,
        )),
        CursorShape::Underline => window.paint_quad(fill(
            Bounds::new(
                point(place.origin.x, place.origin.y + px(height - 2.)),
                size(px(cells * width), px(2.)),
            ),
            colour,
        )),
        CursorShape::HollowBlock => window.paint_quad(outline(place, colour, BorderStyle::Solid)),
        // A block in a terminal that has the keyboard is in the frame itself.
        CursorShape::Block | CursorShape::Hidden => {}
    }
}

/// The tab's body: the terminal, once the pane has made it.
pub(super) fn tab(terminal: Option<&Entity<Terminal>>) -> AnyElement {
    terminal.map_or_else(
        || div().flex_1().into_any_element(),
        |terminal| terminal.clone().into_any_element(),
    )
}
