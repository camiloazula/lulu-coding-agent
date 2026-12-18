//! The text of the window: the faces in force, the type scale
//! (`app.md` §4) and the text size every slot follows, what a view asks a
//! slot for ([`Type`]), and how an answer's Markdown looks.
use std::sync::Arc;

use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::text::TextViewStyle;
use gpui_kit::component::ActiveTheme;
use gpui_kit::{
    px, rems, App, FontWeight, HighlightStyle, Pixels, SharedString, StyleRefinement, Styled,
    Window,
};

use super::{tokens, Tokens};

/// The monospace family in force (Geist Mono, embedded).
pub fn mono(cx: &App) -> SharedString {
    cx.theme().mono_font_family.clone()
}

/// The interface face in force (Inter, embedded).
pub fn sans(cx: &App) -> SharedString {
    cx.theme().font_family.clone()
}

/// How wide `text` (one line) is in the interface face at `slot`, at the
/// text size `t` holds, regular weight: what a box is held to so that what
/// it holds never breaks inside a word.
pub fn text_width(text: &str, slot: TextRole, tokens: &Tokens, window: &Window, cx: &App) -> f32 {
    text_width_in(text, slot, false, tokens, window, cx)
}

/// [`text_width`] in [`STRONG`] when `strong`: a label that turns strong when
/// it is the one in force is held to the room it takes then.
pub fn text_width_in(
    text: &str,
    slot: TextRole,
    strong: bool,
    tokens: &Tokens,
    window: &Window,
    cx: &App,
) -> f32 {
    if text.is_empty() {
        return 0.;
    }
    let mut font = gpui_kit::font(sans(cx));
    if strong {
        font.weight = STRONG;
    }
    let run = gpui_kit::TextRun {
        len: text.len(),
        font,
        color: tokens.text,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(
            SharedString::from(text.to_string()),
            px(slot.size_at(tokens.size)),
            &[run],
            None,
        )
        .width
        .as_f32()
}

/// The height of a line `editor` last laid its text out with, in pixels, once
/// it has drawn: it follows the text style the editor is drawn in, so a test
/// reads it (through `SessionView::composer_row_height`) to see the editor
/// follow the text size.
pub(crate) fn laid_out_line(editor: &gpui_kit::component::input::EditorState) -> Option<f32> {
    editor.line_height().map(Pixels::as_f32)
}

/// The window's rem in force, in pixels: what a gap in rems and a library
/// box (an input, a select) are measured by ([`TextSize::rem`]).
pub fn rem(cx: &App) -> f32 {
    cx.theme().font_size.as_f32()
}

/// The syntax colours in force (`syn_*`, §4): what a diff and a fenced block
/// are coloured by.
pub fn highlight_theme(cx: &App) -> Arc<HighlightTheme> {
    cx.theme().highlight_theme.clone()
}

/// The type scale (`app.md` §4): Inter is the face of the window and Geist
/// Mono the face of code, and a piece of text has one of these roles, each a
/// size with its line. A view asks for a role ([`Type`]) and never writes a
/// size; a test below fails on one written anywhere else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextRole {
    /// 18 / 24: an answer's h1, a sheet's title, About's name.
    Title,
    /// 16 / 22: an answer's h2, a settings section's title.
    Heading,
    /// 15 / 20: an overlay's filter (the palette's, §9.13, the Files
    /// dialog's, §9.14), the first and largest thing in it.
    Filter,
    /// 14 / 22: an answer's prose, your message, the composer, a question's
    /// words and choices, a dialog's text; h3 and below, set apart by weight.
    Body,
    /// 13 / 20: the chrome. Sidebar rows, the window title, step rows, folded
    /// turns, the tray, settings rows, the palette's rows, toasts, buttons.
    Ui,
    /// 12 / 16: what qualifies a row. A turn's footer, timings, `+1 −1`, the
    /// branch, a section head, a code block's language, a chip's size.
    Meta,
}

/// How large the window's text is, in pixels of the `Body` slot (§4): the one
/// number Settings › Appearance chooses and every slot, row and control
/// follows. Only the five sizes of [`Self::RANGE`] exist, so a value in hand is
/// always one the scale is defined for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TextSize(u32);

impl TextSize {
    /// The sizes offered: `Body` from 13 to 17 px.
    pub const RANGE: std::ops::RangeInclusive<u32> = 13..=17;
    /// The smallest size.
    pub const MIN: Self = Self(13);
    /// The largest size.
    pub const MAX: Self = Self(17);
    /// The size the window has until it is changed: `Body` at 14 px.
    pub const DEFAULT: Self = Self(14);

