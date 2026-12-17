//! The Appearance page's four selects (Theme, Accent, Font, Font size), and
//! what their items were made for.

use agent::config::ThemePreset;
use gpui_kit::component::select::{SelectEvent, SelectState};
use gpui_kit::component::IndexPath;
use gpui_kit::{
    AppContext as _, Context, Entity, FocusHandle, Focusable as _, Subscription, Window,
};

use super::choices::{
    size_items, AccentItem, Accented, Accents, FontItem, Fonts, PresetItem, Presets, SizeChoice,
    Sizes,
};
use super::named_accent;
use crate::theme::presets;
use crate::theme::{self, AppearanceLook, Colour, Font, Tokens};
use crate::views::settings::SettingsSheet;

/// A select with what it listens to.
type Chooser<D> = (Entity<SelectState<D>>, Subscription);

/// The Appearance page's four selects, made the first time it is drawn (the
/// font list is read then, never at boot), and what their items were made
/// for.
#[derive(Default)]
pub(super) struct AppearanceSelects {
    pub(super) preset: Option<Chooser<Presets>>,
    /// The mode and `line` the preset items were drawn for.
    pub(super) preset_for: Option<(bool, Colour)>,
    pub(super) accent: Option<Chooser<Accents>>,
    /// The preset, mode and `line` the accent items were made for.
    pub(super) accent_for: Option<(ThemePreset, bool, Colour)>,
    pub(super) font: Option<Chooser<Fonts>>,
    /// The Font select's own focus handle while its menu is shut.
    pub(super) font_trigger: Option<FocusHandle>,
    pub(super) size: Option<Chooser<Sizes>>,
}

impl AppearanceSelects {
    /// The Theme select, made the first time and moved to the look's preset
    /// after, its items redrawn when the mode or the page's `line` changed.
    pub(super) fn preset(
        &mut self,
        look: &AppearanceLook,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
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
        if let Some((state, _)) = &self.preset {
            let state = state.clone();
            if self.preset_for != Some((tokens.dark, tokens.line)) {
                state.update(cx, |state, cx| state.set_items(items(tokens), window, cx));
                self.preset_for = Some((tokens.dark, tokens.line));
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
        self.preset_for = Some((tokens.dark, tokens.line));
        self.preset = Some((state.clone(), subscription));
        state
    }

    /// The Accent select: the preset's accents and `Custom`, which it shows
    /// while `custom` (chosen, and no colour typed yet).
    pub(super) fn accent(
        &mut self,
        look: &AppearanceLook,
        custom: bool,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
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
        let want = if custom {
            Accented::Custom
        } else {
            named_accent(look)
        };
        let key = (look.preset(), tokens.dark, tokens.line);
        if let Some((state, _)) = &self.accent {
            let state = state.clone();
            // `set_items` keeps the selected *index*, and the shown title is
            // read by it: after new items the choice is made again, whatever
            // value the select says it holds.
            let renewed = self.accent_for != Some(key);
            if renewed {
                state.update(cx, |state, cx| {
                    state.set_items(items(look.preset(), tokens), window, cx);
                });
                self.accent_for = Some(key);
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
        self.accent_for = Some(key);
        self.accent = Some((state.clone(), subscription));
        state
    }

    /// The Font select: Inter, System, then the installed families, which are
    /// read the first time.
    pub(super) fn font(
        &mut self,
        look: &AppearanceLook,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Entity<SelectState<Fonts>> {
        let want = look.font().clone();
        if let Some((state, _)) = &self.font {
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
        self.font_trigger = Some(state.read(cx).focus_handle(cx));
        self.font = Some((state.clone(), subscription));
        state
    }

    /// The Font size select: Default, then each size of [`TextSize::RANGE`].
    /// Whatever moved the size (this select, or `⌘=`, `⌘−`, `⌘0`) is shown, so
    /// the selected item follows the look at every draw.
    pub(super) fn size(
        &mut self,
        look: &AppearanceLook,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Entity<SelectState<Sizes>> {
        let want = SizeChoice::of(look.size());
        if let Some((state, _)) = &self.size {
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
        self.size = Some((state.clone(), subscription));
        state
    }
}
