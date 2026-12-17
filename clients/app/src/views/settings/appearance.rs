//! Settings › Appearance (`app.md` §10): the colour mode as three pictures,
//! the theme (a preset, with import, copy and reset), the accent, background
//! and foreground as `#rrggbb` boxes for the mode on show, and the window's
//! font and text size. The mode is `ui.theme`, which the terminal reads too; the rest is
//! `app.appearance`, the user's own (a project's config cannot set it). Every
//! change is one [`AppearanceLook`] put in force (`theme::apply`) and saved, through
//! [`SettingsSheet::set_look`].

use std::cell::Cell;
use std::fmt::Write as _;
use std::rc::Rc;

use agent::config::{ThemeChoice, ThemePreset};
use gpui_kit::component::input::InputState;
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use gpui_kit::component::{h_flex, v_flex, IndexPath};
use gpui_kit::{
    div, px, AnyElement, App, AppContext as _, Bounds, ClipboardItem, Context, Div, Entity,
    FocusHandle, Focusable as _, IntoElement as _, ParentElement as _, Pixels, Point, SharedString,
    Styled as _, Subscription, Window,
};

use super::kit::{self, Tone};
use super::picker;
use super::{SettingsSheet, TextBox};
use crate::icons::Chrome;
use crate::keymap::TextStep;
use crate::nav_sections::NavSection;
use crate::settings::Saver;
use crate::theme::presets::{self, Swatch};
use crate::theme::{self, AppearanceLook, Colour, Font, Hex, Refusal, TextSize, Tokens, Type as _};

/// The page's group heading.
pub(super) const VISUAL_STYLE: &str = "Visual style";
/// What the Colour mode row says it does.
pub(super) const MODE_DESCRIPTION: &str = "Follow the system, or stay light or dark.";
/// What the Theme row says it does.
const THEME_DESCRIPTION: &str = "Start with a preset, then adjust its colours and font.";
/// What the Accent row says it does.
pub(super) const ACCENT_DESCRIPTION: &str = "Links, the send button and the meter.";
/// What the Background row says it does.
pub(super) const BACKGROUND_DESCRIPTION: &str = "The colour behind the app's content.";
/// What the Foreground row says it does.
pub(super) const FOREGROUND_DESCRIPTION: &str = "The main text colour.";
/// What the Font row says it does.
pub(super) const FONT_DESCRIPTION: &str = "The window's font. Code stays in Geist Mono.";
/// What the Font size row says it does.
pub(super) const FONT_SIZE_DESCRIPTION: &str = "How large the window's text is. 14 is the default.";

/// The Theme select's width.
const PRESET_WIDTH: f32 = 200.;
/// The Accent select's width.
const ACCENT_WIDTH: f32 = 130.;
/// The Font select's width.
const FONT_WIDTH: f32 = 220.;
/// The Font size select's width.
const SIZE_WIDTH: f32 = 160.;

/// The colours a person adjusts, each a box on the page (`a.accent`,
/// `a.background`, `a.foreground`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AdjustedColour {
    Accent,
    Background,
    Foreground,
}

impl AdjustedColour {
    pub(super) const fn label(self) -> &'static str {
        match self {
            Self::Accent => "Accent",
            Self::Background => "Background",
            Self::Foreground => "Foreground",
        }
    }

    /// The id of this colour's row.
    const fn row(self) -> &'static str {
        match self {
            Self::Accent => "appearance-accent",
            Self::Background => "appearance-background",
            Self::Foreground => "appearance-foreground",
        }
    }

    /// This colour's place among the three, in a list kept for each.
    const fn index(self) -> usize {
        match self {
            Self::Accent => 0,
            Self::Background => 1,
            Self::Foreground => 2,
        }
    }

    /// The id of the dot that opens this colour's picker.
    const fn dot(self) -> &'static str {
        match self {
            Self::Accent => "appearance-accent-dot",
            Self::Background => "appearance-background-dot",
            Self::Foreground => "appearance-foreground-dot",
        }
    }

    /// What the dot is called to a person using it.
    const fn pick(self) -> &'static str {
        match self {
            Self::Accent => "Pick the accent colour",
            Self::Background => "Pick the background colour",
            Self::Foreground => "Pick the foreground colour",
        }
    }

    /// The key of this colour's box in the sheet's fields.
    const fn key(self) -> &'static str {
        match self {
            Self::Accent => "a.accent",
            Self::Background => "a.background",
            Self::Foreground => "a.foreground",
        }
    }

    /// The text this colour's box shows in one mode: what the person gave, or
    /// the preset's own colour.
    pub(super) fn shown(self, look: &AppearanceLook, dark: bool) -> String {
        let own = presets::palette(look.preset(), dark);
        let adjust = look.adjustment(dark);
        match self {
            Self::Accent => adjust.accent.unwrap_or(own.accent),
            Self::Background => adjust.background.unwrap_or(own.bg),
            Self::Foreground => adjust.foreground.unwrap_or(own.text),
        }
        .to_string()
    }

    /// `look` with `taken` (`None` clears it) as this colour in `dark`'s mode:
    /// a background that mode cannot serve is refused.
    pub(super) fn put(
        self,
        look: AppearanceLook,
        dark: bool,
        taken: Option<Hex>,
    ) -> Result<AppearanceLook, Refusal> {
        match self {
            Self::Accent => Ok(look.with_accent(dark, taken)),
            Self::Foreground => Ok(look.with_foreground(dark, taken)),
            Self::Background => look.with_background(dark, taken),
        }
    }
}

