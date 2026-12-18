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
mod chosen;
pub mod colour_model;
pub mod derive;
mod library_theme;
mod look;
pub mod neuron_colours;
pub mod presets;
mod share;
pub mod terminal;
mod text;

use std::fmt;

use agent::config::ThemePreset;
use gpui_kit::{linear_color_stop, linear_gradient, rgb, App, Background, Global, Hsla, Styled};

pub use self::chosen::{
    apply, choose, chosen, dark_for, follow_system, font_installed, fonts, install, look, set_dark,
    system_is_dark, watch_system,
};
pub use self::look::{AppearanceLook, DrawnColours, Font, ShownColour};
pub(crate) use self::text::laid_out_line;
pub use self::text::{
    highlight_theme, mono, rem, sans, text_view_style, text_width, text_width_in, TextRole,
    TextSize, Type, STRONG,
};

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
    pub(in crate::theme) fn of_rgb(red: f32, green: f32, blue: f32) -> Self {
        let byte = |channel: f32| (channel.clamp(0., 1.) * 255.).round() as u32;
        Self::new(byte(red) << 16 | byte(green) << 8 | byte(blue))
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
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotAColour(text) => {
                let shown: String = text.chars().take(24).collect();
                let more = if shown.len() < text.len() { "…" } else { "" };
                write!(
                    formatter,
                    "`{shown}{more}` is not a colour: write it as #rrggbb."
                )
            }
            Self::Background { dark: true } => formatter.write_str(
                "That background is too light for dark mode: white text must reach 7:1 on it. \
                 Choose a darker one, or set it under light mode.",
            ),
            Self::Background { dark: false } => formatter.write_str(
                "That background is too dark for light mode: black text must reach 7:1 on it. \
                 Choose a lighter one, or set it under dark mode.",
            ),
            Self::NotATheme => formatter.write_str("That is not a Lulu theme."),
            Self::NewerTheme(u32::MAX) => {
                formatter.write_str("That theme is from a newer Lulu. Update Lulu to use it.")
            }
            Self::NewerTheme(version) => write!(
                formatter,
                "That theme is from a newer Lulu (theme version {version}). Update Lulu to use it."
            ),
            Self::TooLong => formatter.write_str("That is too long to be a Lulu theme."),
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
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "#{:06x}", self.0)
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
    pub const SMALL: f32 = 8.;
    /// A row's side padding; a heading's room above its rows.
    pub const MEDIUM: f32 = 12.;
    /// A panel's inset: the sidebar's, the pane's, a popover's, a sheet's.
    pub const LARGE: f32 = 16.;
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

#[cfg(test)]
mod tests;
