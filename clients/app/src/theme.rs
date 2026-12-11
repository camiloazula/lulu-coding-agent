//! The design's tokens (`docs/design/app.md` §4), dark and light, applied to
//! gpui-kit's theme so library widgets match, and kept as a global for the
//! views the app draws itself.
//!
//! This is the one place a colour is named (this file and the `theme/`
//! folder): every view takes its colours from [`tokens`], and a test fails
//! when another module makes one. [`presets`] holds the colour sets,
//! [`derive`] the measures of contrast they are held to, and [`Look`] is
//! what Settings › Appearance chooses among them.

pub mod brand;
pub mod derive;
pub mod neurons;
pub mod picker;
pub mod presets;
mod share;
pub mod terminal;

use std::borrow::Cow;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

use agent::config::{AppearanceSettings, ColourSettings, ThemeChoice, ThemePreset};
use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::text::TextViewStyle;
use gpui_kit::component::{ActiveTheme, Theme, ThemeConfig, ThemeMode};
use gpui_kit::{
    linear_color_stop, linear_gradient, px, rems, rgb, App, Background, FontWeight, Global,
    HighlightStyle, Hsla, Pixels, Rgba, SharedString, StyleRefinement, Styled, Window,
    WindowAppearance,
};
use serde_json::json;

/// A colour, as the tokens hold it: what a function that hands one back
/// returns (writing `Hsla` before a brace is what the scan below flags).
pub type Colour = Hsla;

/// A colour as the tables write it: `#rrggbb`, opaque.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Hex(u32);

impl Hex {
    /// The colour whose red, green and blue are the bytes of `rgb`
    /// (`0xrrggbb`); anything above them is dropped.
    #[must_use]
    pub(in crate::theme) const fn new(rgb: u32) -> Self {
        Self(rgb & 0x00ff_ffff)
    }

    /// The colour as the tokens hold it.
    #[must_use]
    pub fn colour(self) -> Colour {
        rgb(self.0).into()
    }

    /// The nearest `#rrggbb` to `colour`, its alpha dropped.
    #[must_use]
    pub fn of(colour: Colour) -> Self {
        let rgb = colour.to_rgb();
        Self::of_rgb(rgb.r, rgb.g, rgb.b)
    }

    /// The nearest `#rrggbb` to a red, green and blue, each from 0 to 1.
    #[must_use]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(in crate::theme) fn of_rgb(r: f32, g: f32, b: f32) -> Self {
        let byte = |channel: f32| (channel.clamp(0., 1.) * 255.).round() as u32;
        Self::new(byte(r) << 16 | byte(g) << 8 | byte(b))
    }

    /// The colour `text` writes: `#rrggbb`, or `#rgb` for each digit twice,
    /// in either case; spaces round it are fine. Never an alpha, and never
    /// without the `#`.
    pub fn read(text: &str) -> Result<Self, Refusal> {
        let not = || Refusal::NotAColour(text.trim().to_string());
        let digits = text.trim().strip_prefix('#').ok_or_else(not)?;
        if !digits.chars().all(|digit| digit.is_ascii_hexdigit()) {
            return Err(not());
        }
        let value = u32::from_str_radix(digits, 16).map_err(|_| not())?;
        match digits.len() {
            6 => Ok(Self::new(value)),
            3 => {
                let double = |nibble: u32| nibble << 4 | nibble;
                Ok(Self::new(
                    double(value >> 8 & 0xf) << 16
                        | double(value >> 4 & 0xf) << 8
                        | double(value & 0xf),
                ))
            }
            _ => Err(not()),
        }
    }
}

/// Why a look was not taken: each one's `Display` is the words the Settings
/// sheet's status line says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// What was typed for a colour is not `#rrggbb`.
    NotAColour(String),
    /// A background no text can reach 7:1 on in this mode: `dark` is the mode.
    Background { dark: bool },
    /// Text that is not a theme this Lulu can read: no `lulu-theme-v1:`
    /// prefix, not JSON, a key or a preset it does not know.
    NotATheme,
    /// A theme of a later version of the text form.
    NewerTheme(u32),
    /// Text over 2,048 bytes, which no theme is.
    TooLong,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAColour(text) => {
                let shown: String = text.chars().take(24).collect();
                let more = if shown.len() < text.len() { "…" } else { "" };
                write!(f, "`{shown}{more}` is not a colour: write it as #rrggbb.")
            }
            Self::Background { dark: true } => f.write_str(
                "That background is too light for dark mode: white text must reach 7:1 on it. \
                 Choose a darker one, or set it under light mode.",
            ),
            Self::Background { dark: false } => f.write_str(
                "That background is too dark for light mode: black text must reach 7:1 on it. \
                 Choose a lighter one, or set it under dark mode.",
            ),
            Self::NotATheme => f.write_str("That is not a Lulu theme."),
            Self::NewerTheme(u32::MAX) => {
                f.write_str("That theme is from a newer Lulu. Update Lulu to use it.")
            }
            Self::NewerTheme(version) => write!(
                f,
                "That theme is from a newer Lulu (theme version {version}). Update Lulu to use it."
            ),
            Self::TooLong => f.write_str("That is too long to be a Lulu theme."),
        }
    }
}

impl std::error::Error for Refusal {}

/// The person's adjustments to one colour mode of a preset; unset keeps the
/// preset's own colour. Only a value that differs from the preset's is held.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Adjust {
    /// Links, the send button, the meter.
    pub accent: Option<Hex>,
    /// The colour behind the app's content.
    pub background: Option<Hex>,
    /// The main text colour.
    pub foreground: Option<Hex>,
}

/// `#rrggbb`, in lower case.
impl fmt::Display for Hex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:06x}", self.0)
    }
}

/// The nineteen colours a preset gives for one mode, the rows of `app.md` §4's
/// table that a palette holds (`mode_bypass` is its own role, though a preset
/// gives it `err`'s value). The rest of a set, its tints, follows from these
/// by one rule ([`Tokens::made`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub bg: Hex,
    pub sunk: Hex,
    pub surface: Hex,
    pub line: Hex,
    pub text: Hex,
    pub muted: Hex,
    pub hint: Hex,
    pub accent: Hex,
    pub glint: Hex,
    pub ok: Hex,
    pub warn: Hex,
    pub err: Hex,
    pub ahead: Hex,
    pub mode_manual: Hex,
    pub mode_auto: Hex,
    pub mode_bypass: Hex,
    pub tag_path: Hex,
    pub chip_image: Hex,
    pub chip_paste: Hex,
}

/// The design's colour tokens for one mode (`app.md` §4).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tokens {
    /// The window and the transcript.
    pub bg: Hsla,
    /// The sidebar, the pane, a window's title bar.
    pub sunk: Hsla,
    /// A card, the composer, a popover, inputs, fenced code.
    pub surface: Hsla,
    /// The focused row, hover, the focused choice, the pressed fact.
    pub raised: Hsla,
    /// Every 1 px border, the meter's empty cells.
    pub line: Hsla,
    /// Labels, typed text, keys.
    pub text: Hsla,
    /// Paths, descriptions, notices, summaries, inactive tabs.
    pub muted: Hsla,
    /// Meta on the right, placeholders, group headings; the border of the
    /// one box that has the keyboard.
    pub hint: Hsla,
    /// Lulu orange: the meter, the primary button, the current session's
    /// bar, your message's bar.
    pub accent: Hsla,
    /// Inline code, search matches.
    pub accent_soft: Hsla,
    /// The light that crosses the live line's word.
    pub glint: Hsla,
    /// Done.
    pub ok: Hsla,
    /// Needs attention; a session waiting on you.
    pub warn: Hsla,
    /// Failed.
    pub err: Hsla,
    /// A folder that is clean with commits not yet pushed: the git icon in a
    /// session's row.
    pub ahead: Hsla,
    /// The `manual` permission mode's icon and word.
    pub mode_manual: Hsla,
    /// The `auto` permission mode's icon and word.
    pub mode_auto: Hsla,
    /// The `bypass` permission mode's icon and word.
    pub mode_bypass: Hsla,
    /// A typed path.
    pub tag_path: Hsla,
    /// An image chip.
    pub chip_image: Hsla,
    /// A paste chip.
    pub chip_paste: Hsla,
    /// An added row's tint.
    pub diff_add: Hsla,
    /// A removed row's tint.
    pub diff_remove: Hsla,
    /// An added word's tint and the added sign cell.
    pub sign_add: Hsla,
    /// A removed word's tint and the removed sign cell.
    pub sign_remove: Hsla,
    /// What a palette dims the window with.
    pub scrim: Hsla,
    /// The shadow under a palette.
    pub shadow: Hsla,
    /// Whether this is the dark set.
    pub dark: bool,
    /// How large the window's text is; every slot, row and control follows
    /// it ([`TextSize`]).
    pub size: TextSize,
}

/// `color` at `share` of its opacity: `app.md` §4's "white 8%", "accent 16%".
fn at(color: Hsla, share: f32) -> Hsla {
    color.opacity(share)
}

/// How strong a ghost is: a part drawn quiet until it is needed (`app.md`
/// §16, the timeline under two turns).
pub const GHOST: f32 = 0.45;

/// `element` as a ghost: at [`GHOST`], whole again under the pointer.
pub fn ghost<E: gpui_kit::InteractiveElement + Styled>(element: E) -> E {
    element.opacity(GHOST).hover(|whole| whole.opacity(1.))
}

/// `element` dimmed at [`GHOST`] for good, as a control that cannot be used
/// yet is: no hover brings it back.
pub fn dimmed<E: Styled>(element: E) -> E {
    element.opacity(GHOST)
}

impl Tokens {
    /// How many colours [`Self::tint`] chooses from.
    pub const TINTS: usize = 8;

    /// The `n`th of a few theme colours a plugin's tile can take (`n` wraps).
    pub fn tint(&self, n: usize) -> Hsla {
        [
            self.accent,
            self.ok,
            self.warn,
            self.mode_auto,
            self.ahead,
            self.chip_paste,
            self.tag_path,
            self.mode_manual,
        ][n % Self::TINTS]
    }

    /// `paint` washed to a tile's or a badge's fill.
    pub fn wash(&self, paint: Hsla) -> Hsla {
        at(paint, 0.15)
    }

    /// `paint` at a Trace node's tile tint (14 %): the tile behind the kind's
    /// icon, and the small node of a wait.
    pub fn tile_fill(&self, paint: Hsla) -> Hsla {
        at(paint, 0.14)
    }

    /// The edges of the Trace view at rest: `hint` at 55 %, quieter than a
    /// word and clearer than a rule.
    pub fn trace_edge(&self) -> Hsla {
        at(self.hint, 0.55)
    }

    /// The dashed border of a turn's frame in the Trace view: `hint` at 70 %
    /// on the light ground and 55 % on the dark, so it reads as a frame in
    /// both (`line` vanishes into the light ground).
    pub fn trace_frame(&self) -> Hsla {
        at(self.hint, if self.dark { 0.55 } else { 0.7 })
    }