// -- the selects' items -----------------------------------------------------

/// A preset in the Theme select: its name after an `Aa` chip in the preset's
/// own ground, text and accent. The chip's border is the `line` of the page
/// it was made for, so it is read, drawn, in the item itself.
#[derive(Clone)]
struct PresetItem {
    preset: ThemePreset,
    swatch: Swatch,
    line: Colour,
}

impl PresetItem {
    fn drawn(&self) -> Div {
        h_flex()
            .gap(px(8.))
            .items_center()
            .child(chip(self.swatch, self.line))
            .child(presets::name(self.preset))
    }
}

/// The `Aa` of a preset: 22 × 16, the preset's ground, an `A` in its text and
/// an `a` in its accent.
fn chip(swatch: Swatch, line: Colour) -> Div {
    h_flex()
        .flex_none()
        .w(px(22.))
        .h(px(16.))
        .rounded(px(4.))
        .border_1()
        .border_color(line)
        .bg(swatch.bg)
        .items_center()
        .justify_center()
        .swatch()
        .strong()
        .child(div().text_color(swatch.text).child("A"))
        .child(div().text_color(swatch.accent).child("a"))
}

impl gpui_kit::component::searchable_list::SearchableListItem for PresetItem {
    type Value = ThemePreset;

    fn title(&self) -> SharedString {
        presets::name(self.preset).into()
    }

    fn display_title(&self) -> Option<AnyElement> {
        Some(self.drawn().into_any_element())
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl gpui_kit::IntoElement {
        self.drawn()
    }

    fn value(&self) -> &ThemePreset {
        &self.preset
    }
}

/// What the Accent select can hold: one of the preset's named accents (by
/// place in its list), or a colour typed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Accented {
    Named(usize),
    Custom,
}

/// An accent in the Accent select: its dot in the mode on show, then its name.
/// `Custom` has a hollow dot.
#[derive(Clone)]
struct AccentItem {
    which: Accented,
    name: &'static str,
    dot: Option<Colour>,
    ring: Colour,
}

impl AccentItem {
    fn drawn(&self) -> Div {
        let dot = div()
            .flex_none()
            .size(px(10.))
            .rounded_full()
            .border_1()
            .border_color(self.ring);
        h_flex()
            .gap(px(8.))
            .items_center()
            .child(match self.dot {
                Some(colour) => dot.bg(colour),
                None => dot,
            })
            .child(self.name)
    }
}

impl gpui_kit::component::searchable_list::SearchableListItem for AccentItem {
    type Value = Accented;

    fn title(&self) -> SharedString {
        self.name.into()
    }

    fn display_title(&self) -> Option<AnyElement> {
        Some(self.drawn().into_any_element())
    }

    fn render(&self, _: &mut Window, _: &mut App) -> impl gpui_kit::IntoElement {
        self.drawn()
    }

    fn value(&self) -> &Accented {
        &self.which
    }
}

/// A face in the Font select: Inter, the system's, or an installed family.
#[derive(Clone)]
struct FontItem {
    font: Font,
    title: SharedString,
}

impl gpui_kit::component::searchable_list::SearchableListItem for FontItem {
    type Value = Font;

    fn title(&self) -> SharedString {
        self.title.clone()
    }

    fn value(&self) -> &Font {
        &self.font
    }
}

/// What the Font size select can hold: the default, or one of the sizes. The
/// default and its own size are two items that both give the default; the
/// select shows the first while the size is the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SizeChoice {
    Default,
    Size(TextSize),
}

impl SizeChoice {
    /// The item the select shows for `size`.
    const fn of(size: TextSize) -> Self {
        if size.is_default() {
            Self::Default
        } else {
            Self::Size(size)
        }
    }

    /// The size this item gives.
    const fn size(self) -> TextSize {
        match self {
            Self::Default => TextSize::DEFAULT,
            Self::Size(size) => size,
        }
    }
}

/// An item of the Font size select.
#[derive(Clone)]
struct SizeItem {
    choice: SizeChoice,
}

impl gpui_kit::component::searchable_list::SearchableListItem for SizeItem {
    type Value = SizeChoice;

    fn title(&self) -> SharedString {
        match self.choice {
            SizeChoice::Default => format!("Default · {} px", TextSize::DEFAULT.px()),
            SizeChoice::Size(size) => format!("{} px", size.px()),
        }
        .into()
    }

    fn value(&self) -> &SizeChoice {
        &self.choice
    }
}

/// The Font size select's items: Default, then each size in order.
fn size_items() -> Sizes {
    std::iter::once(SizeChoice::Default)
        .chain(
            TextSize::RANGE
                .filter_map(TextSize::new)
                .map(SizeChoice::Size),
        )
        .map(|choice| SizeItem { choice })
        .collect()
}

type Presets = Vec<PresetItem>;
type Accents = Vec<AccentItem>;
type Fonts = gpui_kit::component::searchable_list::SearchableVec<FontItem>;
type Sizes = Vec<SizeItem>;