    /// The size whose `Body` is `px` pixels, or `None` for a `px` outside
    /// [`Self::RANGE`].
    #[must_use]
    pub const fn new(px: u32) -> Option<Self> {
        if px >= Self::MIN.0 && px <= Self::MAX.0 {
            Some(Self(px))
        } else {
            None
        }
    }

    /// The size nearest `px`: the bound it is past, or itself in range. What
    /// the config's value goes through, so an edited file never makes a
    /// size the scale lacks.
    #[must_use]
    pub const fn clamped(px: u32) -> Self {
        if px < Self::MIN.0 {
            Self::MIN
        } else if px > Self::MAX.0 {
            Self::MAX
        } else {
            Self(px)
        }
    }

    /// `Body`'s size in pixels.
    #[must_use]
    pub const fn px(self) -> u32 {
        self.0
    }

    /// The next size up, or `None` at the largest (the control that asks for
    /// it is then inert).
    #[must_use]
    pub const fn larger(self) -> Option<Self> {
        Self::new(self.0 + 1)
    }

    /// The next size down, or `None` at the smallest.
    #[must_use]
    pub const fn smaller(self) -> Option<Self> {
        Self::new(self.0 - 1)
    }

    /// Whether this is the default size.
    #[must_use]
    pub const fn is_default(self) -> bool {
        self.0 == Self::DEFAULT.0
    }

    /// How many pixels this size is from the default: negative below it.
    const fn step(self) -> i32 {
        self.0 as i32 - Self::DEFAULT.0 as i32
    }

    /// How many pixels this size is above the default, 0 at or under it: what
    /// a row and a control grow by.
    pub(in crate::theme) const fn over_default(self) -> u32 {
        self.0.saturating_sub(Self::DEFAULT.0)
    }

    /// The window's rem, in pixels: `Ui`'s size, never under 13, so the
    /// library's boxes (inputs, selects, in rems) do not shrink at the small
    /// end.
    #[must_use]
    pub const fn rem(self) -> f32 {
        let ui = TextRole::Ui.size_at(self);
        if ui < 13. {
            13.
        } else {
            ui
        }
    }
}

impl Default for TextSize {
    fn default() -> Self {
        Self::DEFAULT
    }
}

/// The smallest size any text is set at, in pixels.
const FLOOR: i32 = 12;

impl TextRole {
    /// Every slot, largest first.
    pub const ALL: [TextRole; 6] = [
        TextRole::Title,
        TextRole::Heading,
        TextRole::Filter,
        TextRole::Body,
        TextRole::Ui,
        TextRole::Meta,
    ];

    /// The slot's size and line at the default text size.
    const fn base(self) -> (i32, i32) {
        match self {
            TextRole::Title => (18, 24),
            TextRole::Heading => (16, 22),
            TextRole::Filter => (15, 20),
            TextRole::Body => (14, 22),
            TextRole::Ui => (13, 20),
            TextRole::Meta => (12, 16),
        }
    }

    /// The slot's size at `size`, in whole pixels: its default size moved as
    /// far as `Body` is from its own, never under 12.
    const fn px_at(self, size: TextSize) -> i32 {
        let wanted = self.base().0 + size.step();
        if wanted < FLOOR {
            FLOOR
        } else {
            wanted
        }
    }

    /// The size of the slot's text at `size`, in pixels.
    #[must_use]
    pub const fn size_at(self, size: TextSize) -> f32 {
        self.px_at(size) as f32
    }

    /// The slot's line at `size`, in pixels: its default line, 2 px longer for
    /// each pixel its text grew past the default and 2 px shorter for each it
    /// shrank, so a slot held at the floor keeps its line.
    #[must_use]
    pub const fn line_at(self, size: TextSize) -> f32 {
        let (base_size, base_line) = self.base();
        (base_line + 2 * (self.px_at(size) - base_size)) as f32
    }

    /// The size of code inside the slot at `size`: Geist Mono one pixel under
    /// the text it sits in, which reads even (the mono face has the larger
    /// x-height), and never under 12.
    #[must_use]
    pub const fn code_size_at(self, size: TextSize) -> f32 {
        let code = self.px_at(size) - 1;
        (if code < FLOOR { FLOOR } else { code }) as f32
    }
}