    /// A request's time before it wrote, in the Trace view's lanes: `ahead`
    /// at 45 %, the lighter of a model bar's two tones.
    pub fn trace_thinking(&self) -> Hsla {
        at(self.ahead, 0.45)
    }

    /// `paint` as the rim of a small node of the Trace view (a wait), at
    /// 55 %.
    pub fn rim(&self, paint: Hsla) -> Hsla {
        at(paint, 0.55)
    }

    /// A dot of the turn rail near an open end of its window, `step` dots
    /// from that end (0 the end itself): `paint` at 25 %, 50 % and 75 %, so
    /// the rail reads as going on past what it shows. Stepped, never drawn
    /// on a frame of its own.
    pub fn rail_fade(&self, paint: Hsla, step: usize) -> Hsla {
        const FADES: [f32; 3] = [0.25, 0.5, 0.75];
        FADES.get(step).map_or(paint, |share| at(paint, *share))
    }

    /// The window's colour over the accent, under the pointer.
    pub fn on_accent_hover(&self) -> Hsla {
        at(self.bg, 0.14)
    }

    /// The window's colour as a rule across the accent.
    pub fn on_accent_rule(&self) -> Hsla {
        at(self.bg, 0.35)
    }

    /// The dark set of Lulu's own preset, the first.
    pub fn dark() -> Self {
        presets::tokens(ThemePreset::Lulu, true)
    }

    /// The light set of Lulu's own preset.
    pub fn light() -> Self {
        presets::tokens(ThemePreset::Lulu, false)
    }

    /// The set a preset's `palette` gives in one mode, at the default text
    /// size ([`Look`] sets the size it holds), with the tints every
    /// preset has by the same rule (§4): `raised` is white 8% (dark) or black
    /// 6%, `accent_soft` the accent at 16% or 12%, the diff and sign tints
    /// `ok` and `err` at 12% and 32% or 10% and 28%, the scrim black 35% or
    /// 20% and the shadow black 45% or 18%.
    pub fn made(dark: bool, palette: &Palette) -> Self {
        let pick = |in_dark: f32, in_light: f32| if dark { in_dark } else { in_light };
        let ink: Hsla = Hex::new(if dark { 0xff_ffff } else { 0 }).colour();
        let black: Hsla = Hex::new(0).colour();
        let (accent, ok, err) = (
            palette.accent.colour(),
            palette.ok.colour(),
            palette.err.colour(),
        );
        Self {
            bg: palette.bg.colour(),
            sunk: palette.sunk.colour(),
            surface: palette.surface.colour(),
            raised: at(ink, pick(0.08, 0.06)),
            line: palette.line.colour(),
            text: palette.text.colour(),
            muted: palette.muted.colour(),
            hint: palette.hint.colour(),
            accent,
            accent_soft: at(accent, pick(0.16, 0.12)),
            glint: palette.glint.colour(),
            ok,
            warn: palette.warn.colour(),
            err,
            ahead: palette.ahead.colour(),
            mode_manual: palette.mode_manual.colour(),
            mode_auto: palette.mode_auto.colour(),
            mode_bypass: palette.mode_bypass.colour(),
            tag_path: palette.tag_path.colour(),
            chip_image: palette.chip_image.colour(),
            chip_paste: palette.chip_paste.colour(),
            diff_add: at(ok, pick(0.12, 0.10)),
            diff_remove: at(err, pick(0.12, 0.10)),
            sign_add: at(ok, pick(0.32, 0.28)),
            sign_remove: at(err, pick(0.32, 0.28)),
            scrim: at(black, pick(0.35, 0.2)),
            shadow: at(black, pick(0.45, 0.18)),
            dark,
            size: TextSize::DEFAULT,
        }
    }

    /// The shadow under a popover (§4): the darkest ground at 45 %, in the
    /// light theme the text colour at 18 %.
    pub fn shadow(&self) -> Hsla {
        if self.dark {
            at(self.sunk, 0.45)
        } else {
            at(self.text, 0.18)
        }
    }

    /// Nothing at all: a box with no fill.
    pub fn clear(&self) -> Hsla {
        at(self.bg, 0.)
    }

    /// The band of the running line over the content while a turn runs
    /// (`app.md` §7), as the four two-stop pieces it is painted with, left to
    /// right: `accent` rising from nothing, to `glint` at its heart, back to
    /// `accent`, and falling to nothing again. Where each piece starts and
    /// ends is the line's geometry (`views::run_line`).
    pub fn running_band(&self) -> [Background; 4] {
        let none = at(self.accent, 0.);
        let piece = |from: Hsla, to: Hsla| {
            linear_gradient(90., linear_color_stop(from, 0.), linear_color_stop(to, 1.))
        };
        [
            piece(none, self.accent),
            piece(self.accent, self.glint),
            piece(self.glint, self.accent),
            piece(self.accent, none),
        ]
    }

    /// The running line held still (a held clock, less motion asked for, a
    /// window behind another): full width, `accent` mixed at 45 % onto the
    /// strip's ground (`bg`), opaque, so it reads as one colour over the rule
    /// and over the row above it.
    pub fn still_line(&self) -> Hsla {
        derive::mix(self.bg, self.accent, 0.45)
    }

    /// The fade at the transcript's foot while the reader is above the end:
    /// clear at its top, the window's colour at its foot, at `shown` of its
    /// strength as it comes and goes.
    pub fn fade_down(&self, shown: f32) -> Background {
        linear_gradient(
            180.,
            linear_color_stop(self.clear(), 0.),
            linear_color_stop(at(self.bg, shown.clamp(0., 1.)), 1.),
        )
    }
}

/// What a token is for (`app.md` §4's Role column): a view, an icon or a test
/// names the role, and the theme in force gives it its colour, so the same
/// role is the same thing in dark and light. Two roles may share a value (the
/// `bypass` mode and `err` are both red) and stay two roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Bg,
    Sunk,
    Surface,
    Raised,
    Line,
    Text,
    Muted,
    Hint,
    Accent,
    AccentSoft,
    Glint,
    Ok,
    Warn,
    Err,
    Ahead,
    ModeManual,
    ModeAuto,
    ModeBypass,
    TagPath,
    ChipImage,
    ChipPaste,
}

impl Role {
    /// Every role, in §4's order.
    pub const ALL: [Self; 21] = [
        Self::Bg,
        Self::Sunk,
        Self::Surface,
        Self::Raised,
        Self::Line,
        Self::Text,
        Self::Muted,
        Self::Hint,
        Self::Accent,
        Self::AccentSoft,
        Self::Glint,
        Self::Ok,
        Self::Warn,
        Self::Err,
        Self::Ahead,
        Self::ModeManual,
        Self::ModeAuto,
        Self::ModeBypass,
        Self::TagPath,
        Self::ChipImage,
        Self::ChipPaste,
    ];
}

impl Tokens {
    /// The colour of `role` in this set.
    #[must_use]
    pub fn of(&self, role: Role) -> Colour {
        match role {
            Role::Bg => self.bg,
            Role::Sunk => self.sunk,
            Role::Surface => self.surface,
            Role::Raised => self.raised,
            Role::Line => self.line,
            Role::Text => self.text,
            Role::Muted => self.muted,
            Role::Hint => self.hint,
            Role::Accent => self.accent,
            Role::AccentSoft => self.accent_soft,
            Role::Glint => self.glint,
            Role::Ok => self.ok,
            Role::Warn => self.warn,
            Role::Err => self.err,
            Role::Ahead => self.ahead,
            Role::ModeManual => self.mode_manual,
            Role::ModeAuto => self.mode_auto,
            Role::ModeBypass => self.mode_bypass,
            Role::TagPath => self.tag_path,
            Role::ChipImage => self.chip_image,
            Role::ChipPaste => self.chip_paste,
        }
    }
}

impl Global for Tokens {}

/// The token set in force.
pub fn tokens(cx: &App) -> &Tokens {
    cx.global::<Tokens>()
}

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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn text_width(text: &str, slot: Slot, t: &Tokens, window: &Window, cx: &App) -> f32 {
    text_width_in(text, slot, false, t, window, cx)
}

/// [`text_width`] in [`STRONG`] when `strong`: a label that turns strong when
/// it is the one in force is held to the room it takes then.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn text_width_in(
    text: &str,
    slot: Slot,
    strong: bool,
    t: &Tokens,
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
        color: t.text,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(
            SharedString::from(text.to_string()),
            px(slot.size_at(t.size)),
            &[run],
            None,
        )
        .width
        .as_f32()
}

/// The height of a line `editor` last laid its text out with, in pixels, once
/// it has drawn: it follows the text style the editor is drawn in, so a test
/// reads it (through `Workspace::composer_row_height`) to see the editor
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
/// Mono the face of code, and a piece of text is one of these slots, each a
/// size with its line. A view asks for a slot ([`Type`]) and never writes a
/// size; a test below fails on one written anywhere else.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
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
        let ui = Slot::Ui.size_at(self);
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

impl Slot {
    /// Every slot, largest first.
    pub const ALL: [Slot; 6] = [
        Slot::Title,
        Slot::Heading,
        Slot::Filter,
        Slot::Body,
        Slot::Ui,
        Slot::Meta,
    ];

    /// The slot's size and line at the default text size.
    const fn base(self) -> (i32, i32) {
        match self {
            Slot::Title => (18, 24),
            Slot::Heading => (16, 22),
            Slot::Filter => (15, 20),
            Slot::Body => (14, 22),
            Slot::Ui => (13, 20),
            Slot::Meta => (12, 16),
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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn slot(self, slot: Slot, t: &Tokens) -> Self {
        self.text_size(px(slot.size_at(t.size)))
            .line_height(px(slot.line_at(t.size)))
    }

    /// Geist Mono (`mono`, from [`mono`]) at `slot`'s code size, on its line,
    /// at the text size in force: a path, a command, a diff, a hash, a model
    /// id.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn code(self, slot: Slot, t: &Tokens, mono: impl Into<SharedString>) -> Self {
        self.font_family(mono)
            .text_size(px(slot.code_size_at(t.size)))
            .line_height(px(slot.line_at(t.size)))
    }

    /// Inter named (`sans`, from [`sans`]) at `slot`, inside a code island
    /// that would otherwise hand its face down: a code block's language label.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn sans(self, slot: Slot, t: &Tokens, sans: impl Into<SharedString>) -> Self {
        self.font_family(sans).slot(slot, t)
    }