/// A select with what it listens to.
type Chooser<D> = (Entity<SelectState<D>>, Subscription);

/// What the Appearance page keeps between draws: its four selects, made the
/// first time it is drawn (the font list is read then, never at boot), and
/// what their items were made for.
#[derive(Default)]
pub(super) struct AppearancePageState {
    preset: Option<Chooser<Presets>>,
    /// The mode and `line` the preset items were drawn for.
    preset_for: Option<(bool, Colour)>,
    accent: Option<Chooser<Accents>>,
    /// The preset, mode and `line` the accent items were made for.
    accent_for: Option<(ThemePreset, bool, Colour)>,
    /// `Custom` was chosen in the accent select and no colour typed yet.
    custom: bool,
    font: Option<Chooser<Fonts>>,
    /// The Font select's own focus handle while its menu is shut.
    font_trigger: Option<FocusHandle>,
    size: Option<Chooser<Sizes>>,
    /// The colour picker, while it is open.
    pub(super) picker: Option<picker::OpenPicker>,
    /// Where each colour's dot was last drawn, in [`AdjustedColour::index`] order: a
    /// press on one is that dot's, not a press outside the picker.
    dots: [Rc<Cell<Option<Bounds<Pixels>>>>; 3],
    /// Where each colour's pill (its dot and its box) was last drawn, in the
    /// same order: what the picker hangs from, and a press in its own pill's
    /// box is not a press outside it.
    pills: [Rc<Cell<Option<Bounds<Pixels>>>>; 3],
}

impl AppearancePageState {
    /// Whether `at` is on one of the colours' dots.
    pub(super) fn on_a_dot(&self, at: Point<Pixels>) -> bool {
        self.dots
            .iter()
            .any(|dot| dot.get().is_some_and(|bounds| bounds.contains(&at)))
    }

    /// Where `which`'s pill was last drawn.
    pub(super) fn pill_of(&self, which: AdjustedColour) -> Option<Bounds<Pixels>> {
        self.pills[which.index()].get()
    }

    /// Whether `at` is on `which`'s own pill.
    pub(super) fn on_its_pill(&self, which: AdjustedColour, at: Point<Pixels>) -> bool {
        self.pill_of(which)
            .is_some_and(|bounds| bounds.contains(&at))
    }
}

// -- the art ----------------------------------------------------------------

/// The art of a picture: the room of a window in `tokens`, drawn small. A sidebar
/// strip in `sunk` with two `line` bars, the room in `bg` with a `muted` and
/// two `line` bars, and a `surface` box with a `line` border and an `accent`
/// dot.
fn room(tokens: &Tokens) -> Div {
    let bar = |colour: Colour, width: f32| {
        div()
            .h(px(3.))
            .w(px(width))
            .rounded_full()
            .bg(colour)
            .flex_none()
    };
    h_flex()
        .w(px(ART.0))
        .h(px(ART.1))
        .flex_none()
        .bg(tokens.bg)
        .child(
            v_flex()
                .flex_none()
                .w(px(20.))
                .h_full()
                .bg(tokens.sunk)
                .p(px(4.))
                .gap(px(3.))
                .child(bar(tokens.line, 12.))
                .child(bar(tokens.line, 9.)),
        )
        .child(
            v_flex()
                .flex_1()
                .h_full()
                .p(px(5.))
                .justify_between()
                .child(
                    v_flex()
                        .gap(px(4.))
                        .child(bar(tokens.muted, 24.))
                        .child(bar(tokens.line, 40.))
                        .child(bar(tokens.line, 32.)),
                )
                .child(
                    h_flex()
                        .h(px(13.))
                        .px(px(3.))
                        .items_center()
                        .rounded(px(3.))
                        .border_1()
                        .border_color(tokens.line)
                        .bg(tokens.surface)
                        .child(div().size(px(6.)).rounded_full().bg(tokens.accent)),
                ),
        )
}

/// The size of a picture's art: the picture less its 1 px border.
const ART: (f32, f32) = (kit::PICTURE_SIZE.0 - 2., kit::PICTURE_SIZE.1 - 2.);

/// The System picture: the left half of the light room beside the right half
/// of the dark one.
fn halves(light_tokens: &Tokens, dark_tokens: &Tokens) -> Div {
    let half = ART.0 / 2.;
    h_flex()
        .w(px(ART.0))
        .h(px(ART.1))
        .child(
            div()
                .flex_none()
                .w(px(half))
                .h(px(ART.1))
                .overflow_hidden()
                .child(room(light_tokens)),
        )
        .child(
            div()
                .flex_none()
                .w(px(half))
                .h(px(ART.1))
                .overflow_hidden()
                .child(room(dark_tokens).ml(px(-half))),
        )
}

impl AppearancePageState {
    /// The accent box was left holding what it showed: `Custom` was chosen
    /// and nothing typed, so the select goes back to the accent in force.
    pub(super) fn custom_left_unchanged(&mut self) -> bool {
        std::mem::take(&mut self.custom)
    }
}

// -- the page ---------------------------------------------------------------

