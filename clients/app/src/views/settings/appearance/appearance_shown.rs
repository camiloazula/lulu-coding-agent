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
use crate::theme::{self, presets, AppearanceLook, Hex, Tokens};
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

    pub(in crate::views::settings) fn draw(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let mode = self.mode_row(settings, tokens, cx);
        let theme_row = self.theme_row(tokens, cx);
        let (this, other) = if tokens.dark {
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
        let [accent_row, background_row, foreground_row] =
            self.colour_rows(settings, tokens, window, cx);
        let [font_row, size_row] = self.type_rows(tokens);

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

    /// The colour mode: three pictures, System, Light and Dark.
    fn mode_row(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let look = &self.look;
        let (light_room, dark_room) = (look.tokens(false), look.tokens(true));
        let chosen = settings.backend.saver.config().ui.theme.unwrap_or_default();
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
        kit::row(
            "appearance-mode",
            "Colour mode",
            h_flex().gap(px(8.)).children(pictures),
            Some(MODE_DESCRIPTION),
            tokens,
        )
    }

    /// The theme: a preset, and what is done with a look as a whole (import,
    /// copy, and reset once it is adjusted).
    fn theme_row(&self, tokens: &Tokens, cx: &mut Context<SettingsSheet>) -> AnyElement {
        let look = &self.look;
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
        kit::row(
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
        )
    }

    /// The three colours, each a box for the mode on show; the picker's
    /// panel, when it is open, hangs from its colour's box.
    fn colour_rows(
        &self,
        settings: &SettingsSheet,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<SettingsSheet>,
    ) -> [AnyElement; 3] {
        let drawn = self.look.drawn(tokens.dark);
        let shown = |which: AdjustedColour| match which {
            AdjustedColour::Accent => drawn.accent,
            AdjustedColour::Background => drawn.background,
            AdjustedColour::Foreground => drawn.foreground,
        };
        let [accent_panel, background_panel, foreground_panel] = [
            AdjustedColour::Accent,
            AdjustedColour::Background,
            AdjustedColour::Foreground,
        ]
        .map(|which| settings.picker_panel(which, tokens, window, cx));
        let accent_row = self.colour_row(
            ColourRow {
                which: AdjustedColour::Accent,
                state: &self.accent_box,
                colour: shown(AdjustedColour::Accent).colour,
                words: ACCENT_DESCRIPTION,
                leading: Some(
                    Select::new(&self.accent)
                        .id("appearance-accent-select")
                        .accessibility_label("Accent")
                        .w(px(ACCENT_WIDTH))
                        .into_any_element(),
                ),
                panel: accent_panel,
            },
            settings,
            tokens,
            window,
            cx,
        );
        let background_row = self.colour_row(
            ColourRow {
                which: AdjustedColour::Background,
                state: &self.background_box,
                colour: shown(AdjustedColour::Background).colour,
                words: BACKGROUND_DESCRIPTION,
                leading: None,
                panel: background_panel,
            },
            settings,
            tokens,
            window,
            cx,
        );
        let foreground_row = self.colour_row(
            ColourRow {
                which: AdjustedColour::Foreground,
                state: &self.foreground_box,
                colour: shown(AdjustedColour::Foreground).colour,
                words: FOREGROUND_DESCRIPTION,
                leading: None,
                panel: foreground_panel,
            },
            settings,
            tokens,
            window,
            cx,
        );
        [accent_row, background_row, foreground_row]
    }

    /// One colour's row: what stands before its box, the box with its dot,
    /// and the picker's panel when it is open on it.
    fn colour_row(
        &self,
        row: ColourRow<'_>,
        settings: &SettingsSheet,
        tokens: &Tokens,
        window: &Window,
        cx: &mut Context<SettingsSheet>,
    ) -> AnyElement {
        let ColourRow {
            which,
            state,
            colour,
            words,
            leading,
            panel,
        } = row;
        kit::row(
            which.row(),
            which.label(),
            h_flex()
                .gap(px(8.))
                .items_center()
                .children(leading)
                .child(kit::hex_field(
                    kit::HexField {
                        state,
                        id: which.label().into(),
                        dot: kit::Dot {
                            id: which.dot(),
                            label: which.pick(),
                            colour: colour.colour(),
                            expanded: panel.is_some(),
                            sensed: Rc::clone(&settings.appearance.dots[which.index()]),
                            pill: Rc::clone(&settings.appearance.pills[which.index()]),
                            on_click: Box::new(cx.listener(move |settings, _, window, cx| {
                                settings.toggle_picker(which, window, cx);
                            })),
                        },
                        popover: panel,
                    },
                    tokens,
                    window,
                    cx,
                )),
            Some(words),
            tokens,
        )
    }

    /// The type: the window's font and its text size.
    fn type_rows(&self, tokens: &Tokens) -> [AnyElement; 2] {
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
        [font_row, size_row]
    }
}

/// What one colour's row is drawn from.
struct ColourRow<'a> {
    which: AdjustedColour,
    /// The colour's `#rrggbb` box.
    state: &'a Entity<InputState>,
    /// The colour its dot shows.
    colour: Hex,
    /// What the row says it does.
    words: &'static str,
    /// What stands before the box: the Accent select, on the accent's row.
    leading: Option<AnyElement>,
    /// The picker's panel, while it is open on this colour.
    panel: Option<AnyElement>,
}
