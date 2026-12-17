//! What one frame of Settings › Appearance shows: the look it was drawn
//! for, its four selects and its three colour boxes; and the page drawn from
//! them.

use std::rc::Rc;

use agent::config::ThemeChoice;
use gpui_kit::component::h_flex;
use gpui_kit::component::input::InputState;
use gpui_kit::component::select::{Select, SelectState};
use gpui_kit::{
    px, AnyElement, Context, Entity, IntoElement as _, ParentElement as _, Styled as _, Window,
};

use super::choices::{Accents, Fonts, Presets, Sizes};
use super::{
    halves, room, AdjustedColour, ACCENT_DESCRIPTION, ACCENT_WIDTH, BACKGROUND_DESCRIPTION,
    FONT_DESCRIPTION, FONT_SIZE_DESCRIPTION, FONT_WIDTH, FOREGROUND_DESCRIPTION, MODE_DESCRIPTION,
    PRESET_WIDTH, SIZE_WIDTH, THEME_DESCRIPTION, VISUAL_STYLE,
};
use crate::icons::Chrome;
use crate::nav_sections::NavSection;
use crate::theme::{self, presets, AppearanceLook, Tokens};
use crate::views::settings::kit::{self, Tone};
use crate::views::settings::{SettingsSheet, TextBox};

/// What one frame of the Appearance page shows.
pub(in crate::views::settings) struct AppearanceShown {
    /// The look in force when the frame began.
    look: AppearanceLook,
    preset: Entity<SelectState<Presets>>,
    accent_box: Entity<InputState>,
    background_box: Entity<InputState>,
    foreground_box: Entity<InputState>,
    accent: Entity<SelectState<Accents>>,
    font: Entity<SelectState<Fonts>>,
    size: Entity<SelectState<Sizes>>,
}

impl AppearanceShown {
    /// What the page shows now: the look in force, the colour picker kept or
    /// let go for the mode on show, and the selects and the colour boxes made
    /// or moved to the look, in the order the page meets them.
    pub(in crate::views::settings) fn of(
        settings: &mut SettingsSheet,
        tokens: &Tokens,
        window: &mut Window,
        cx: &mut Context<SettingsSheet>,
    ) -> Self {
        let look = theme::look(cx).clone();
        let dark = tokens.dark;
        settings.keep_picker(dark, window, cx);
        let preset = settings
            .appearance
            .selects
            .preset(&look, tokens, window, cx);
        let mut colour_box = |which: AdjustedColour| {
            let text = which.shown(&look, dark);
            settings.field(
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
        let accent = settings.appearance.selects.accent(
            &look,
            settings.appearance.custom,
            tokens,
            window,
            cx,
        );
        let font = settings.appearance.selects.font(&look, window, cx);
        let size = settings.appearance.selects.size(&look, window, cx);
        Self {
            look,
            preset,
            accent_box,
            background_box,
            foreground_box,
            accent,
            font,
            size,
        }
    }

    #[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
    pub(in crate::views::settings) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let look = &self.look;
        let dark = tokens.dark;
        let drawn = look.drawn(dark);
        let (light_room, dark_room) = (look.tokens(false), look.tokens(true));
        let chosen = settings.backend.saver.config().ui.theme.unwrap_or_default();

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
                    Select::new(&self.preset)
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
        let shown = |which: AdjustedColour| match which {
            AdjustedColour::Accent => drawn.accent,
            AdjustedColour::Background => drawn.background,
            AdjustedColour::Foreground => drawn.foreground,
        };
        let dots = settings.appearance.dots.clone();
        let pills = settings.appearance.pills.clone();
        let mut panels = [
            AdjustedColour::Accent,
            AdjustedColour::Background,
            AdjustedColour::Foreground,
        ]
        .map(|which| settings.picker_panel(which, tokens, window, cx));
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
            &self.accent_box,
            ACCENT_DESCRIPTION,
            Some(
                Select::new(&self.accent)
                    .id("appearance-accent-select")
                    .accessibility_label("Accent")
                    .w(px(ACCENT_WIDTH))
                    .into_any_element(),
            ),
        );
        let background_row = colour_row(
            AdjustedColour::Background,
            &self.background_box,
            BACKGROUND_DESCRIPTION,
            None,
        );
        let foreground_row = colour_row(
            AdjustedColour::Foreground,
            &self.foreground_box,
            FOREGROUND_DESCRIPTION,
            None,
        );

        let font_row = kit::row(
            "appearance-font",
            "Font",
            Select::new(&self.font)
                .id("appearance-font-select")
                .accessibility_label("Font")
                .search_placeholder("Find a font")
                .w(px(FONT_WIDTH)),
            Some(FONT_DESCRIPTION),
            tokens,
        );

        let size_row = kit::row(
            "appearance-font-size",
            "Font size",
            Select::new(&self.size)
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
            &settings.scroll,
            "appearance",
            NavSection::Appearance.name(),
            body,
            tokens,
        )
    }
}