impl SettingsSheet {
    /// The Theme select, made the first time and moved to the look's preset
    /// after, its items redrawn when the mode or the page's `line` changed.
    fn preset_select(
        &mut self,
        look: &AppearanceLook,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SelectState<Presets>> {
        let items = |tokens: &Tokens| -> Presets {
            ThemePreset::ALL
                .into_iter()
                .map(|preset| PresetItem {
                    preset,
                    swatch: presets::swatch(preset, tokens.dark),
                    line: tokens.line,
                })
                .collect()
        };
        let want = look.preset();
        if let Some((state, _)) = &self.appearance.preset {
            let state = state.clone();
            if self.appearance.preset_for != Some((tokens.dark, tokens.line)) {
                state.update(cx, |state, cx| state.set_items(items(tokens), window, cx));
                self.appearance.preset_for = Some((tokens.dark, tokens.line));
            }
            if state.read(cx).selected_value() != Some(&want) {
                state.update(cx, |state, cx| state.set_selected_value(&want, window, cx));
            }
            return state;
        }
        let items = items(tokens);
        let at = items.iter().position(|item| item.preset == want);
        let state = cx.new(|cx| SelectState::new(items, at.map(IndexPath::new), window, cx));
        let subscription = cx.subscribe_in(
            &state,
            window,
            |settings, _, event: &SelectEvent<Presets>, window, cx| {
                if let SelectEvent::Confirm(Some(preset)) = event {
                    settings.choose_preset(*preset, window, cx);
                }
            },
        );
        self.appearance.preset_for = Some((tokens.dark, tokens.line));
        self.appearance.preset = Some((state.clone(), subscription));
        state
    }

    /// The Accent select: the preset's accents and `Custom`.
    fn accent_select(
        &mut self,
        look: &AppearanceLook,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SelectState<Accents>> {
        let items = |preset: ThemePreset, tokens: &Tokens| -> Accents {
            let mut items: Accents = presets::accents(preset)
                .iter()
                .enumerate()
                .map(|(at, accent)| AccentItem {
                    which: Accented::Named(at),
                    name: accent.name,
                    dot: Some(
                        if tokens.dark {
                            accent.dark
                        } else {
                            accent.light
                        }
                        .colour(),
                    ),
                    ring: tokens.line,
                })
                .collect();
            items.push(AccentItem {
                which: Accented::Custom,
                name: "Custom",
                dot: None,
                ring: tokens.hint,
            });
            items
        };
        let want = if self.appearance.custom {
            Accented::Custom
        } else {
            named_accent(look)
        };
        let key = (look.preset(), tokens.dark, tokens.line);
        if let Some((state, _)) = &self.appearance.accent {
            let state = state.clone();
            // `set_items` keeps the selected *index*, and the shown title is
            // read by it: after new items the choice is made again, whatever
            // value the select says it holds.
            let renewed = self.appearance.accent_for != Some(key);
            if renewed {
                state.update(cx, |state, cx| {
                    state.set_items(items(look.preset(), tokens), window, cx);
                });
                self.appearance.accent_for = Some(key);
            }
            if renewed || state.read(cx).selected_value() != Some(&want) {
                state.update(cx, |state, cx| state.set_selected_value(&want, window, cx));
            }
            return state;
        }
        let items = items(look.preset(), tokens);
        let at = items.iter().position(|item| item.which == want);
        let state = cx.new(|cx| SelectState::new(items, at.map(IndexPath::new), window, cx));
        let subscription = cx.subscribe_in(
            &state,
            window,
            |settings, _, event: &SelectEvent<Accents>, window, cx| {
                if let SelectEvent::Confirm(Some(accent)) = event {
                    settings.choose_accent(*accent, window, cx);
                }
            },
        );
        self.appearance.accent_for = Some(key);
        self.appearance.accent = Some((state.clone(), subscription));
        state
    }

    /// Whether the Font menu is open.
    pub(super) fn font_menu_open(&self, window: &Window, cx: &App) -> bool {
        match (&self.appearance.font, &self.appearance.font_trigger) {
            (Some((state, _)), Some(trigger)) => kit::menu_is_open(state, trigger, window, cx),
            _ => false,
        }
    }

    /// The Font select: Inter, System, then the installed families, which are
    /// read the first time.
    fn font_select(
        &mut self,
        look: &AppearanceLook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SelectState<Fonts>> {
        let want = look.font().clone();
        if let Some((state, _)) = &self.appearance.font {
            let state = state.clone();
            if state.read(cx).selected_value() != Some(&want) {
                state.update(cx, |state, cx| state.set_selected_value(&want, window, cx));
            }
            return state;
        }
        let mut items = vec![
            FontItem {
                font: Font::Inter,
                title: "Inter".into(),
            },
            FontItem {
                font: Font::System,
                title: "System".into(),
            },
        ];
        items.extend(
            theme::fonts(cx)
                .into_iter()
                .filter(|name| name.as_ref() != "Inter")
                .map(|name| FontItem {
                    font: Font::Family(name.clone()),
                    title: name,
                }),
        );
        let at = items.iter().position(|item| item.font == want);
        let state = cx.new(|cx| {
            SelectState::new(Fonts::new(items), at.map(IndexPath::new), window, cx).searchable(true)
        });
        let subscription = cx.subscribe_in(
            &state,
            window,
            |settings, _, event: &SelectEvent<Fonts>, window, cx| {
                if let SelectEvent::Confirm(Some(font)) = event {
                    settings.choose_font(font.clone(), window, cx);
                }
            },
        );
        self.appearance.font_trigger = Some(state.read(cx).focus_handle(cx));
        self.appearance.font = Some((state.clone(), subscription));
        state
    }

    /// The Font size select: Default, then each size of [`TextSize::RANGE`].
    /// Whatever moved the size (this select, or `⌘=`, `⌘−`, `⌘0`) is shown, so
    /// the selected item follows the look at every draw.
    fn size_select(
        &mut self,
        look: &AppearanceLook,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<SelectState<Sizes>> {
        let want = SizeChoice::of(look.size());
        if let Some((state, _)) = &self.appearance.size {
            let state = state.clone();
            if state.read(cx).selected_value() != Some(&want) {
                state.update(cx, |state, cx| state.set_selected_value(&want, window, cx));
            }
            return state;
        }
        let items = size_items();
        let at = items.iter().position(|item| item.choice == want);
        let state = cx.new(|cx| SelectState::new(items, at.map(IndexPath::new), window, cx));
        let subscription = cx.subscribe_in(
            &state,
            window,
            |settings, _, event: &SelectEvent<Sizes>, window, cx| {
                if let SelectEvent::Confirm(Some(choice)) = event {
                    settings.choose_size(choice.size(), window, cx);
                }
            },
        );
        self.appearance.size = Some((state.clone(), subscription));
        state
    }

    /// The words the Font size select shows, for a test: the item at its
    /// selected place among its items.
    #[must_use]
    pub fn size_shown(&self, cx: &App) -> Option<String> {
        use gpui_kit::component::searchable_list::SearchableListItem as _;
        let (state, _) = self.appearance.size.as_ref()?;
        let at = state.read(cx).selected_index(cx)?.row;
        Some(size_items().get(at)?.title().to_string())
    }

    /// The name the Accent select shows, for a test: the item at its selected
    /// place among the items it was last given.
    #[must_use]
    pub fn accent_shown(&self, cx: &App) -> Option<&'static str> {
        let (state, _) = self.appearance.accent.as_ref()?;
        let (preset, ..) = self.appearance.accent_for?;
        let at = state.read(cx).selected_index(cx)?.row;
        let accents = presets::accents(preset);
        match at.cmp(&accents.len()) {
            std::cmp::Ordering::Less => Some(accents[at].name),
            std::cmp::Ordering::Equal => Some("Custom"),
            // An index past the last item shows nothing: the select has kept
            // a place the new items do not have.
            std::cmp::Ordering::Greater => None,
        }
    }

    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub(super) fn appearance_page(
        &mut self,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let look = theme::look(cx).clone();
        let dark = tokens.dark;
        self.keep_picker(dark, window, cx);
        let drawn = look.drawn(dark);
        let (light_room, dark_room) = (look.tokens(false), look.tokens(true));
        let chosen = self.backend.saver.config().ui.theme.unwrap_or_default();

        // The colour mode: three pictures.
        let pictures: Vec<AnyElement> = [
            (ThemeChoice::Auto, "System"),
            (ThemeChoice::Light, "Light"),
            (ThemeChoice::Dark, "Dark"),
        ]
        .into_iter()
        .enumerate()
        .map(|(at, (choice, label))| {
            let art = match choice {
                ThemeChoice::Auto => halves(&light_room, &dark_room),
                ThemeChoice::Light => room(&light_room),
                ThemeChoice::Dark => room(&dark_room),
            };
            kit::picture(
                ("colour-mode", at),
                label,
                chosen == choice,
                art,
                tokens,
                cx.listener(move |settings, _, window, cx| {
                    settings
                        .backend
                        .saver
                        .change(move |cfg| cfg.ui.theme = Some(choice));
                    theme::choose(choice, window.appearance(), Some(window), cx);
                    cx.refresh_windows();
                    settings.written(None, cx);
                }),
            )
        })
        .collect();
        let mode = kit::row(
            "appearance-mode",
            "Colour mode",
            h_flex().gap(px(8.)).children(pictures),
            Some(MODE_DESCRIPTION),
            tokens,
        );

        // The theme: a preset, and what is done with a look as a whole.
        let preset = self.preset_select(&look, tokens, window, cx);
        let name = presets::name(look.preset());
        let mut buttons = vec![
            kit::icon_button(
                "appearance-import",
                Chrome::Import,
                "Import a theme from the clipboard",
                tokens,
                cx.listener(|settings, _, window, cx| settings.import_theme(window, cx)),
            ),
            kit::icon_button(
                "appearance-copy",
                Chrome::Copy,
                "Copy this theme",
                tokens,
                cx.listener(|settings, _, _, cx| settings.copy_theme(cx)),
            ),
        ];
        if look.is_adjusted() {
            buttons.push(kit::icon_button(
                "appearance-reset",
                Chrome::Revert,
                format!("Put {name}'s colours back"),
                tokens,
                cx.listener(|settings, _, window, cx| settings.reset_theme(window, cx)),
            ));
        }
        let theme_row = kit::row(
            "appearance-theme",
            "Theme",
            h_flex()
                .gap(px(8.))
                .items_center()
                .child(
                    Select::new(&preset)
                        .id("appearance-preset")
                        .accessibility_label("Theme")
                        .w(px(PRESET_WIDTH)),
                )
                .children(buttons),
            Some(THEME_DESCRIPTION),
            tokens,
        );

        let (this, other) = if dark {
            ("dark", "light")
        } else {
            ("light", "dark")
        };
        let note = kit::note(
            "appearance-mode-note",
            format!(
                "Accent, background and foreground are {this} mode's here; {other} mode keeps its own."
            ),
            Tone::Hint,
            tokens,
        );

        // The three colours, each a box for the mode on show.
        let mut colour_box = |which: AdjustedColour| {
            let text = which.shown(&look, dark);
            self.field(
                TextBox {
                    id: which.key(),
                    value: &text,
                    placeholder: "#rrggbb",
                    masked: false,
                },
                window,
                cx,
            )
        };
        let accent_box = colour_box(AdjustedColour::Accent);
        let background_box = colour_box(AdjustedColour::Background);
        let foreground_box = colour_box(AdjustedColour::Foreground);
        let shown = |which: AdjustedColour| match which {
            AdjustedColour::Accent => drawn.accent,
            AdjustedColour::Background => drawn.background,
            AdjustedColour::Foreground => drawn.foreground,
        };
        let accent = self.accent_select(&look, tokens, window, cx);
        let dots = self.appearance.dots.clone();
        let pills = self.appearance.pills.clone();
        let mut panels = [
            AdjustedColour::Accent,
            AdjustedColour::Background,
            AdjustedColour::Foreground,
        ]
        .map(|which| self.picker_panel(which, tokens, window, cx));
        let mut colour_row = |which: AdjustedColour,
                              state: &Entity<InputState>,
                              words: &str,
                              leading: Option<AnyElement>| {
            kit::row(
                which.row(),
                which.label(),
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .children(leading)
                    .child(kit::hex_field(
                        state,
                        which.label(),
                        kit::Dot {
                            id: which.dot(),
                            label: which.pick(),
                            colour: shown(which).colour.colour(),
                            expanded: panels[which.index()].is_some(),
                            sensed: Rc::clone(&dots[which.index()]),
                            pill: Rc::clone(&pills[which.index()]),
                            on_click: Box::new(cx.listener(move |settings, _, window, cx| {
                                settings.toggle_picker(which, window, cx);
                            })),
                        },
                        panels[which.index()].take(),
                        tokens,
                        window,
                        cx,
                    )),
                Some(words),
                tokens,
            )
        };
        let accent_row = colour_row(
            AdjustedColour::Accent,
            &accent_box,
            ACCENT_DESCRIPTION,
            Some(
                Select::new(&accent)
                    .id("appearance-accent-select")
                    .accessibility_label("Accent")
                    .w(px(ACCENT_WIDTH))
                    .into_any_element(),
            ),
        );
        let background_row = colour_row(
            AdjustedColour::Background,
            &background_box,
            BACKGROUND_DESCRIPTION,
            None,
        );
        let foreground_row = colour_row(
            AdjustedColour::Foreground,
            &foreground_box,
            FOREGROUND_DESCRIPTION,
            None,
        );

        let font = self.font_select(&look, window, cx);
        let font_row = kit::row(
            "appearance-font",
            "Font",
            Select::new(&font)
                .id("appearance-font-select")
                .accessibility_label("Font")
                .search_placeholder("Find a font")
                .w(px(FONT_WIDTH)),
            Some(FONT_DESCRIPTION),
            tokens,
        );

        let size = self.size_select(&look, window, cx);
        let size_row = kit::row(
            "appearance-font-size",
            "Font size",
            Select::new(&size)
                .id("appearance-size-select")
                .accessibility_label("Font size")
                .w(px(SIZE_WIDTH)),
            Some(FONT_SIZE_DESCRIPTION),
            tokens,
        );

        let body = vec![
            kit::heading(VISUAL_STYLE, tokens).into_any_element(),
            kit::rows(vec![mode, theme_row], tokens),
            note,
            kit::rows(
                vec![
                    accent_row,
                    background_row,
                    foreground_row,
                    font_row,
                    size_row,
                ],
                tokens,
            ),
        ];
        kit::page(
            &self.scroll,
            "appearance",
            NavSection::Appearance.name(),
            body,
            tokens,
        )
    }

    // -- what the controls do ------------------------------------------------

    /// Put `look` in force and save it as `app.appearance`, saying `message`
    /// once it is written. The accent select goes back to showing what the
    /// look holds.
    fn set_look(
        &mut self,
        look: AppearanceLook,
        message: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.appearance.custom = false;
        self.keep_look(look, message, window, cx);
    }

    /// [`Self::set_look`] for a change that is not of the accent (the text
    /// size): a `Custom` accent being edited stays what the select shows.
    fn keep_look(
        &mut self,
        look: AppearanceLook,
        message: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        put_in_force(look, &self.backend.saver, window, cx);
        self.written(message, cx);
    }

    /// A preset was chosen: its colours in both modes, every adjustment
    /// cleared, the font and the text size kept.
    fn choose_preset(&mut self, preset: ThemePreset, window: &mut Window, cx: &mut Context<Self>) {
        let look = theme::look(cx).clone();
        // Choosing the preset in force again changes nothing (the select
        // confirms a re-pick): Reset is what puts its colours back.
        if look.preset() == preset {
            return;
        }
        let message = if look.is_adjusted() {
            "Your colour adjustments were cleared.".to_string()
        } else {
            format!("Theme: {}.", presets::name(preset))
        };
        self.set_look(look.with_preset(preset), Some(message), window, cx);
    }

    /// An accent was chosen: a named one in both modes, or `Custom`, which
    /// gives the accent box the keyboard.
    fn choose_accent(&mut self, accent: Accented, window: &mut Window, cx: &mut Context<Self>) {
        let look = theme::look(cx).clone();
        match accent {
            Accented::Named(at) => {
                let Some(named) = presets::accents(look.preset()).get(at) else {
                    return;
                };
                let message = format!("Accent: {}.", named.name);
                self.set_look(look.with_named_accent(named), Some(message), window, cx);
            }
            Accented::Custom => {
                self.appearance.custom = true;
                if let Some(input) = self.input_of("a.accent") {
                    input.update(cx, |state, cx| state.focus(window, cx));
                }
                cx.notify();
            }
        }
    }

    /// A face was chosen.
    fn choose_font(&mut self, font: Font, window: &mut Window, cx: &mut Context<Self>) {
        let look = theme::look(cx).clone();
        let message = format!(
            "Font: {}.",
            match &font {
                Font::Inter => "Inter",
                Font::System => "System",
                Font::Family(name) => name.as_ref(),
            }
        );
        self.set_look(look.with_font(font), Some(message), window, cx);
    }

    /// A size was chosen: put in force and saved, saying nothing (the select
    /// shows it). The size already in force changes nothing, but the select
    /// shows the size again, as `Default · 14 px` for 14.
    fn choose_size(&mut self, size: TextSize, window: &mut Window, cx: &mut Context<Self>) {
        let look = theme::look(cx).clone();
        if look.size() == size {
            return cx.notify();
        }
        self.keep_look(look.with_size(size), None, window, cx);
    }

    /// The text size was stepped by a key while this sheet is up: put in force
    /// and saved, and the select follows at the next draw. At an end there is
    /// nowhere to go and nothing happens.
    pub(in crate::views) fn step_size(
        &mut self,
        step: TextStep,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(look) = stepped(theme::look(cx), step) {
            self.keep_look(look, None, window, cx);
        }
    }

    /// One of the three colours was left holding `text`: parsed here, then
    /// taken by [`Self::take_colour`]. A colour that is not `#rrggbb` is
    /// refused in the status line and the box shows the saved colour again.
    pub(super) fn save_colour(
        &mut self,
        which: AdjustedColour,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = text.trim();
        let parsed = if text.is_empty() {
            Ok(None)
        } else {
            Hex::read(text).map(Some)
        };
        match parsed {
            Ok(taken) => {
                let dark = theme::tokens(cx).dark;
                self.take_colour(which, dark, taken, window, cx);
            }
            Err(refusal) => self.say(Tone::Err, refusal.to_string(), cx),
        }
    }

    /// `taken` (`None` clears the adjustment) for `which`, in `dark`'s mode (the
    /// one on show, or the one a picker was opened for): a background the mode
    /// cannot serve is refused in the status line; otherwise it is put in force
    /// and saved with its status words.
    pub(super) fn take_colour(
        &mut self,
        which: AdjustedColour,
        dark: bool,
        taken: Option<Hex>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let look = which.put(theme::look(cx).clone(), dark, taken);
        let mode = if dark { "dark" } else { "light" };
        match look {
            Ok(look) => {
                let message = if taken.is_some() {
                    format!("{} saved for {mode} mode.", which.label())
                } else {
                    format!(
                        "{} is {}'s again in {mode} mode.",
                        which.label(),
                        presets::name(look.preset())
                    )
                };
                self.set_look(look, Some(message), window, cx);
            }
            Err(refusal) => self.say(Tone::Err, refusal.to_string(), cx),
        }
    }

    /// Put the look on the clipboard as one line of text.
    fn copy_theme(&mut self, cx: &mut Context<Self>) {
        let line = theme::look(cx).share();
        cx.write_to_clipboard(ClipboardItem::new_string(line));
        self.say(Tone::Muted, "Theme copied.", cx);
    }

    /// Take the look the clipboard holds, if it holds one: a refusal changes
    /// nothing. A font that is not installed here leaves the font in use. The
    /// text size in force stays whatever the line is.
    fn import_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return self.say(Tone::Err, "The clipboard holds no text.", cx);
        };
        let current = theme::look(cx).clone();
        let taken =
            AppearanceLook::from_share(&text, &current, |name| theme::font_installed(name, cx));
        match taken {
            Ok((look, missing)) => {
                let mut message = format!("Theme imported: {}.", presets::name(look.preset()));
                if let Some(font) = missing {
                    let _ = write!(
                        message,
                        " Its font, {font}, is not installed here, so the font stays."
                    );
                }
                self.set_look(look, Some(message), window, cx);
            }
            Err(refusal) => self.say(Tone::Err, refusal.to_string(), cx),
        }
    }

    /// Put the preset's own colours back in both modes; the font stays.
    fn reset_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let look = theme::look(cx).clone().cleared();
        let message = format!("{}'s colours are back.", presets::name(look.preset()));
        self.set_look(look, Some(message), window, cx);
    }
}

