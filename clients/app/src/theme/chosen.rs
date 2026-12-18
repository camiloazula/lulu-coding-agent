//! The theme in force: the look kept as a global and put in force, the
//! faces it can be set in, and the colour mode chosen (dark, light or the
//! system's), followed and applied.

use std::borrow::Cow;
use std::rc::Rc;

use agent::config::ThemeChoice;
use gpui_kit::component::{Theme, ThemeConfig, ThemeMode};
use gpui_kit::{px, App, Global, SharedString, Window, WindowAppearance};

use super::library_theme::theme_config;
use super::{presets, tokens, AppearanceLook};

/// The embedded faces (`app.md` §4: Inter for the window, Geist Mono for
/// code), Regular and Medium of each, both under the SIL Open Font License
/// 1.1 (the texts sit next to the files in `assets/fonts/`). Embedded, as
/// Coco embeds them, so every Mac draws the same and no system face is
/// assumed.
pub(super) const BUNDLED_FONTS: &[&[u8]] = &[
    include_bytes!("../../assets/fonts/Inter-Regular.ttf"),
    include_bytes!("../../assets/fonts/Inter-Medium.ttf"),
    include_bytes!("../../assets/fonts/GeistMono-Regular.ttf"),
    include_bytes!("../../assets/fonts/GeistMono-Medium.ttf"),
];
pub(super) const UI_FONT: &str = "Inter";
pub(super) const MONO_FONT: &str = "Geist Mono";

/// The font family GPUI calls the system's interface font.
pub(super) const SYSTEM_FONT: &str = ".SystemUIFont";

/// What `app.appearance.font` says for [`Font::System`].
pub(super) const SYSTEM_FONT_SETTING: &str = "system";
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
pub fn install(cx: &mut App) {
    if let Err(error) = cx.text_system().add_fonts(
        BUNDLED_FONTS
            .iter()
            .map(|font| Cow::Borrowed(*font))
            .collect(),
    ) {
        tracing::warn!("the embedded fonts were not registered: {error}");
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
pub(super) fn config_of(
    look: &AppearanceLook,
    dark: bool,
) -> Result<Rc<ThemeConfig>, serde_json::Error> {
    let name = format!(
        "{} {}",
        presets::name(look.preset),
        if dark { "Dark" } else { "Light" }
    );
    let value = theme_config(&name, &look.tokens(dark), look.font.family(), MONO_FONT);
    serde_json::from_value(value).map(Rc::new)
}

/// Put the dark or the light set of the look in force.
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
        (Err(error), _) | (_, Err(error)) => tracing::error!("theme: {error}"),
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