    /// The text of a drawing that stays one size at every text size: a
    /// preset's `Aa` chip, `Meta` at the default.
    fn swatch(self) -> Self {
        self.text_size(px(Slot::Meta.size_at(TextSize::DEFAULT)))
            .line_height(px(Slot::Meta.line_at(TextSize::DEFAULT)))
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

/// The spacing scale (`app.md` §4): the vertical rhythm of the window on a
/// 4 px grid. A row the pointer picks is one height everywhere, a control
/// another, and the space between sections, between a heading and its rows,
/// and inside a panel's edge is one of five steps. Inside a row, the gap
/// between an icon and its word may still be 6 or 10.
pub mod space {
    use super::TextSize;

    /// Between an icon and its word, under a heading.
    pub const XS: f32 = 4.;
    /// Between a row's parts; a tab's padding; a menu's inner inset.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub const S: f32 = 8.;
    /// A row's side padding; a heading's room above its rows.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub const M: f32 = 12.;
    /// A panel's inset: the sidebar's, the pane's, a popover's, a sheet's.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub const L: f32 = 16.;
    /// Between sections; a page's padding.
    pub const XL: f32 = 24.;
    /// A row the pointer picks: a session, a file, a setting, a menu item. It
    /// keeps its 32 px up to the default text size and grows 2 px for each
    /// pixel of text size above it, as the line inside it does.
    #[must_use]
    pub const fn row(size: TextSize) -> f32 {
        32. + 2. * size.over_default() as f32
    }

    /// A control: a button with words, a toolbar's button with words, a fold
    /// row, a search field (an icon-only button holds no text and stays
    /// 28 px). 28 px up to the default text size, then 2 px more for each pixel above.
    #[must_use]
    pub const fn control(size: TextSize) -> f32 {
        28. + 2. * size.over_default() as f32
    }

    /// A small box that holds one line of `Ui` text: the strip's title and
    /// folder, a session's rename field. 24 px up to the default text size,
    /// then 2 px more for each pixel above, so its line never clips.
    #[must_use]
    pub const fn compact(size: TextSize) -> f32 {
        24. + 2. * size.over_default() as f32
    }
}

/// The gap between an answer's blocks.
const BLOCK_GAP: f32 = 10.;

/// A Markdown heading's size by level (§9.8): h1 `Title`, h2 `Heading`, and
/// h3 and everything below it the body's size, set apart by weight and the
/// space around it, at `size`.
fn heading_size(level: u8, size: TextSize) -> Pixels {
    px(match level {
        1 => Slot::Title.size_at(size),
        2 => Slot::Heading.size_at(size),
        _ => Slot::Body.size_at(size),
    })
}

/// How an answer's Markdown looks (§9.8): the heading scale, a 10 px gap
/// between blocks, inline code on `raised` in `text`, fenced code in `surface`
/// with a `line` border and the syntax colours of the tokens, tables with
/// `line` borders under a `hint` header. Links, rules, quote bars and the
/// colour of the body come from the theme (`theme_config`).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn text_view_style(cx: &App) -> TextViewStyle {
    let t = tokens(cx);
    let code_block = StyleRefinement::default()
        .bg(t.surface)
        .border_1()
        .border_color(t.line)
        .rounded(px(8.))
        .code(Slot::Body, t, mono(cx));
    let table = StyleRefinement::default()
        .border_1()
        .border_color(t.line)
        .rounded(px(8.));
    let table_head = StyleRefinement::default().text_color(t.hint);
    // A gap is in rems, and the window's rem is the theme's font size.
    let rem = rem(cx);
    TextViewStyle {
        highlight_theme: highlight_theme(cx),
        is_dark: t.dark,
        ..TextViewStyle::default()
    }
    .paragraph_gap(rems(BLOCK_GAP / rem))
    .heading_font_size({
        let size = t.size;
        move |level, _| heading_size(level, size)
    })
    .code_block(code_block)
    .table(table)
    .table_head(table_head)
    .inline_code(HighlightStyle {
        color: Some(t.text),
        background_color: Some(t.raised),
        ..HighlightStyle::default()
    })
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn hex(color: Hsla) -> String {
    let Rgba { r, g, b, a } = color.to_rgb();
    let byte = |v: f32| (v * 255.0).round() as u8;
    if a >= 0.999 {
        format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
    } else {
        format!(
            "#{:02x}{:02x}{:02x}{:02x}",
            byte(r),
            byte(g),
            byte(b),
            byte(a)
        )
    }
}

/// gpui-kit's theme JSON for one token set: every colour a library widget
/// draws, from the tokens.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn theme_config(name: &str, t: &Tokens, font: &str, mono: &str) -> serde_json::Value {
    let clear = hex(t.clear());
    json!({
        "name": name,
        "mode": if t.dark { "dark" } else { "light" },
        "font.size": t.size.rem(),
        "font.family": font,
        "mono_font.family": mono,
        "mono_font.size": Slot::Ui.code_size_at(t.size),
        "radius": 6,
        "radius.lg": 10,
        "shadow": false,
        "colors": {
            "background": hex(t.bg),
            "foreground": hex(t.text),
            "border": hex(t.line),
            "input.border": hex(t.line),
            "ring": hex(t.hint),
            "caret": hex(t.accent),
            "selection.background": hex(t.accent_soft),
            "muted.background": hex(t.sunk),
            "muted.foreground": hex(t.muted),
            "accent.background": hex(t.raised),
            "accent.foreground": hex(t.text),
            "primary.background": hex(t.accent),
            "primary.foreground": hex(t.bg),
            "primary.hover.background": hex(t.accent),
            "primary.active.background": hex(t.accent),
            "secondary.background": hex(t.surface),
            "secondary.foreground": hex(t.text),
            "secondary.hover.background": hex(t.raised),
            "secondary.active.background": hex(t.raised),
            "button.background": hex(t.surface),
            "button.foreground": hex(t.text),
            "button.hover.background": hex(t.raised),
            "button.active.background": hex(t.raised),
            "sidebar.background": hex(t.sunk),
            "sidebar.foreground": hex(t.text),
            "sidebar.border": hex(t.line),
            "sidebar.accent.background": hex(t.raised),
            "sidebar.accent.foreground": hex(t.text),
            "sidebar.primary.background": hex(t.accent),
            "sidebar.primary.foreground": hex(t.bg),
            "title_bar.background": hex(t.sunk),
            "title_bar.border": hex(t.line),
            "list.background": hex(t.bg),
            "list.hover.background": hex(t.raised),
            "list.active.background": hex(t.raised),
            "list.active.border": hex(t.line),
            "popover.background": hex(t.surface),
            "popover.foreground": hex(t.text),
            "tab_bar.background": hex(t.sunk),
            "tab.background": clear,
            "tab.foreground": hex(t.muted),
            "tab.active.background": hex(t.bg),
            "tab.active.foreground": hex(t.text),
            "danger.background": hex(t.err),
            "danger.foreground": hex(t.bg),
            "success.background": hex(t.ok),
            "warning.background": hex(t.warn),
            "link": hex(t.accent),
            "scrollbar.background": clear,
            "scrollbar.thumb.background": hex(t.line),
            "scrollbar.thumb.hover.background": hex(t.hint),
            "switch.background": hex(t.line),
            "skeleton.background": hex(t.surface),
            "table.background": hex(t.bg),
            "table.head.background": hex(t.sunk),
            "table.active.background": hex(t.raised),
            "table.hover.background": hex(t.raised),
            "table.row.border": hex(t.line),
            "window.border": hex(t.line),
        },
        // Fenced code in an answer (`TextView`) and, later, the diffs: the
        // highlighter's colours from the tokens (`syn_*`, §4), so it never
        // falls back to gpui-component's own palette.
        "highlight": {
            "editor.foreground": hex(t.text),
            "editor.background": hex(t.surface),
            "editor.active_line.background": hex(t.raised),
            "editor.line_number": hex(t.hint),
            "editor.active_line_number": hex(t.muted),
            "editor.invisible": hex(t.line),
            "syntax": {
                "keyword": { "color": hex(t.accent) },
                "string": { "color": hex(t.chip_paste) },
                "string.escape": { "color": hex(t.chip_paste) },
                "number": { "color": hex(t.chip_image) },
                "boolean": { "color": hex(t.chip_image) },
                "constant": { "color": hex(t.chip_image) },
                "type": { "color": hex(t.tag_path) },
                "function": { "color": hex(t.text) },
                "property": { "color": hex(t.text) },
                "punctuation": { "color": hex(t.muted) },
                "comment": { "color": hex(t.hint), "font_style": "italic" },
            }
        }
    })
}

/// The embedded faces (`app.md` §4: Inter for the window, Geist Mono for
/// code), Regular and Medium of each, both under the SIL Open Font License
/// 1.1 (the texts sit next to the files in `assets/fonts/`). Embedded, as
/// Coco embeds them, so every Mac draws the same and no system face is
/// assumed.
const BUNDLED_FONTS: &[&[u8]] = &[
    include_bytes!("../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../assets/fonts/GeistMono-Regular.ttf"),
    include_bytes!("../assets/fonts/GeistMono-Medium.ttf"),
];
const UI_FONT: &str = "Inter";
const MONO_FONT: &str = "Geist Mono";

/// The font family GPUI calls the system's interface font.
const SYSTEM_FONT: &str = ".SystemUIFont";

/// What `app.appearance.font` says for [`Font::System`].
const SYSTEM_FONT_SETTING: &str = "system";

/// The window's face (`app.appearance.font`): Inter, the system's, or an
/// installed family. Code stays in Geist Mono.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum Font {
    /// The embedded Inter, unless the person chose another.
    #[default]
    Inter,
    /// The system's interface font.
    System,
    /// An installed family, by name.
    Family(SharedString),
}

impl Font {
    /// The family name GPUI draws with.
    #[must_use]
    pub fn family(&self) -> &str {
        match self {
            Self::Inter => UI_FONT,
            Self::System => SYSTEM_FONT,
            Self::Family(name) => name,
        }
    }
}

/// What Settings › Appearance holds: the colour preset, the person's
/// adjustments to its colours in each mode, the window's face and how large
/// its text is. It is only ever built valid, and kept as a global; [`apply`] puts a new one in force.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Look {
    preset: ThemePreset,
    font: Font,
    /// A family the config names that was not installed at start: Inter is
    /// drawn, and the name is written back with the next change until
    /// another font is chosen.
    unresolved: Option<String>,
    /// How large the window's text is. Not a colour: a preset, a reset and an
    /// import never change it, and the theme line never carries it.
    size: TextSize,
    dark: Adjust,
    light: Adjust,
}

impl Global for Look {}

/// A colour of a look as the page shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    /// The colour in force.
    pub colour: Hex,
    /// Whether a colour the person gave was stepped to read, so the colour in
    /// force is not what they typed: the field's dot shows the colour drawn.
    pub stepped: bool,
}

/// The three colours a person adjusts, as the mode on show draws them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Drawn {
    /// The accent.
    pub accent: Shown,
    /// The background; used as given, never stepped.
    pub background: Shown,
    /// The foreground, which is the set's `text`.
    pub foreground: Shown,
}

impl Look {
    /// `preset`'s own colours in Inter at the default text size: a start
    /// over, nothing adjusted.
    #[must_use]
    pub fn of(preset: ThemePreset) -> Self {
        Self {
            preset,
            ..Self::default()
        }
    }

    /// The same look in `font`.
    #[must_use]
    pub fn with_font(self, font: Font) -> Self {
        Self {
            font,
            unresolved: None,
            ..self
        }
    }

