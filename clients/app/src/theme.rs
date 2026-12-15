//! The design's tokens (`docs/design/app.md` §4), dark and light, applied to
//! gpui-kit's theme so library widgets match, and kept as a global for the
//! views the app draws itself.
//!
//! This is the one place a colour is named (this file and the `theme/`
//! folder): every view takes its colours from [`tokens`], and a test fails
//! when another module makes one. [`presets`] holds the colour sets,
//! [`derive`] the measures of contrast they are held to, and [`AppearanceLook`] is
//! what Settings › Appearance chooses among them.

pub mod brand_colours;
pub mod colour_model;
pub mod derive;
pub mod neuron_colours;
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
pub struct ModeColours {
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
    /// size ([`AppearanceLook`] sets the size it holds), with the tints every
    /// preset has by the same rule (§4): `raised` is white 8% (dark) or black
    /// 6%, `accent_soft` the accent at 16% or 12%, the diff and sign tints
    /// `ok` and `err` at 12% and 32% or 10% and 28%, the scrim black 35% or
    /// 20% and the shadow black 45% or 18%.
    pub fn made(dark: bool, palette: &ModeColours) -> Self {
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
pub fn text_width(text: &str, slot: TextRole, t: &Tokens, window: &Window, cx: &App) -> f32 {
    text_width_in(text, slot, false, t, window, cx)
}

/// [`text_width`] in [`STRONG`] when `strong`: a label that turns strong when
/// it is the one in force is held to the room it takes then.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn text_width_in(
    text: &str,
    slot: TextRole,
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
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn slot(self, slot: TextRole, t: &Tokens) -> Self {
        self.text_size(px(slot.size_at(t.size)))
            .line_height(px(slot.line_at(t.size)))
    }

    /// Geist Mono (`mono`, from [`mono`]) at `slot`'s code size, on its line,
    /// at the text size in force: a path, a command, a diff, a hash, a model
    /// id.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn code(self, slot: TextRole, t: &Tokens, mono: impl Into<SharedString>) -> Self {
        self.font_family(mono)
            .text_size(px(slot.code_size_at(t.size)))
            .line_height(px(slot.line_at(t.size)))
    }

    /// Inter named (`sans`, from [`sans`]) at `slot`, inside a code island
    /// that would otherwise hand its face down: a code block's language label.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn sans(self, slot: TextRole, t: &Tokens, sans: impl Into<SharedString>) -> Self {
        self.font_family(sans).slot(slot, t)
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn text_view_style(cx: &App) -> TextViewStyle {
    let t = tokens(cx);
    let code_block = StyleRefinement::default()
        .bg(t.surface)
        .border_1()
        .border_color(t.line)
        .rounded(px(8.))
        .code(TextRole::Body, t, mono(cx));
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
        "mono_font.size": TextRole::Ui.code_size_at(t.size),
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
pub struct AppearanceLook {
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

impl Global for AppearanceLook {}

/// A colour of a look as the page shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShownColour {
    /// The colour in force.
    pub colour: Hex,
    /// Whether a colour the person gave was stepped to read, so the colour in
    /// force is not what they typed: the field's dot shows the colour drawn.
    pub stepped: bool,
}

/// The three colours a person adjusts, as the mode on show draws them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DrawnColours {
    /// The accent.
    pub accent: ShownColour,
    /// The background; used as given, never stepped.
    pub background: ShownColour,
    /// The foreground, which is the set's `text`.
    pub foreground: ShownColour,
}

impl AppearanceLook {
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
    fn adjust(mut self, dark: bool, change: impl FnOnce(&mut Adjust, &ModeColours)) -> Self {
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
    fn palette(&self, dark: bool) -> ModeColours {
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
    pub fn drawn(&self, dark: bool) -> DrawnColours {
        let palette = self.palette(dark);
        let adjust = self.adjustment(dark);
        let shown = |given: Option<Hex>, drawn: Hex| ShownColour {
            colour: drawn,
            stepped: given.is_some_and(|given| given != drawn),
        };
        DrawnColours {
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
pub fn look(cx: &App) -> &AppearanceLook {
    cx.global::<AppearanceLook>()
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
    cx.set_global(AppearanceLook::default());
    set_dark(true, None, cx);
}

/// Put `look` in force, in the mode on show, in every window.
pub fn apply(look: AppearanceLook, window: Option<&mut Window>, cx: &mut App) {
    cx.set_global(look);
    set_dark(tokens(cx).dark, window, cx);
}

/// The theme the person chose (`ui.theme`), kept so that a change of the
/// system's appearance knows whether to follow it.
#[derive(Debug, Clone, Copy)]
struct ChosenTheme(ThemeChoice);

impl Global for ChosenTheme {}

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
    cx.try_global::<ChosenTheme>()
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
    cx.set_global(ChosenTheme(choice));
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
fn config_of(look: &AppearanceLook, dark: bool) -> Result<Rc<ThemeConfig>, serde_json::Error> {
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
mod tests;