/// Put `look` in force and hand it to `saver` as `app.appearance`, to be
/// written by [`Saver::flush`]: what a choice on this page and a text-size key
/// pressed anywhere in the window both do.
pub(in crate::views) fn put_in_force(
    look: AppearanceLook,
    saver: &Saver,
    window: &mut Window,
    cx: &mut App,
) {
    let settings = look.settings();
    saver.change(move |cfg| cfg.app.appearance.clone_from(&settings));
    theme::apply(look, Some(window), cx);
    cx.refresh_windows();
}

/// Put `look` in force in every window without saving it: what a colour being
/// picked shows while the pointer is still down. The pick is saved when it is
/// let go ([`SettingsSheet::commit_pick`]).
pub(in crate::views) fn preview_look(look: AppearanceLook, window: &mut Window, cx: &mut App) {
    theme::apply(look, Some(window), cx);
    cx.refresh_windows();
}

/// The look in force after `step`, or `None` when the step goes nowhere (an
/// end of the range, Reset at the default).
pub(in crate::views) fn stepped(look: &AppearanceLook, step: TextStep) -> Option<AppearanceLook> {
    Some(look.clone().with_size(step.from(look.size())?))
}

/// The named accent of the preset the look draws in both modes, or `Custom`.
fn named_accent(look: &AppearanceLook) -> Accented {
    let own = |dark: bool| presets::palette(look.preset(), dark).accent;
    let held = |dark: bool| look.adjustment(dark).accent.unwrap_or_else(|| own(dark));
    presets::accents(look.preset())
        .iter()
        .position(|accent| accent.dark == held(true) && accent.light == held(false))
        .map_or(Accented::Custom, Accented::Named)
}