    /// The same look at `size`.
    #[must_use]
    pub fn with_size(self, size: TextSize) -> Self {
        Self { size, ..self }
    }

    /// Start over on `preset`: its own colours in both modes, every
    /// adjustment cleared, the font and the text size kept.
    #[must_use]
    pub fn with_preset(self, preset: ThemePreset) -> Self {
        Self {
            font: self.font,
            unresolved: self.unresolved,
            size: self.size,
            ..Self::of(preset)
        }
    }

    /// The same preset with every adjustment cleared, the font and the text
    /// size kept.
    #[must_use]
    pub fn cleared(self) -> Self {
        let preset = self.preset;
        self.with_preset(preset)
    }

    /// The colour preset.
    #[must_use]
    pub fn preset(&self) -> ThemePreset {
        self.preset
    }

    /// The window's face.
    #[must_use]
    pub fn font(&self) -> &Font {
        &self.font
    }

    /// How large the window's text is.
    #[must_use]
    pub fn size(&self) -> TextSize {
        self.size
    }

    /// What is adjusted in one mode.
    #[must_use]
    pub fn adjustment(&self, dark: bool) -> &Adjust {
        if dark {
            &self.dark
        } else {
            &self.light
        }
    }

    /// Whether any colour of either mode is adjusted: what Reset puts back.
    #[must_use]
    pub fn is_adjusted(&self) -> bool {
        self.dark != Adjust::default() || self.light != Adjust::default()
    }

    /// `change` made to the adjustments of one mode.
    fn adjust(mut self, dark: bool, change: impl FnOnce(&mut Adjust, &Palette)) -> Self {
        let own = presets::palette(self.preset, dark);
        let adjust = if dark {
            &mut self.dark
        } else {
            &mut self.light
        };
        change(adjust, &own);
        self
    }

    /// The accent in one mode: `None`, or a value equal to the preset's own,
    /// leaves the preset's. The accent is never refused: it is stepped
    /// to read ([`derive::legible_on`]).
    #[must_use]
    pub fn with_accent(self, dark: bool, accent: Option<Hex>) -> Self {
        self.adjust(dark, |adjust, own| {
            adjust.accent = accent.filter(|accent| *accent != own.accent);
        })
    }

    /// The foreground (the text colour) in one mode, as [`Self::with_accent`].
    #[must_use]
    pub fn with_foreground(self, dark: bool, foreground: Option<Hex>) -> Self {
        self.adjust(dark, |adjust, own| {
            adjust.foreground = foreground.filter(|foreground| *foreground != own.text);
        })
    }

    /// The background in one mode, as [`Self::with_accent`], but refused when
    /// the mode cannot serve it ([`derive::serves`]): the one colour whose
    /// contrast is a refusal.
    pub fn with_background(self, dark: bool, background: Option<Hex>) -> Result<Self, Refusal> {
        if background.is_some_and(|background| !derive::serves(background, dark)) {
            return Err(Refusal::Background { dark });
        }
        Ok(self.adjust(dark, |adjust, own| {
            adjust.background = background.filter(|background| *background != own.bg);
        }))
    }

    /// One of the preset's named accents, in both modes.
    #[must_use]
    pub fn with_named_accent(self, accent: &presets::Accent) -> Self {
        self.with_accent(true, Some(accent.dark))
            .with_accent(false, Some(accent.light))
    }

    /// The palette this look draws in one mode.
    fn palette(&self, dark: bool) -> Palette {
        derive::adjusted(
            &presets::palette(self.preset, dark),
            self.adjustment(dark),
            dark,
        )
    }

    /// The token set this look draws in one mode: the preset's table verbatim
    /// where that mode has no adjustment, else [`derive::adjusted`] of it, at
    /// the look's text size.
    #[must_use]
    pub fn tokens(&self, dark: bool) -> Tokens {
        Tokens {
            size: self.size,
            ..Tokens::made(dark, &self.palette(dark))
        }
    }

    /// The three adjustable colours as one mode draws them, and whether each
    /// was stepped from what the person gave.
    #[must_use]
    pub fn drawn(&self, dark: bool) -> Drawn {
        let palette = self.palette(dark);
        let adjust = self.adjustment(dark);
        let shown = |given: Option<Hex>, drawn: Hex| Shown {
            colour: drawn,
            stepped: given.is_some_and(|given| given != drawn),
        };
        Drawn {
            accent: shown(adjust.accent, palette.accent),
            background: shown(None, palette.bg),
            foreground: shown(adjust.foreground, palette.text),
        }
    }

    /// The look `settings` (`app.appearance`) describe, and what was left
    /// out of it, each as a sentence for the log: a font that `installed`
    /// does not find, a colour that is not `#rrggbb` and a background its mode
    /// refuses are dropped, and the preset's own stands. A text size outside
    /// [`TextSize::RANGE`] is taken as the nearest bound. Unset is the default
    /// look.
    #[must_use]
    pub fn read(
        settings: Option<&AppearanceSettings>,
        installed: impl Fn(&str) -> bool,
    ) -> (Self, Vec<String>) {
        let Some(settings) = settings else {
            return (Self::default(), Vec::new());
        };
        let mut left_out = Vec::new();
        let mut unresolved = None;
        let font = match settings.font.as_deref().map(str::trim) {
            None | Some("") => Font::Inter,
            Some(SYSTEM_FONT_SETTING) => Font::System,
            Some(name) if name == UI_FONT => Font::Inter,
            Some(name) if installed(name) => Font::Family(name.to_string().into()),
            Some(name) => {
                left_out.push(format!(
                    "app.appearance.font: `{name}` is not installed, so {UI_FONT} is used"
                ));
                unresolved = Some(name.to_string());
                Font::Inter
            }
        };
        let size = match settings.font_size {
            None => TextSize::DEFAULT,
            Some(px) => {
                let size = TextSize::clamped(px);
                if size.px() != px {
                    left_out.push(format!(
                        "app.appearance.font_size: {px} is outside {} to {}, so {} is used",
                        TextSize::MIN.px(),
                        TextSize::MAX.px(),
                        size.px()
                    ));
                }
                size
            }
        };
        let mut look = Self::of(settings.preset.unwrap_or_default())
            .with_font(font)
            .with_size(size);
        look.unresolved = unresolved;
        for (dark, mode, colours) in [
            (true, "dark", &settings.dark),
            (false, "light", &settings.light),
        ] {
            for (key, text) in [
                ("accent", &colours.accent),
                ("background", &colours.background),
                ("foreground", &colours.foreground),
            ] {
                let Some(text) = text else { continue };
                let taken = Hex::read(text).and_then(|hex| match key {
                    "accent" => Ok(look.clone().with_accent(dark, Some(hex))),
                    "background" => look.clone().with_background(dark, Some(hex)),
                    _ => Ok(look.clone().with_foreground(dark, Some(hex))),
                });
                match taken {
                    Ok(taken) => look = taken,
                    Err(refusal) => left_out.push(format!(
                        "app.appearance.{mode}.{key}: {refusal} The preset's colour is used."
                    )),
                }
            }
        }
        (look, left_out)
    }

    /// What the config holds for this look: [`Self::read`]'s inverse, and
    /// nothing at all for the default look.
    #[must_use]
    pub fn settings(&self) -> Option<AppearanceSettings> {
        let font = match &self.font {
            Font::Inter => self.unresolved.clone(),
            Font::System => Some(SYSTEM_FONT_SETTING.to_string()),
            Font::Family(name) => Some(name.to_string()),
        };
        let colours = |adjust: &Adjust| ColourSettings {
            accent: adjust.accent.map(|hex| hex.to_string()),
            background: adjust.background.map(|hex| hex.to_string()),
            foreground: adjust.foreground.map(|hex| hex.to_string()),
        };
        let settings = AppearanceSettings {
            preset: (self.preset != ThemePreset::default()).then_some(self.preset),
            font,
            font_size: (!self.size.is_default()).then(|| self.size.px()),
            dark: colours(&self.dark),
            light: colours(&self.light),
        };
        (settings != AppearanceSettings::default()).then_some(settings)
    }
}

/// The look in force.
pub fn look(cx: &App) -> &Look {
    cx.global::<Look>()
}

/// Whether the family `name` is installed, or embedded, on this machine.
#[must_use]
pub fn font_installed(name: &str, cx: &App) -> bool {
    let text = cx.text_system();
    text.get_font_for_id(text.resolve_font(&gpui_kit::font(name.to_string())))
        .is_some_and(|font| font.family.as_ref() == name)
}

/// The installed families, as [`fonts`] read them.
struct Families(Vec<SharedString>);

impl Global for Families {}

/// The families installed on this machine, and the embedded ones: the names
/// the font select lists, sorted without regard to case, the system's hidden
/// faces (a name that starts with `.`) left out. The text system is asked the
/// first time only (about 100 ms on macOS), when the Appearance page first
/// draws and never at boot; the answer is kept.
pub fn fonts(cx: &mut App) -> Vec<SharedString> {
    if let Some(Families(found)) = cx.try_global::<Families>() {
        return found.clone();
    }
    let mut found: Vec<SharedString> = cx
        .text_system()
        .all_font_names()
        .into_iter()
        .filter(|name| !name.starts_with('.') && !name.is_empty())
        .map(SharedString::from)
        .collect();
    found.sort_by_key(|name| name.to_lowercase());
    found.dedup();
    cx.set_global(Families(found.clone()));
    found
}

/// Register the embedded faces and put the default look in force, dark.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn install(cx: &mut App) {
    if let Err(e) = cx
        .text_system()
        .add_fonts(BUNDLED_FONTS.iter().map(|b| Cow::Borrowed(*b)).collect())
    {
        tracing::warn!("the embedded fonts were not registered: {e}");
    }
    cx.set_global(Look::default());
    set_dark(true, None, cx);
}

/// Put `look` in force, in the mode on show, in every window.
pub fn apply(look: Look, window: Option<&mut Window>, cx: &mut App) {
    cx.set_global(look);
    set_dark(tokens(cx).dark, window, cx);
}

/// The theme the person chose (`ui.theme`), kept so that a change of the
/// system's appearance knows whether to follow it.
#[derive(Debug, Clone, Copy)]
struct Chosen(ThemeChoice);

impl Global for Chosen {}

/// Whether the system is in its dark appearance.
#[must_use]
pub fn system_is_dark(appearance: WindowAppearance) -> bool {
    !matches!(
        appearance,
        WindowAppearance::Light | WindowAppearance::VibrantLight
    )
}

/// Whether the window draws dark under `choice` (`ui.theme`), where the
/// system is dark or not: `auto` follows the system.
#[must_use]
pub fn dark_for(choice: ThemeChoice, system_dark: bool) -> bool {
    match choice {
        ThemeChoice::Auto => system_dark,
        ThemeChoice::Dark => true,
        ThemeChoice::Light => false,
    }
}