/// The weight that sets a word apart: a title, a heading, a row's name beside
/// its value, the focused choice. The embedded faces come in Regular and
/// Medium only, so this is the one weight above regular there is; a heavier
/// one would be drawn as this one anyway.
pub const STRONG: FontWeight = FontWeight::MEDIUM;

/// How a view sets its type: by slot, never by size.
pub trait Type: Styled + Sized {
    /// Inter at `slot`'s size and line at the text size in force (`t.size`).
    fn slot(self, slot: TextRole, tokens: &Tokens) -> Self {
        self.text_size(px(slot.size_at(tokens.size)))
            .line_height(px(slot.line_at(tokens.size)))
    }

    /// Geist Mono (`mono`, from [`mono`]) at `slot`'s code size, on its line,
    /// at the text size in force: a path, a command, a diff, a hash, a model
    /// id.
    fn code(self, slot: TextRole, tokens: &Tokens, mono: impl Into<SharedString>) -> Self {
        self.font_family(mono)
            .text_size(px(slot.code_size_at(tokens.size)))
            .line_height(px(slot.line_at(tokens.size)))
    }

    /// Inter named (`sans`, from [`sans`]) at `slot`, inside a code island
    /// that would otherwise hand its face down: a code block's language label.
    fn sans(self, slot: TextRole, tokens: &Tokens, sans: impl Into<SharedString>) -> Self {
        self.font_family(sans).slot(slot, tokens)
    }

    /// The text of a drawing that stays one size at every text size: a
    /// preset's `Aa` chip, `Meta` at the default.
    fn swatch(self) -> Self {
        self.text_size(px(TextRole::Meta.size_at(TextSize::DEFAULT)))
            .line_height(px(TextRole::Meta.line_at(TextSize::DEFAULT)))
    }

    /// The weight that sets a word apart ([`STRONG`]).
    fn strong(self) -> Self {
        self.font_weight(STRONG)
    }

    /// Regular weight, under a parent that is strong: a choice's letter.
    fn regular(self) -> Self {
        self.font_weight(FontWeight::NORMAL)
    }

    /// [`STRONG`] when `strong`, regular otherwise: a row whose weight follows
    /// its state, under a parent that may be strong.
    fn emphasis(self, strong: bool) -> Self {
        self.font_weight(if strong { STRONG } else { FontWeight::NORMAL })
    }
}

impl<T: Styled> Type for T {}

/// The gap between an answer's blocks.
const BLOCK_GAP: f32 = 10.;

/// A Markdown heading's size by level (§9.8): h1 `Title`, h2 `Heading`, and
/// h3 and everything below it the body's size, set apart by weight and the
/// space around it, at `size`.
fn heading_size(level: u8, size: TextSize) -> Pixels {
    px(match level {
        1 => TextRole::Title.size_at(size),
        2 => TextRole::Heading.size_at(size),
        _ => TextRole::Body.size_at(size),
    })
}

/// How an answer's Markdown looks (§9.8): the heading scale, a 10 px gap
/// between blocks, inline code on `raised` in `text`, fenced code in `surface`
/// with a `line` border and the syntax colours of the tokens, tables with
/// `line` borders under a `hint` header. Links, rules, quote bars and the
/// colour of the body come from the theme (`theme_config`).
pub fn text_view_style(cx: &App) -> TextViewStyle {
    let tokens = tokens(cx);
    let code_block = StyleRefinement::default()
        .bg(tokens.surface)
        .border_1()
        .border_color(tokens.line)
        .rounded(px(8.))
        .code(TextRole::Body, tokens, mono(cx));
    let table = StyleRefinement::default()
        .border_1()
        .border_color(tokens.line)
        .rounded(px(8.));
    let table_head = StyleRefinement::default().text_color(tokens.hint);
    // A gap is in rems, and the window's rem is the theme's font size.
    let rem = rem(cx);
    TextViewStyle {
        highlight_theme: highlight_theme(cx),
        is_dark: tokens.dark,
        ..TextViewStyle::default()
    }
    .paragraph_gap(rems(BLOCK_GAP / rem))
    .heading_font_size({
        let size = tokens.size;
        move |level, _| heading_size(level, size)
    })
    .code_block(code_block)
    .table(table)
    .table_head(table_head)
    .inline_code(HighlightStyle {
        color: Some(tokens.text),
        background_color: Some(tokens.raised),
        ..HighlightStyle::default()
    })
}