#[cfg(test)]
impl SettingsSheet {
    /// The Appearance page's lists, for a test: each one's entity and value
    /// chosen, and the mode the preset's and the accent's items were made for.
    pub(super) fn appearance_lists(&self, cx: &App) -> Vec<super::tests::ListShown> {
        use super::tests::ListShown;
        let page = &self.appearance;
        let mode = |dark: bool| format!("dark {dark}");
        let mut lists = Vec::new();
        if let Some((state, _)) = &page.preset {
            let selected = state
                .read(cx)
                .selected_value()
                .map(|value| format!("{value:?}"));
            let made_for = page.preset_for.map(|(dark, _)| mode(dark));
            lists.push(ListShown::new(
                "preset",
                state.entity_id(),
                selected,
                made_for,
            ));
        }
        if let Some((state, _)) = &page.accent {
            let selected = state
                .read(cx)
                .selected_value()
                .map(|value| format!("{value:?}"));
            let made_for = page.accent_for.map(|(_, dark, _)| mode(dark));
            lists.push(ListShown::new(
                "accent",
                state.entity_id(),
                selected,
                made_for,
            ));
        }
        if let Some((state, _)) = &page.font {
            let selected = state
                .read(cx)
                .selected_value()
                .map(|value| format!("{value:?}"));
            lists.push(ListShown::new("font", state.entity_id(), selected, None));
        }
        if let Some((state, _)) = &page.size {
            let selected = state
                .read(cx)
                .selected_value()
                .map(|value| format!("{value:?}"));
            lists.push(ListShown::new("size", state.entity_id(), selected, None));
        }
        lists
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_preset_accent_is_the_named_one_and_a_typed_one_is_custom() {
        for preset in ThemePreset::ALL {
            let look = AppearanceLook::of(preset);
            assert_eq!(named_accent(&look), Accented::Named(0), "{preset:?}");
            for (at, accent) in presets::accents(preset).iter().enumerate() {
                assert_eq!(
                    named_accent(&look.clone().with_named_accent(accent)),
                    Accented::Named(at),
                    "{preset:?} {}",
                    accent.name
                );
            }
            let typed = look.with_accent(true, Some(Hex::read("#3d59a1").unwrap()));
            assert_eq!(named_accent(&typed), Accented::Custom, "{preset:?}");
        }
    }

    #[test]
    fn a_box_shows_what_was_given_or_the_presets_own_colour() {
        let look = AppearanceLook::of(ThemePreset::TokyoNight);
        assert_eq!(AdjustedColour::Accent.shown(&look, true), "#7aa2f7");
        assert_eq!(AdjustedColour::Background.shown(&look, true), "#1a1b26");
        assert_eq!(AdjustedColour::Foreground.shown(&look, false), "#343b58");
        let typed = look.with_accent(true, Some(Hex::read("#3D59A1").unwrap()));
        assert_eq!(AdjustedColour::Accent.shown(&typed, true), "#3d59a1");
        assert_eq!(
            AdjustedColour::Accent.shown(&typed, false),
            "#2959aa",
            "light keeps its own"
        );
    }
}
