//! The Terminal tab drawn: the grid measured and painted on a canvas, cell
//! by cell in the theme's palette, the cursor in its shape, and the words
//! the tab says once its shell has ended.

use alacritty_terminal::vte::ansi::CursorShape;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    canvas, div, fill, outline, point, px, size, AnyElement, App, BorderStyle, Bounds, Context,
    ElementInputHandler, Entity, FocusHandle, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, Pixels, Render, SharedString, StrikethroughStyle, Styled as _,
    TestSupportExt as _, TextAlign, TextRun, UnderlineStyle, Window,
};

use super::grid::{self, TerminalFrame};
use super::{Phase, Terminal, BEAM, INSET};
use crate::keymap;
use crate::theme::terminal::{face, Ansi, Emphasis, TerminalMetrics};
use crate::theme::{space, tokens, TextRole, Type as _};
use crate::views::pane::widgets;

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
            let regular = face(Emphasis::default(), cx);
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
                font: face(
                    Emphasis {
                        bold: style.bold,
                        italic: style.italic,
                    },
                    cx,
                ),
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
