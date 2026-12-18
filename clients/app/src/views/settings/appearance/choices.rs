//! The items of the Appearance page's four selects: the presets, the
//! accents, the fonts and the text sizes.

use agent::config::ThemePreset;
use gpui_kit::component::h_flex;
use gpui_kit::{
    div, px, AnyElement, App, Div, IntoElement as _, ParentElement as _, SharedString, Styled as _,
    Window,
};

use crate::theme::presets::{self, Swatch};
use crate::theme::{Colour, Font, TextSize, Type as _};

/// A preset in the Theme select: its name after an `Aa` chip in the preset's
/// own ground, text and accent. The chip's border is the `line` of the page
/// it was made for, so it is read, drawn, in the item itself.
#[derive(Clone)]
pub(super) struct PresetItem {
    pub(super) preset: ThemePreset,
    pub(super) swatch: Swatch,
    pub(super) line: Colour,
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
pub(super) enum Accented {
    Named(usize),
    Custom,
}

/// An accent in the Accent select: its dot in the mode on show, then its name.
/// `Custom` has a hollow dot.
#[derive(Clone)]
pub(super) struct AccentItem {
    pub(super) which: Accented,
    pub(super) name: &'static str,
    pub(super) dot: Option<Colour>,
    pub(super) ring: Colour,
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
pub(super) struct FontItem {
    pub(super) font: Font,
    pub(super) title: SharedString,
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
pub(super) enum SizeChoice {
    Default,
    Size(TextSize),
}

impl SizeChoice {
    /// The item the select shows for `size`.
    pub(super) const fn of(size: TextSize) -> Self {
        if size.is_default() {
            Self::Default
        } else {
            Self::Size(size)
        }
    }

    /// The size this item gives.
    pub(super) const fn size(self) -> TextSize {
        match self {
            Self::Default => TextSize::DEFAULT,
            Self::Size(size) => size,
        }
    }
}

/// An item of the Font size select.
#[derive(Clone)]
pub(super) struct SizeItem {
    pub(super) choice: SizeChoice,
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
pub(super) fn size_items() -> Sizes {
    std::iter::once(SizeChoice::Default)
        .chain(
            TextSize::RANGE
                .filter_map(TextSize::new)
                .map(SizeChoice::Size),
        )
        .map(|choice| SizeItem { choice })
        .collect()
}

pub(super) type Presets = Vec<PresetItem>;
pub(super) type Accents = Vec<AccentItem>;
pub(super) type Fonts = gpui_kit::component::searchable_list::SearchableVec<FontItem>;
pub(super) type Sizes = Vec<SizeItem>;
