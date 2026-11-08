//! The design's tokens (`docs/design/app.md` §4), dark and light, applied to
//! gpui-kit's theme so library widgets match, and kept as a global for the
//! views the app draws itself.
//!
//! This is the one place a colour is named: every view takes its colours
//! from [`tokens`], and a test fails when another module makes one.

use std::borrow::Cow;

use std::sync::Arc;

use agent::config::ThemeChoice;
use gpui_kit::component::highlighter::HighlightTheme;
use gpui_kit::component::text::TextViewStyle;
use gpui_kit::component::{ActiveTheme, Theme, ThemeMode, ThemeRegistry};
use gpui_kit::{
    px, rems, rgb, App, FontWeight, Global, HighlightStyle, Hsla, Pixels, Rgba, SharedString,
    StyleRefinement, Styled, Window, WindowAppearance,
};
use serde_json::json;

/// A colour, as the tokens hold it: what a function that hands one back
/// returns (writing `Hsla` before a brace is what the scan below flags).
pub type Colour = Hsla;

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
    /// The `default` permission mode's icon and word.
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
}

/// `color` at `share` of its opacity: `app.md` §4's "white 8%", "accent 16%".
fn at(color: Hsla, share: f32) -> Hsla {
    color.opacity(share)
}

#[allow(
    clippy::unreadable_literal,
    reason = "each colour reads as `app.md` §4 writes it, `#rrggbb`"
)]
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

    /// The window's colour over the accent, under the pointer.
    pub fn on_accent_hover(&self) -> Hsla {
        at(self.bg, 0.14)
    }

    /// The window's colour as a rule across the accent.
    pub fn on_accent_rule(&self) -> Hsla {
        at(self.bg, 0.35)
    }

    /// The dark set, the first.
    pub fn dark() -> Self {
        let accent: Hsla = rgb(0xff7033).into();
        let ok: Hsla = rgb(0x8fc26b).into();
        let err: Hsla = rgb(0xff5c5c).into();
        Self {
            bg: rgb(0x161719).into(),
            sunk: rgb(0x111214).into(),
            surface: rgb(0x1c1d20).into(),
            raised: at(rgb(0xffffff).into(), 0.08),
            line: rgb(0x26282c).into(),
            text: rgb(0xe3e4e6).into(),
            muted: rgb(0x8a8d93).into(),
            hint: rgb(0x5f626a).into(),
            accent,
            accent_soft: at(accent, 0.16),
            glint: rgb(0xffc6a8).into(),
            ok,
            warn: rgb(0xe0b24a).into(),
            err,
            ahead: rgb(0xa78bfa).into(),
            mode_manual: rgb(0xb5d46a).into(),
            mode_auto: rgb(0x5b9cff).into(),
            mode_bypass: rgb(0xff5c5c).into(),
            tag_path: rgb(0x86aaf5).into(),
            chip_image: rgb(0xf2c4a2).into(),
            chip_paste: rgb(0x7fcfc8).into(),
            diff_add: at(ok, 0.12),
            diff_remove: at(err, 0.12),
            sign_add: at(ok, 0.32),
            sign_remove: at(err, 0.32),
            scrim: at(rgb(0x000000).into(), 0.35),
            shadow: at(rgb(0x000000).into(), 0.45),
            dark: true,
        }
    }

    /// The light set.
    pub fn light() -> Self {
        let accent: Hsla = rgb(0xb63c0a).into();
        let ok: Hsla = rgb(0x3f8f2f).into();
        let err: Hsla = rgb(0xd92d20).into();
        Self {
            bg: rgb(0xfafafa).into(),
            sunk: rgb(0xf2f2f3).into(),
            surface: rgb(0xffffff).into(),
            raised: at(rgb(0x000000).into(), 0.06),
            line: rgb(0xe0e0e3).into(),
            text: rgb(0x2a2b2e).into(),
            muted: rgb(0x75777d).into(),
            hint: rgb(0x9a9ca3).into(),
            accent,
            accent_soft: at(accent, 0.12),
            glint: rgb(0xf2905e).into(),
            ok,
            warn: rgb(0xa66f00).into(),
            err,
            ahead: rgb(0x7c3aed).into(),
            mode_manual: rgb(0x5e7f12).into(),
            mode_auto: rgb(0x2563eb).into(),
            mode_bypass: rgb(0xd92d20).into(),
            tag_path: rgb(0x1e4ed0).into(),
            chip_image: rgb(0x7a3514).into(),
            chip_paste: rgb(0x146e68).into(),
            diff_add: at(ok, 0.10),
            diff_remove: at(err, 0.10),
            sign_add: at(ok, 0.28),
            sign_remove: at(err, 0.28),
            scrim: at(rgb(0x000000).into(), 0.2),
            shadow: at(rgb(0x000000).into(), 0.18),
            dark: false,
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

    /// The size of the slot's text, in pixels.
    #[must_use]
    pub const fn size(self) -> f32 {
        match self {
            Slot::Title => 18.,
            Slot::Heading => 16.,
            Slot::Filter => 15.,
            Slot::Body => 14.,
            Slot::Ui => 13.,
            Slot::Meta => 12.,
        }
    }

    /// The slot's line, in pixels.
    #[must_use]
    pub const fn line(self) -> f32 {
        match self {
            Slot::Title => 24.,
            Slot::Heading => 22.,
            Slot::Filter => 20.,
            Slot::Body => 22.,
            Slot::Ui => 20.,
            Slot::Meta => 16.,
        }
    }

    /// The size of code inside the slot: Geist Mono one pixel under the text
    /// it sits in, which reads even (the mono face has the larger x-height),
    /// and never under 12.
    #[must_use]
    pub const fn code_size(self) -> f32 {
        let size = self.size() - 1.;
        if size < 12. {
            12.
        } else {
            size
        }
    }
}

/// The weight that sets a word apart: a title, a heading, a row's name beside
/// its value, the focused choice. The embedded faces come in Regular and
/// Medium only, so this is the one weight above regular there is; a heavier
/// one would be drawn as this one anyway.
pub const STRONG: FontWeight = FontWeight::MEDIUM;

/// The About mark's glyph, a drawing and not text.
const MARK_SIZE: f32 = 30.;

/// How a view sets its type: by slot, never by size.
pub trait Type: Styled + Sized {
    /// Inter at `slot`'s size and line.
    fn slot(self, slot: Slot) -> Self {
        self.text_size(px(slot.size())).line_height(px(slot.line()))
    }

    /// Geist Mono (`mono`, from [`mono`]) at `slot`'s code size, on its line:
    /// a path, a command, a diff, a hash, a model id.
    fn code(self, slot: Slot, mono: impl Into<SharedString>) -> Self {
        self.font_family(mono)
            .text_size(px(slot.code_size()))
            .line_height(px(slot.line()))
    }

    /// Inter named (`sans`, from [`sans`]) at `slot`, inside a code island
    /// that would otherwise hand its face down: a code block's language label.
    fn sans(self, slot: Slot, sans: impl Into<SharedString>) -> Self {
        self.font_family(sans).slot(slot)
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

    /// The About mark: the prompt's chevron in the code face, 30 px.
    fn mark(self, mono: impl Into<SharedString>) -> Self {
        self.font_family(mono).text_size(px(MARK_SIZE)).strong()
    }
}

impl<T: Styled> Type for T {}

/// The spacing scale (`app.md` §4): the vertical rhythm of the window on a
/// 4 px grid. A row the pointer picks is one height everywhere, a control
/// another, and the space between sections, between a heading and its rows,
/// and inside a panel's edge is one of five steps. Inside a row, the gap
/// between an icon and its word may still be 6 or 10.
pub mod space {
    /// Between an icon and its word, under a heading.
    pub const XS: f32 = 4.;
    /// Between a row's parts; a tab's padding; a menu's inner inset.
    pub const S: f32 = 8.;
    /// A row's side padding; a heading's room above its rows.
    pub const M: f32 = 12.;
    /// A panel's inset: the sidebar's, the pane's, a popover's, a sheet's.
    pub const L: f32 = 16.;
    /// Between sections; a page's padding.
    pub const XL: f32 = 24.;
    /// A row the pointer picks: a session, a file, a setting, a menu item.
    pub const ROW: f32 = 32.;
    /// A control: a button, a toolbar's button, a fold row, a search field.
    pub const CONTROL: f32 = 28.;
}

/// The gap between an answer's blocks.
const BLOCK_GAP: f32 = 10.;

/// A Markdown heading's size by level (§9.8): h1 `Title`, h2 `Heading`, and
/// h3 and everything below it the body's size, set apart by weight and the
/// space around it.
fn heading_size(level: u8) -> Pixels {
    px(match level {
        1 => Slot::Title.size(),
        2 => Slot::Heading.size(),
        _ => Slot::Body.size(),
    })
}

/// How an answer's Markdown looks (§9.8): the heading scale, a 10 px gap
/// between blocks, inline code on `raised` in `text`, fenced code in `surface`
/// with a `line` border and the syntax colours of the tokens, tables with
/// `line` borders under a `hint` header. Links, rules, quote bars and the
/// colour of the body come from the theme (`theme_config`); what the library
/// does not style is listed in `docs/backlog.md`.
pub fn text_view_style(cx: &App) -> TextViewStyle {
    let t = tokens(cx);
    let code_block = StyleRefinement::default()
        .bg(t.surface)
        .border_1()
        .border_color(t.line)
        .rounded(px(8.))
        .code(Slot::Body, mono(cx));
    let table = StyleRefinement::default()
        .border_1()
        .border_color(t.line)
        .rounded(px(8.));
    let table_head = StyleRefinement::default().text_color(t.hint);
    // A gap is in rems, and the window's rem is the theme's font size.
    let rem = cx.theme().font_size.as_f32();
    TextViewStyle {
        highlight_theme: highlight_theme(cx),
        is_dark: t.dark,
        ..TextViewStyle::default()
    }
    .paragraph_gap(rems(BLOCK_GAP / rem))
    .heading_font_size(|level, _| heading_size(level))
    .code_block(code_block)
    .table(table)
    .table_head(table_head)
    .inline_code(HighlightStyle {
        color: Some(t.text),
        background_color: Some(t.raised),
        ..HighlightStyle::default()
    })
}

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
fn theme_config(name: &str, t: &Tokens, font: &str, mono: &str) -> serde_json::Value {
    let clear = hex(t.clear());
    json!({
        "name": name,
        "mode": if t.dark { "dark" } else { "light" },
        "font.size": Slot::Ui.size(),
        "font.family": font,
        "mono_font.family": mono,
        "mono_font.size": Slot::Ui.code_size(),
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

const DARK: &str = "Lulu Dark";
const LIGHT: &str = "Lulu Light";

/// Register both token sets with gpui-kit and put the dark one in force.
pub fn install(cx: &mut App) -> anyhow::Result<()> {
    if let Err(e) = cx
        .text_system()
        .add_fonts(BUNDLED_FONTS.iter().map(|b| Cow::Borrowed(*b)).collect())
    {
        tracing::warn!("the embedded fonts were not registered: {e}");
    }
    let set = json!({
        "name": "Lulu",
        "author": "lulu",
        "themes": [
            theme_config(DARK, &Tokens::dark(), UI_FONT, MONO_FONT),
            theme_config(LIGHT, &Tokens::light(), UI_FONT, MONO_FONT),
        ]
    });
    ThemeRegistry::global_mut(cx).load_themes_from_str(&set.to_string())?;
    let (dark, light) = {
        let themes = ThemeRegistry::global(cx).themes();
        (themes.get(DARK).cloned(), themes.get(LIGHT).cloned())
    };
    let (Some(dark), Some(light)) = (dark, light) else {
        anyhow::bail!("the theme was not registered");
    };
    {
        let theme = Theme::global_mut(cx);
        theme.dark_theme = dark;
        theme.light_theme = light;
    }
    set_dark(true, None, cx);
    Ok(())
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

/// Put the dark or the light set in force.
pub fn set_dark(dark: bool, window: Option<&mut Window>, cx: &mut App) {
    cx.set_global(if dark {
        Tokens::dark()
    } else {
        Tokens::light()
    });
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

    /// `app.md` §4: a role is one thing in both sets. Each colour role keeps
    /// its hue (what it means: green is done, red failed, amber attention,
    /// orange Lulu, blue auto, violet ahead), the text roles keep their order of
    /// contrast with the ground, and the surfaces keep their order, so an
    /// element painted by role reads the same in dark and light.
    #[test]
    fn each_role_means_the_same_in_both_sets() {
        for (role, from, to) in [
            (Role::Accent, 10., 30.),
            (Role::Ok, 90., 120.),
            (Role::Warn, 35., 50.),
            (Role::Err, 348., 12.),
            (Role::Ahead, 250., 275.),
            (Role::ModeManual, 65., 90.),
            (Role::ModeAuto, 205., 230.),
            (Role::ModeBypass, 348., 12.),
            (Role::TagPath, 210., 235.),
            (Role::ChipImage, 15., 35.),
            (Role::ChipPaste, 165., 190.),
        ] {
            for t in [Tokens::dark(), Tokens::light()] {
                let degrees = hue(t.of(role));
                assert!(
                    within(degrees, from, to),
                    "{role:?} is {degrees:.0}° in the {} set, not {from}..{to}",
                    if t.dark { "dark" } else { "light" }
                );
            }
        }
        for t in [Tokens::dark(), Tokens::light()] {
            let name = if t.dark { "dark" } else { "light" };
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

    #[test]
    fn a_role_is_not_a_value() {
        let t = Tokens::dark();
        assert_eq!(t.of(Role::ModeBypass), t.of(Role::Err), "same red");
        assert_ne!(Role::ModeBypass, Role::Err, "two roles");
        for role in Role::ALL {
            let _ = t.of(role);
        }
    }

    #[test]
    fn both_sets_reach_gpui_kit() {
        for t in [Tokens::dark(), Tokens::light()] {
            let config = theme_config("t", &t, UI_FONT, MONO_FONT);
            assert_eq!(config["colors"]["background"], hex(t.bg));
            assert_eq!(config["colors"]["primary.background"], hex(t.accent));
            assert_eq!(config["colors"]["sidebar.background"], hex(t.sunk));
            assert_eq!(config["highlight"]["editor.background"], hex(t.surface));
            assert_eq!(config["font.family"], UI_FONT);
            assert_eq!(config["mono_font.family"], MONO_FONT);
        }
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
        const WAYS: [&str; 26] = [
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
            "ColorName",
            ".theme()",
            "ActiveTheme",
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
            "ColorName::Orange.scale(500)",
            "cx.theme().red",
            "use gpui_kit::component::ActiveTheme as _;",
            "\"#ff7033\"",
        ] {
            assert!(makes_a_colour(planted), "{planted}");
        }
        for fine in [
            "div().bg(t.surface)",
            "tokens(cx).err",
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

    #[test]
    fn the_scale_is_the_spec_values() {
        assert_eq!(Slot::Body.size(), 14.);
        assert_eq!(Slot::Body.line(), 22.);
        assert_eq!(Slot::Ui.size(), 13.);
        assert_eq!(Slot::Meta.line(), 16.);
        assert_eq!(Slot::Body.code_size(), 13., "a code span in prose");
        assert_eq!(Slot::Ui.code_size(), 12., "a path in a step row");
        assert_eq!(Slot::Meta.code_size(), 12., "never under 12");
        let mut last = f32::MAX;
        for slot in Slot::ALL {
            assert!(slot.size() < last, "{slot:?} is out of order");
            assert!(slot.size() >= 12., "{slot:?} is under 12 px");
            assert_eq!(slot.size().fract(), 0., "{slot:?} is not a whole pixel");
            assert!(slot.line() > slot.size(), "{slot:?} has no leading");
            last = slot.size();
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
        for path in files.iter().filter(|path| !path.ends_with("src/theme.rs")) {
            let source = std::fs::read_to_string(path).unwrap();
            for (line, code) in production_lines(&source) {
                if sets_type_by_value(code) {
                    offenders.push(format!("{}:{line}: {}", path.display(), code.trim()));
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "type is set by value outside theme.rs; use a slot (`Type`) instead:\n{}",
            offenders.join("\n")
        );
    }

    /// `app.md` §4: every colour is a token, and nothing outside this module
    /// names one.
    #[test]
    fn no_other_module_names_a_colour() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        rust_files(&src, &mut files);
        assert!(files.len() > 5, "{files:?}");
        let mut offenders = Vec::new();
        for path in files.iter().filter(|path| !path.ends_with("src/theme.rs")) {
            let source = std::fs::read_to_string(path).unwrap();
            for (line, code) in production_lines(&source) {
                if makes_a_colour(code) {
                    offenders.push(format!("{}:{line}: {}", path.display(), code.trim()));
                }
            }
        }
        assert!(
            offenders.is_empty(),
            "a colour is named outside theme.rs; add a token there instead:\n{}",
            offenders.join("\n")
        );
    }
}