/// The theme in force by choice: what `ui.theme` says, `auto` until a choice
/// is made.
#[must_use]
pub fn chosen(cx: &App) -> ThemeChoice {
    cx.try_global::<Chosen>()
        .map_or(ThemeChoice::Auto, |chosen| chosen.0)
}

/// Take `choice` (`ui.theme`) as the theme and put its set in force, where
/// the system is in `appearance`.
pub fn choose(
    choice: ThemeChoice,
    appearance: WindowAppearance,
    window: Option<&mut Window>,
    cx: &mut App,
) {
    cx.set_global(Chosen(choice));
    set_dark(dark_for(choice, system_is_dark(appearance)), window, cx);
}

/// The system went to `appearance`: an `auto` theme goes with it (§4), a
/// `dark` or `light` one stays. Whether the windows must draw again.
pub fn follow_system(
    appearance: WindowAppearance,
    window: Option<&mut Window>,
    cx: &mut App,
) -> bool {
    if chosen(cx) != ThemeChoice::Auto {
        return false;
    }
    set_dark(system_is_dark(appearance), window, cx);
    true
}

/// Make `window` follow the system's appearance: when it changes, an `auto`
/// theme goes with it (§4) and every window is drawn again. Registered on the
/// main window, whose closing ends the app.
pub fn watch_system(window: &mut Window) {
    window
        .observe_window_appearance(|window, cx| {
            if follow_system(window.appearance(), Some(window), cx) {
                cx.refresh_windows();
            }
        })
        .detach();
}

/// gpui-kit's theme for the look in one mode, named for the preset.
fn config_of(look: &Look, dark: bool) -> Result<Rc<ThemeConfig>, serde_json::Error> {
    let name = format!(
        "{} {}",
        presets::name(look.preset),
        if dark { "Dark" } else { "Light" }
    );
    let value = theme_config(&name, &look.tokens(dark), look.font.family(), MONO_FONT);
    serde_json::from_value(value).map(Rc::new)
}

/// Put the dark or the light set of the look in force.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn set_dark(dark: bool, window: Option<&mut Window>, cx: &mut App) {
    let look = look(cx).clone();
    cx.set_global(look.tokens(dark));
    // Both modes' themes are rebuilt, so the one that is not on show is the
    // look's too when the system switches. `Theme::change` loads the current
    // mode's even when the mode does not change; the registry, which keeps
    // the first theme registered under a name, is not used.
    match (config_of(&look, true), config_of(&look, false)) {
        (Ok(dark_theme), Ok(light_theme)) => {
            let theme = Theme::global_mut(cx);
            theme.dark_theme = dark_theme;
            theme.light_theme = light_theme;
        }
        (Err(e), _) | (_, Err(e)) => tracing::error!("theme: {e}"),
    }
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        window,
        cx,
    );
    // The box that has the keyboard draws its border in `hint` (§4), not an
    // outer ring; shadows only under popovers, which set their own.
    let theme = Theme::global_mut(cx);
    theme.focus_ring = false;
    theme.shadow = false;
    theme.radius = px(6.);
    theme.radius_lg = px(10.);
    Theme::sync_base(cx);
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::unreadable_literal,
        reason = "each colour reads as `app.md` §4 writes it, `#rrggbb`"
    )]
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

    use std::path::{Path, PathBuf};

    use super::*;

    #[test]
    fn the_tokens_are_the_spec_values() {
        let (dark, light) = (Tokens::dark(), Tokens::light());
        assert_eq!(hex(dark.bg), "#161719");
        assert_eq!(hex(dark.accent), "#ff7033", "Lulu orange");
        assert_eq!(hex(light.accent), "#b63c0a");
        assert_eq!(hex(dark.raised), "#ffffff14", "white 8%");
        assert_eq!(hex(light.raised), "#0000000f", "black 6%");
        assert_eq!(hex(dark.accent_soft), "#ff703329", "accent 16%");
        assert_eq!(hex(light.accent_soft), "#b63c0a1f", "accent 12%");
        assert_eq!(hex(dark.diff_add), "#8fc26b1f", "ok 12%");
        assert_eq!(hex(light.sign_remove), "#d92d2047", "err 28%");
        assert_eq!(hex(dark.ahead), "#a78bfa", "violet, ahead of the remote");
        assert_eq!(hex(light.ahead), "#7c3aed");
        assert_eq!(hex(light.surface), "#ffffff");
        assert_eq!(hex(dark.scrim), "#00000059", "black 35%");
        assert_eq!(hex(light.scrim), "#00000033", "black 20%");
    }

    /// The hue of a token in degrees.
    fn hue(colour: Hsla) -> f32 {
        colour.h * 360.
    }

    /// Whether `degrees` lies in `from..to` (a band across 0° wraps).
    fn within(degrees: f32, from: f32, to: f32) -> bool {
        if from <= to {
            (from..=to).contains(&degrees)
        } else {
            degrees >= from || degrees <= to
        }
    }

    /// Every preset in both modes: the token set it draws.
    fn every_set() -> impl Iterator<Item = (ThemePreset, Tokens)> {
        ThemePreset::ALL.into_iter().flat_map(|preset| {
            [true, false]
                .into_iter()
                .map(move |dark| (preset, presets::tokens(preset, dark)))
        })
    }

    fn mode(t: &Tokens) -> &'static str {
        if t.dark {
            "dark"
        } else {
            "light"
        }
    }

    /// `app.md` §4: a role is one thing in every set. Each colour role keeps
    /// its hue band (what it means: green is done, red failed, amber
    /// attention, blue auto, violet ahead; the accent is orange in Lulu's own
    /// and the preset's identity in the others), the text roles keep their
    /// order of contrast with the ground, and the surfaces keep their order,
    /// so an element painted by role reads the same in dark and light, under
    /// any preset. The bands are as wide as the presets' own colours need and
    /// never overlap where a meaning must stay apart (`ok` and `warn`).
    #[test]
    fn each_role_means_the_same_in_every_set() {
        for (role, from, to) in [
            (Role::Ok, 70., 120.),
            (Role::Warn, 30., 50.),
            (Role::Err, 340., 12.),
            (Role::Ahead, 245., 275.),
            (Role::ModeManual, 65., 120.),
            (Role::ModeAuto, 200., 230.),
            (Role::ModeBypass, 340., 12.),
            (Role::TagPath, 200., 235.),
            (Role::ChipImage, 15., 35.),
            (Role::ChipPaste, 165., 190.),
        ] {
            for (preset, t) in every_set() {
                let degrees = hue(t.of(role));
                assert!(
                    within(degrees, from, to),
                    "{role:?} is {degrees:.0}° in {preset:?} {}, not {from}..{to}",
                    mode(&t)
                );
            }
        }
        // Lulu's own accent is orange; the other presets' is their identity.
        for dark in [true, false] {
            let t = presets::tokens(ThemePreset::Lulu, dark);
            let degrees = hue(t.accent);
            assert!(within(degrees, 10., 30.), "Lulu's accent is {degrees:.0}°");
        }
        for (preset, t) in every_set() {
            let name = format!("{preset:?} {}", mode(&t));
            let away = |role: Role| (t.of(role).l - t.bg.l).abs();
            assert!(
                away(Role::Text) > away(Role::Muted) && away(Role::Muted) > away(Role::Hint),
                "text, muted and hint fade towards the ground in {name}"
            );
            assert!(
                away(Role::Hint) > away(Role::Line),
                "a line is quieter than hint in {name}"
            );
            assert!(
                t.sunk.l < t.bg.l && t.bg.l < t.surface.l,
                "sunk, bg, surface rise in {name}"
            );
        }
    }

    /// The floors every preset's sets are held to (WCAG 2): text 7:1 on the
    /// ground, muted 4.5:1 on the ground and on a card, the accent 4.5:1 on
    /// both (so the window's colour on an accent button reads too, contrast
    /// being symmetric) and each status colour 3:1 on both, the floor for a
    /// graphic.
    #[test]
    fn every_set_reads() {
        use derive::contrast;
        for (preset, t) in every_set() {
            let name = format!("{preset:?} {}", mode(&t));
            assert!(
                contrast(t.text, t.bg) >= 7.0,
                "{name}: text on bg is {:.2}",
                contrast(t.text, t.bg)
            );
            for (role, floor) in [
                (Role::Muted, 4.5),
                (Role::Accent, 4.5),
                (Role::Ok, 3.0),
                (Role::Warn, 3.0),
                (Role::Err, 3.0),
                (Role::Ahead, 3.0),
                (Role::ModeManual, 3.0),
                (Role::ModeAuto, 3.0),
                (Role::ModeBypass, 3.0),
                (Role::TagPath, 3.0),
                (Role::ChipImage, 3.0),
                (Role::ChipPaste, 3.0),
            ] {
                for (ground, on) in [(t.bg, "bg"), (t.surface, "surface")] {
                    let ratio = contrast(t.of(role), ground);
                    assert!(
                        ratio >= floor,
                        "{name}: {role:?} on {on} is {ratio:.2}, under {floor}"
                    );
                }
            }
        }
    }

    /// Lulu untouched is the look the app has always had: the default look
    /// draws `Tokens::dark()` and `Tokens::light()`, whose values are the
    /// spec's (`the_tokens_are_the_spec_values`), in Inter.
    #[test]
    fn lulu_untouched_is_todays_tokens() {
        let look = Look::default();
        assert_eq!(look.preset(), ThemePreset::Lulu);
        assert_eq!(look.font(), &Font::Inter);
        assert_eq!(look.tokens(true), Tokens::dark());
        assert_eq!(look.tokens(false), Tokens::light());
        assert_eq!(Look::of(ThemePreset::Lulu), look);
        assert_eq!(look.settings(), None, "the default look writes nothing");
    }

    /// A look with something adjusted in each mode and a font.
    fn adjusted_look(preset: ThemePreset) -> Look {
        let hex = |text: &str| Hex::read(text).expect("a colour");
        Look::of(preset)
            .with_font(Font::Family("Avenir Next".into()))
            .with_accent(true, Some(hex("#3D59A1")))
            .with_background(true, Some(hex("#0b0c10")))
            .expect("dark enough")
            .with_foreground(true, Some(hex("#ffeedd")))
            .with_background(false, Some(hex("#ffffff")))
            .expect("light enough")
            .with_foreground(false, Some(hex("#220011")))
    }

    /// `app.appearance` is read into a look and written back from it, in each
    /// preset, with colours, a font, or nothing; and what cannot be used is
    /// dropped, one part at a time, and named.
    #[test]
    fn the_config_is_read_and_written() {
        let installed = |name: &str| name == "Avenir Next";
        let (default, said) = Look::read(None, installed);
        assert_eq!((default, said), (Look::default(), Vec::new()));
        for preset in ThemePreset::ALL {
            for look in [
                Look::of(preset),
                Look::of(preset).with_font(Font::System),
                adjusted_look(preset),
            ] {
                let written = look.settings();
                assert_eq!(written.is_none(), look == Look::default());
                let (read, said) = Look::read(written.as_ref(), installed);
                assert_eq!(read, look, "{preset:?}");
                assert!(said.is_empty(), "{preset:?}: {said:?}");
            }
        }
        let written = adjusted_look(ThemePreset::Lulu)
            .settings()
            .expect("written");
        assert_eq!(written.preset, None, "Lulu is the unset preset");
        assert_eq!(written.font.as_deref(), Some("Avenir Next"));
        assert_eq!(written.dark.accent.as_deref(), Some("#3d59a1"), "as typed");
        assert_eq!(written.light.accent, None, "an unset colour writes nothing");

        // Each bad part is dropped on its own; its neighbours stay.
        let settings = AppearanceSettings {
            preset: Some(ThemePreset::Lulu),
            font: Some("Comic Sans".to_string()),
            font_size: None,
            dark: ColourSettings {
                accent: Some("blue".to_string()),
                background: Some("#0b0c10".to_string()),
                foreground: Some("#12345".to_string()),
            },
            light: ColourSettings {
                accent: Some("#2563eb".to_string()),
                background: Some("#777777".to_string()),
                foreground: Some("#220011".to_string()),
            },
        };
        let (look, said) = Look::read(Some(&settings), installed);
        assert_eq!(look.font(), &Font::Inter, "the font is dropped");
        assert_eq!(look.adjustment(true).accent, None);
        assert_eq!(look.adjustment(true).foreground, None);
        assert_eq!(look.adjustment(true).background, Hex::read("#0b0c10").ok());
        assert_eq!(look.adjustment(false).background, None, "mid-toned");
        assert_eq!(look.adjustment(false).foreground, Hex::read("#220011").ok());
        assert_eq!(
            look.adjustment(false).accent,
            Hex::read("#2563eb").ok(),
            "Lulu's light blue is its own, not the preset's accent"
        );
        assert_eq!(said.len(), 4, "{said:?}");
        for (at, expected) in [
            "app.appearance.font: `Comic Sans`",
            "app.appearance.dark.accent: `blue` is not a colour",
            "app.appearance.dark.foreground: `#12345` is not a colour",
            "app.appearance.light.background: That background is too dark for light mode",
        ]
        .into_iter()
        .enumerate()
        {
            assert!(said[at].starts_with(expected), "{at}: {said:?}");
        }
        // A value equal to the preset's own is not held.
        let own = AppearanceSettings {
            dark: ColourSettings {
                accent: Some("#FF7033".to_string()),
                ..ColourSettings::default()
            },
            ..AppearanceSettings::default()
        };
        assert_eq!(Look::read(Some(&own), installed).0, Look::default());
    }

    /// A family the config names that is not installed at start is drawn as
    /// Inter, and the name stays in what the next change writes, whatever the
    /// change is, until another font is chosen: a font missing for a launch
    /// (a drive not mounted) is not erased by an unrelated change.
    #[test]
    fn a_font_missing_at_launch_is_kept_in_the_config_until_another_is_chosen() {
        let settings = AppearanceSettings {
            font: Some("Avenir Next".to_string()),
            ..AppearanceSettings::default()
        };
        let (look, said) = Look::read(Some(&settings), |_| false);
        assert_eq!(look.font(), &Font::Inter, "drawn as Inter");
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(look.settings(), Some(settings.clone()), "and still written");

        let hex = Hex::read("#3d59a1").expect("a colour");
        let changed = look.clone().with_accent(true, Some(hex));
        assert_eq!(
            changed.settings().expect("written").font.as_deref(),
            Some("Avenir Next"),
            "a colour changes, the font stays"
        );
        let other = look.clone().with_preset(ThemePreset::Flexoki);
        assert_eq!(
            other.settings().expect("written").font.as_deref(),
            Some("Avenir Next"),
            "a preset starts over and keeps the font"
        );
        assert_eq!(
            look.clone().cleared().settings(),
            Some(settings),
            "so does Reset"
        );
        // Another font, Inter included, is a choice and ends it.
        assert_eq!(look.clone().with_font(Font::Inter).settings(), None);
        assert_eq!(
            look.with_font(Font::System)
                .settings()
                .expect("written")
                .font
                .as_deref(),
            Some("system")
        );
        // A font that is installed is the font, and nothing is left over.
        let (found, said) = Look::read(
            Some(&AppearanceSettings {
                font: Some("Avenir Next".to_string()),
                ..AppearanceSettings::default()
            }),
            |name| name == "Avenir Next",
        );
        assert!(said.is_empty());
        assert_eq!(found.font(), &Font::Family("Avenir Next".into()));
    }

    fn size_of(px: u32) -> TextSize {
        TextSize::new(px).expect("in range")
    }

    fn size_setting(px: u32) -> AppearanceSettings {
        AppearanceSettings {
            font_size: Some(px),
            ..AppearanceSettings::default()
        }
    }

    /// Unset is the default size and writes nothing; a size in range is used
    /// and written back; the default in the file is held as the default and
    /// left out of the next write.
    #[test]
    fn the_size_is_read_and_written() {
        let (look, said) = Look::read(None, |_| false);
        assert_eq!((look.size(), said.len()), (TextSize::DEFAULT, 0));
        assert_eq!(look.settings(), None, "the default size writes nothing");
        for px in TextSize::RANGE {
            let (look, said) = Look::read(Some(&size_setting(px)), |_| false);
            assert_eq!(look.size(), size_of(px), "{px}");
            assert!(said.is_empty(), "{px}: {said:?}");
            let written = look.settings();
            if px == TextSize::DEFAULT.px() {
                assert_eq!(written, None, "14 is omitted on the next save");
            } else {
                assert_eq!(written, Some(size_setting(px)), "{px}");
            }
        }
        // The size is written beside whatever else is held.
        let look = Look::of(ThemePreset::Flexoki).with_size(size_of(16));
        let written = look.settings().expect("written");
        assert_eq!(written.font_size, Some(16));
        assert_eq!(written.preset, Some(ThemePreset::Flexoki));
        assert_eq!(Look::read(Some(&written), |_| false).0, look);
    }

    /// A size outside the scale is taken as the nearest bound and named in the
    /// log; the next save writes the bound.
    #[test]
    fn a_size_out_of_range_is_the_nearest_bound_and_named() {
        for (px, bound) in [(0, 13), (12, 13), (18, 17), (40, 17), (u32::MAX, 17)] {
            let (look, said) = Look::read(Some(&size_setting(px)), |_| false);
            assert_eq!(look.size(), size_of(bound), "{px}");
            assert_eq!(said.len(), 1, "{px}: {said:?}");
            assert_eq!(
                said[0],
                format!("app.appearance.font_size: {px} is outside 13 to 17, so {bound} is used")
            );
            assert_eq!(look.settings(), Some(size_setting(bound)), "{px}");
        }
        // Its neighbours stay: the size is one part among the others.
        let settings = AppearanceSettings {
            font: Some("Comic Sans".to_string()),
            font_size: Some(99),
            ..AppearanceSettings::default()
        };
        let (look, said) = Look::read(Some(&settings), |_| false);
        assert_eq!(look.size(), TextSize::MAX);
        assert_eq!(said.len(), 2, "{said:?}");
    }

    /// The text size is not a colour: a preset, Reset, a font and an accent
    /// each keep it, and the look hands it to its token sets.
    #[test]
    fn the_size_survives_every_change_but_its_own() {
        let large = size_of(17);
        let look = Look::default().with_size(large);
        let hex = Hex::read("#3d59a1").expect("a colour");
        for changed in [
            look.clone().with_preset(ThemePreset::Flexoki),
            look.clone().with_preset(ThemePreset::Flexoki).cleared(),
            look.clone().cleared(),
            look.clone().with_font(Font::System),
            look.clone().with_accent(true, Some(hex)),
            look.clone()
                .with_named_accent(&presets::accents(ThemePreset::Lulu)[1]),
        ] {
            assert_eq!(changed.size(), large);
        }
        assert_eq!(look.clone().with_size(size_of(13)).size().px(), 13);
        assert_eq!(Look::of(ThemePreset::Flexoki).size(), TextSize::DEFAULT);
        for dark in [true, false] {
            assert_eq!(look.tokens(dark).size, large, "dark {dark}");
            assert_eq!(Look::default().tokens(dark).size, TextSize::DEFAULT);
        }
        assert_eq!(
            Tokens {
                size: TextSize::DEFAULT,
                ..look.tokens(true)
            },
            Look::default().tokens(true),
            "only the size differs from the default look's tokens"
        );
    }

    /// gpui-component's rem is the size's `Ui` text, so its inputs and
    /// selects follow, and its code is `Ui`'s code size.
    #[test]
    fn the_library_theme_follows_the_size() {
        for size in every_size() {
            let look = Look::default().with_size(size);
            let json = theme_config("t", &look.tokens(true), UI_FONT, MONO_FONT);
            assert_eq!(json["font.size"], serde_json::json!(size.rem()), "{size:?}");
            assert_eq!(
                json["mono_font.size"],
                serde_json::json!(Slot::Ui.code_size_at(size)),
                "{size:?}"
            );
        }
    }

    #[test]
    fn a_colour_is_read_as_rrggbb() {
        for (text, expected) in [
            ("#7aa2f7", 0x7aa2f7),
            ("#7AA2F7", 0x7aa2f7),
            ("  #7aa2f7\n", 0x7aa2f7),
            ("#fff", 0xffffff),
            ("#3d5", 0x33dd55),
            ("#000000", 0),
        ] {
            assert_eq!(Hex::read(text), Ok(Hex::new(expected)), "{text:?}");
        }
        for text in [
            "",
            "#",
            "blue",
            "7aa2f7",
            "#12",
            "#1234",
            "#12345",
            "#1234567",
            "#12345678",
            "#gggggg",
            "#12 456",
            "##123456",
            "０xffffff",
            "#ｆｆｆ",
        ] {
            assert_eq!(
                Hex::read(text),
                Err(Refusal::NotAColour(text.trim().to_string())),
                "{text:?}"
            );
        }
        assert_eq!(
            Hex::read("blue").unwrap_err().to_string(),
            "`blue` is not a colour: write it as #rrggbb."
        );
        let long = format!("#{}", "a".repeat(100));
        let said = Hex::read(&long).unwrap_err().to_string();
        assert!(said.chars().count() < 80 && said.contains('…'), "{said}");
    }

    /// Adjustments are per mode and are held only when they differ from the
    /// preset's; the background is the one colour a mode can refuse.
    #[test]
    fn adjustments_are_per_mode_and_a_background_can_be_refused() {
        let blue = Hex::read("#3d59a1").unwrap();
        let look = Look::of(ThemePreset::Lulu).with_accent(true, Some(blue));
        assert_eq!(look.adjustment(true).accent, Some(blue));
        assert_eq!(
            look.adjustment(false),
            &Adjust::default(),
            "light is untouched"
        );
        assert_eq!(look.tokens(false), Tokens::light());
        assert_ne!(look.tokens(true).accent, Tokens::dark().accent);
        assert!(look.is_adjusted());
        assert!(!look.with_accent(true, None).is_adjusted());
        let own = presets::palette(ThemePreset::Lulu, true);
        assert!(!Look::default()
            .with_accent(true, Some(own.accent))
            .is_adjusted());
        assert!(!Look::default()
            .with_foreground(true, Some(own.text))
            .is_adjusted());
        let light_own = presets::palette(ThemePreset::Lulu, false);
        assert!(!Look::default()
            .with_background(false, Some(light_own.bg))
            .unwrap()
            .is_adjusted());

        let white = Hex::new(0xffffff);
        assert_eq!(
            Look::default().with_background(true, Some(white)),
            Err(Refusal::Background { dark: true })
        );
        assert_eq!(
            Look::default().with_background(false, Some(Hex::new(0x1a1b26))),
            Err(Refusal::Background { dark: false })
        );
        assert!(Look::default().with_background(false, Some(white)).is_ok());
        assert!(
            Look::default().with_background(true, None).is_ok(),
            "clearing"
        );
        let said = Refusal::Background { dark: true }.to_string();
        assert!(said.starts_with("That background is too light for dark mode"));

        // A preset starts over and keeps the font; a named accent is both modes.
        let chosen = adjusted_look(ThemePreset::Lulu).with_preset(ThemePreset::Flexoki);
        assert_eq!(chosen.preset(), ThemePreset::Flexoki);
        assert!(!chosen.is_adjusted());
        assert_eq!(chosen.font(), &Font::Family("Avenir Next".into()));
        assert_eq!(
            adjusted_look(ThemePreset::Lulu).cleared().preset(),
            ThemePreset::Lulu
        );
        let teal = presets::accents(ThemePreset::Lulu)[3];
        let named = Look::default().with_named_accent(&teal);
        assert_eq!(named.adjustment(true).accent, Some(teal.dark));
        assert_eq!(named.adjustment(false).accent, Some(teal.light));
        let first = presets::accents(ThemePreset::Lulu)[0];
        assert!(!Look::default().with_named_accent(&first).is_adjusted());
    }

    /// The page knows when a typed colour is drawn as another: the reference
    /// screen's `#3D59A1` on Tokyo Night is drawn lighter; one that reads is
    /// drawn as typed.
    #[test]
    fn the_page_is_told_when_a_colour_was_stepped() {
        let look = Look::of(ThemePreset::TokyoNight)
            .with_accent(true, Hex::read("#3D59A1").ok())
            .with_foreground(true, Hex::read("#ffffff").ok());
        let drawn = look.drawn(true);
        assert_eq!(drawn.accent.colour.to_string(), "#7189c9");
        assert!(drawn.accent.stepped);
        assert_eq!(drawn.foreground.colour.to_string(), "#ffffff");
        assert!(!drawn.foreground.stepped);
        assert_eq!(
            drawn.background.colour.to_string(),
            "#1a1b26",
            "the preset's"
        );
        assert!(!drawn.background.stepped);
        assert_eq!(Hex::of(look.tokens(true).accent), drawn.accent.colour);
        let light = look.drawn(false);
        assert!(!light.accent.stepped && !light.foreground.stepped);
        assert_eq!(light.accent.colour.to_string(), "#2959aa", "the preset's");
    }

    #[test]
    fn a_colour_is_written_as_rrggbb() {
        assert_eq!(Hex::new(0x7aa2f7).to_string(), "#7aa2f7");
        assert_eq!(Hex::new(0x00000a).to_string(), "#00000a");
        assert_eq!(Hex::new(0xff12_3456), Hex::new(0x12_3456), "no alpha");
        assert_eq!(hex(Hex::new(0xff7033).colour()), "#ff7033");
    }

    #[test]
    fn a_role_is_not_a_value() {
        let t = Tokens::dark();
        assert_eq!(t.of(Role::ModeBypass), t.of(Role::Err), "same red");
        assert_ne!(Role::ModeBypass, Role::Err, "two roles");
        for role in Role::ALL {
            let _ = t.of(role);
        }
    }

    /// Every preset in both modes, in every kind of font, becomes a theme
    /// gpui-kit reads: the colours the library draws, the face, the mode.
    #[test]
    fn both_sets_reach_gpui_kit() {
        for (preset, t) in every_set() {
            let config = theme_config("t", &t, UI_FONT, MONO_FONT);
            assert_eq!(config["colors"]["background"], hex(t.bg));
            assert_eq!(config["colors"]["primary.background"], hex(t.accent));
            assert_eq!(config["colors"]["sidebar.background"], hex(t.sunk));
            assert_eq!(config["highlight"]["editor.background"], hex(t.surface));
            assert_eq!(config["font.family"], UI_FONT);
            assert_eq!(config["mono_font.family"], MONO_FONT);
            for font in [
                Font::Inter,
                Font::System,
                Font::Family("Avenir Next".into()),
            ] {
                let look = Look::of(preset).with_font(font.clone());
                let config = config_of(&look, t.dark).expect("gpui-kit reads the theme");
                assert_eq!(config.font_family.as_deref(), Some(font.family()));
                assert_eq!(config.mono_font_family.as_deref(), Some(MONO_FONT));
                assert_eq!(config.mode.is_dark(), t.dark);
                assert_eq!(
                    config.name.as_ref(),
                    format!(
                        "{} {}",
                        presets::name(preset),
                        if t.dark { "Dark" } else { "Light" }
                    )
                );
            }
        }
        assert_eq!(Font::System.family(), ".SystemUIFont");
        assert_eq!(BUNDLED_FONTS.len(), 4);
        assert!(
            BUNDLED_FONTS.iter().all(|f| f.starts_with(b"\0\x01\0\0")),
            "TrueType"
        );
    }

    /// Each way a module could make a colour of its own, or reach one that
    /// is not a token: a gpui or gpui-component constructor, a named colour,
    /// a struct literal or path, a derivation of another colour, a hex code
    /// with or without its `#`, gpui-component's named palette, and the
    /// library theme itself (`cx.theme()`, whose palette holds colours
    /// `theme_config` never sets). Views take every colour from [`tokens`].
    fn makes_a_colour(code: &str) -> bool {
        const WAYS: [&str; 30] = [
            "rgb(",
            "rgba(",
            "hsla(",
            "hsl(",
            "Hsla {",
            "Rgba {",
            "Hsla::",
            "Rgba::",
            "black()",
            "white()",
            "red()",
            "green()",
            "blue()",
            "yellow()",
            "transparent_black()",
            "transparent_white()",
            "opacity(",
            ".lighten(",
            ".darken(",
            ".mix(",
            ".invert()",
            "Colorize",
            "parse_hex(",
            "Hex::new(",
            "Hex::of_rgb(",
            "ColorName",
            ".theme()",
            "ActiveTheme",
            "linear_gradient(",
            "linear_color_stop(",
        ];
        // A way that starts a name matches only where a name starts:
        // `anchored()` does not hold `red()`.
        let named = |way: &str| {
            code.match_indices(way).any(|(at, _)| {
                !way.starts_with(|ch: char| ch.is_ascii_alphabetic())
                    || !code[..at].ends_with(|ch: char| ch.is_ascii_alphanumeric() || ch == '_')
            })
        };
        if WAYS.iter().any(|way| named(way)) {
            return true;
        }
        // `"#1c1d20"`, `"#fff"`: a hex colour in a string.
        code.match_indices("\"#").any(|(at, _)| {
            let digits: String = code[at + 2..]
                .chars()
                .take_while(char::is_ascii_hexdigit)
                .collect();
            [3, 4, 6, 8].contains(&digits.len()) && code[at + 2 + digits.len()..].starts_with('"')
        })
    }

    #[test]
    fn the_colour_scan_sees_each_way_to_make_one() {
        for planted in [
            "div().bg(rgb(0x161719))",
            "let c = rgba(0xffffff14);",
            "gpui_kit::hsla(0., 0., 1., 1.)",
            "let c = hsl(24., 100., 60.);",
            "Hsla { h: 0., s: 0., l: 1., a: 1. }",
            "Hsla::transparent_black()",
            "gpui_kit::white()",
            "t.accent.opacity(0.5)",
            "t.accent.lighten(0.1)",
            "t.bg.mix(t.text, 0.5)",
            "use gpui_kit::component::Colorize as _;",
            "Hsla::parse_hex(\"ff7033\")",
            "Hex::new(0xff0000).colour()",
            "Hex::of_rgb(1., 0., 0.)",
            "ColorName::Orange.scale(500)",
            "cx.theme().red",
            "use gpui_kit::component::ActiveTheme as _;",
            "\"#ff7033\"",
            "div().bg(linear_gradient(90., t.accent, t.surface))",
            "let stop = linear_color_stop(t.accent, 0.);",
        ] {
            assert!(makes_a_colour(planted), "{planted}");
        }
        for fine in [
            "div().bg(t.surface)",
            "tokens(cx).err",
            "Hex::read(text)",
            "Hex::of(t.accent)",
            "\"#1\" is a turn",
            "\"#heading\"",
            "let colour = if near_full { t.warn } else { t.accent };",
            "deferred(anchored().child(layer))",
        ] {
            assert!(!makes_a_colour(fine), "{fine}");
        }
    }

    fn rust_files(dir: &Path, found: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                rust_files(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                found.push(path);
            }
        }
    }

    /// The production lines of a source file: comments skipped, and the file
    /// ends at its inline `#[cfg(test)] mod … {` block.
    fn production_lines(source: &str) -> Vec<(usize, &str)> {
        let lines: Vec<&str> = source.lines().collect();
        let mut out = Vec::new();
        for (at, line) in lines.iter().enumerate() {
            let trimmed = line.trim();
            let next = lines.get(at + 1).map_or("", |next| next.trim());
            if trimmed == "#[cfg(test)]" && next.starts_with("mod ") && next.ends_with('{') {
                break;
            }
            if trimmed.starts_with("//") {
                continue;
            }
            out.push((at + 1, line.split(" // ").next().unwrap_or(line)));
        }
        out
    }

    /// Whether `path` is the theme module: `src/theme.rs` and what sits in
    /// `src/theme/`, the one place a colour is made and a face is named.
    fn is_the_theme_module(src: &Path, path: &Path) -> bool {
        path == src.join("theme.rs") || path.starts_with(src.join("theme"))
    }

    /// The lines of `source`, a file at `path` under `src`, that `flagged`
    /// objects to; none for the theme module.
    fn offenders_in(
        src: &Path,
        path: &Path,
        source: &str,
        flagged: fn(&str) -> bool,
    ) -> Vec<String> {
        if is_the_theme_module(src, path) {
            return Vec::new();
        }
        production_lines(source)
            .into_iter()
            .filter(|(_, code)| flagged(code))
            .map(|(line, code)| format!("{}:{line}: {}", path.display(), code.trim()))
            .collect()
    }

    #[test]
    fn the_scale_is_the_spec_values() {
        let at = TextSize::DEFAULT;
        assert_eq!(Slot::Body.size_at(at), 14.);
        assert_eq!(Slot::Body.line_at(at), 22.);
        assert_eq!(Slot::Ui.size_at(at), 13.);
        assert_eq!(Slot::Meta.line_at(at), 16.);
        assert_eq!(Slot::Body.code_size_at(at), 13., "a code span in prose");
        assert_eq!(Slot::Ui.code_size_at(at), 12., "a path in a step row");
        assert_eq!(Slot::Meta.code_size_at(at), 12., "never under 12");
        let mut last = f32::MAX;
        for slot in Slot::ALL {
            let size = slot.size_at(at);
            assert!(size < last, "{slot:?} is out of order");
            assert!(size >= 12., "{slot:?} is under 12 px");
            assert_eq!(size.fract(), 0., "{slot:?} is not a whole pixel");
            assert!(slot.line_at(at) > size, "{slot:?} has no leading");
            last = size;
        }
    }

    /// `Slot::ALL`'s (size, line) at one text size, then the row and control.
    type Cells = ([(f32, f32); 6], f32, f32);

    /// `app.md` §4's table of the scale, by text size (`Body` in pixels):
    /// Title, Heading, Filter, Body, Ui and Meta as size and line, then the
    /// row and the control.
    const TABLE: [(u32, Cells); 5] = [
        (
            13,
            (
                [
                    (17., 22.),
                    (15., 20.),
                    (14., 18.),
                    (13., 20.),
                    (12., 18.),
                    (12., 16.),
                ],
                32.,
                28.,
            ),
        ),
        (
            14,
            (
                [
                    (18., 24.),
                    (16., 22.),
                    (15., 20.),
                    (14., 22.),
                    (13., 20.),
                    (12., 16.),
                ],
                32.,
                28.,
            ),
        ),
        (
            15,
            (
                [
                    (19., 26.),
                    (17., 24.),
                    (16., 22.),
                    (15., 24.),
                    (14., 22.),
                    (13., 18.),
                ],
                34.,
                30.,
            ),
        ),
        (
            16,
            (
                [
                    (20., 28.),
                    (18., 26.),
                    (17., 24.),
                    (16., 26.),
                    (15., 24.),
                    (14., 20.),
                ],
                36.,
                32.,
            ),
        ),
        (
            17,
            (
                [
                    (21., 30.),
                    (19., 28.),
                    (18., 26.),
                    (17., 28.),
                    (16., 26.),
                    (15., 22.),
                ],
                38.,
                34.,
            ),
        ),
    ];

    fn every_size() -> impl Iterator<Item = TextSize> {
        TextSize::RANGE.map(|px| TextSize::new(px).expect("in range"))
    }

    #[test]
    fn the_text_sizes_are_built_only_valid() {
        assert_eq!(TextSize::DEFAULT.px(), 14);
        assert_eq!(TextSize::default(), TextSize::DEFAULT);
        assert!(TextSize::DEFAULT.is_default());
        assert_eq!(every_size().count(), 5);
        assert_eq!(every_size().next(), Some(TextSize::MIN));
        assert_eq!(every_size().last(), Some(TextSize::MAX));
        for px in [0, 12, 18, 99, u32::MAX] {
            assert_eq!(TextSize::new(px), None, "{px} is not a size");
        }
        assert_eq!(TextSize::clamped(0), TextSize::MIN);
        assert_eq!(TextSize::clamped(12), TextSize::MIN);
        assert_eq!(TextSize::clamped(16).px(), 16, "in range is kept");
        assert_eq!(TextSize::clamped(18), TextSize::MAX);
        assert_eq!(TextSize::clamped(u32::MAX), TextSize::MAX);
        assert_eq!(Tokens::dark().size, TextSize::DEFAULT);
        assert_eq!(Tokens::light().size, TextSize::DEFAULT);
    }

    #[test]
    fn larger_and_smaller_step_one_pixel_and_stop_at_the_ends() {
        assert_eq!(TextSize::DEFAULT.larger().map(TextSize::px), Some(15));
        assert_eq!(TextSize::DEFAULT.smaller().map(TextSize::px), Some(13));
        assert_eq!(TextSize::MAX.larger(), None, "nothing past the largest");
        assert_eq!(TextSize::MIN.smaller(), None, "nothing under the smallest");
        for size in every_size() {
            if let Some(up) = size.larger() {
                assert_eq!(up.smaller(), Some(size));
            }
        }
    }

    #[test]
    fn the_table_is_what_the_rule_gives() {
        for (px, (slots, row, control)) in TABLE {
            let size = TextSize::new(px).expect("in range");
            for (slot, (text, line)) in Slot::ALL.into_iter().zip(slots) {
                assert_eq!(slot.size_at(size), text, "{slot:?} size at {px}");
                assert_eq!(slot.line_at(size), line, "{slot:?} line at {px}");
            }
            assert_eq!(space::row(size), row, "row at {px}");
            assert_eq!(space::control(size), control, "control at {px}");
        }
    }

    #[test]
    fn the_default_size_is_todays_scale() {
        let today = [
            (Slot::Title, 18., 24., 17.),
            (Slot::Heading, 16., 22., 15.),
            (Slot::Filter, 15., 20., 14.),
            (Slot::Body, 14., 22., 13.),
            (Slot::Ui, 13., 20., 12.),
            (Slot::Meta, 12., 16., 12.),
        ];
        for (slot, text, line, code) in today {
            assert_eq!(slot.size_at(TextSize::DEFAULT), text, "{slot:?}");
            assert_eq!(slot.line_at(TextSize::DEFAULT), line, "{slot:?}");
            assert_eq!(slot.code_size_at(TextSize::DEFAULT), code, "{slot:?}");
        }
        assert_eq!(space::row(TextSize::DEFAULT), 32.);
        assert_eq!(space::control(TextSize::DEFAULT), 28.);
        assert_eq!(space::compact(TextSize::DEFAULT), 24.);
        assert_eq!(
            TextSize::DEFAULT.rem(),
            Slot::Ui.size_at(TextSize::DEFAULT),
            "today's rem"
        );
    }

    #[test]
    fn every_size_keeps_the_scale_whole_ordered_and_leaded() {
        for size in every_size() {
            let mut last = f32::MAX;
            for slot in Slot::ALL {
                let (text, line, code) = (
                    slot.size_at(size),
                    slot.line_at(size),
                    slot.code_size_at(size),
                );
                let at = format!("{slot:?} at {}", size.px());
                assert_eq!(text.fract(), 0., "{at}: not a whole pixel");
                assert_eq!(code.fract(), 0., "{at}: code is not a whole pixel");
                assert!(text >= 12. && code >= 12., "{at}: under 12 px");
                assert!(code <= text, "{at}: code is over its text");
                assert!(line > text, "{at}: no leading");
                assert_eq!(line % 2., 0., "{at}: the line is odd");
                assert!(text <= last, "{at}: out of order");
                if text > 12. && last > 12. {
                    assert!(text < last, "{at}: ties above the floor");
                }
                last = text;
            }
        }
    }

    #[test]
    fn every_size_keeps_its_text_inside_its_boxes() {
        for size in every_size() {
            let at = size.px();
            assert!(
                Slot::Ui.line_at(size) <= space::control(size),
                "a Ui line does not fit a control at {at}"
            );
            assert!(
                2. * size.rem() <= space::control(size),
                "two rem do not fit a control at {at}"
            );
            assert!(space::control(size) < space::row(size), "{at}");
            assert!(
                Slot::Ui.line_at(size) + 4. <= space::compact(size),
                "a Ui line and its borders do not fit a compact box at {at}"
            );
            assert!(space::compact(size) < space::control(size), "{at}");
            assert!(size.rem() >= 13., "the rem is under 13 at {at}");
            assert_eq!(size.rem(), Slot::Ui.size_at(size).max(13.), "{at}");
        }
    }

    #[test]
    fn text_grows_and_never_shrinks_with_the_size() {
        let sizes: Vec<TextSize> = every_size().collect();
        for pair in sizes.windows(2) {
            for slot in Slot::ALL {
                assert!(slot.size_at(pair[1]) >= slot.size_at(pair[0]), "{slot:?}");
                assert!(slot.line_at(pair[1]) >= slot.line_at(pair[0]), "{slot:?}");
            }
            assert!(space::row(pair[1]) >= space::row(pair[0]));
            assert!(space::control(pair[1]) >= space::control(pair[0]));
        }
    }

    /// Each way a module could set its type by value instead of by slot: a
    /// size or a line in pixels, a face by name, a weight by name.
    fn sets_type_by_value(code: &str) -> bool {
        const WAYS: [&str; 4] = ["text_size(", "line_height(", "font_family(", "FontWeight::"];
        WAYS.iter().any(|way| code.contains(way))
    }

    /// `app.md` §4: type is a slot, and nothing outside this module writes a
    /// size, a line, a face or a weight.
    #[test]
    fn no_other_module_sets_type_by_value() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        let mut offenders = Vec::new();
        for path in &files {
            let source = std::fs::read_to_string(path).unwrap();
            offenders.extend(offenders_in(&src, path, &source, sets_type_by_value));
        }
        assert!(
            offenders.is_empty(),
            "type is set by value outside the theme module; use a slot (`Type`) instead:\n{}",
            offenders.join("\n")
        );
    }

    /// `app.md` §4: every colour is a token, and nothing outside the theme
    /// module names one.
    #[test]
    fn no_other_module_names_a_colour() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        assert!(files.len() > 5, "{files:?}");
        let mut offenders = Vec::new();
        for path in &files {
            let source = std::fs::read_to_string(path).unwrap();
            offenders.extend(offenders_in(&src, path, &source, makes_a_colour));
        }
        assert!(
            offenders.is_empty(),
            "a colour is named outside the theme module; add a token there instead:\n{}",
            offenders.join("\n")
        );
    }

    /// The guards leave `src/theme.rs` and `src/theme/` alone and still catch
    /// the same line anywhere else, a view included.
    #[test]
    fn the_guards_exempt_the_theme_folder_and_nothing_else() {
        let src = Path::new("/app/src");
        let colour =
            "let c = rgb(0x161719);\nlet d = \"#ff7033\";\nlet e = Hex::parse_hex(\"x\");\n";
        let face = "let t = div().font_family(\"Inter\");\n";
        for (path, flagged_colours, flagged_faces) in [
            ("/app/src/theme.rs", 0, 0),
            ("/app/src/theme/presets.rs", 0, 0),
            ("/app/src/theme/deep/er.rs", 0, 0),
            ("/app/src/views/settings.rs", 3, 1),
            ("/app/src/views/theme.rs", 3, 1),
            ("/app/src/themes.rs", 3, 1),
            ("/app/src/theme_extra.rs", 3, 1),
        ] {
            let path = Path::new(path);
            assert_eq!(
                offenders_in(src, path, colour, makes_a_colour).len(),
                flagged_colours,
                "{}",
                path.display()
            );
            assert_eq!(
                offenders_in(src, path, face, sets_type_by_value).len(),
                flagged_faces,
                "{}",
                path.display()
            );
        }
    }
}
