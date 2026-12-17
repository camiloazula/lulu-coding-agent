//! How the Settings sheet is opened: on the section it showed last or the
//! one asked for (`Show`), over the main window or in the sheet that is up,
//! and from `/skills` and `/plugins`.

use agent::ProviderName;
use gpui_kit::{App, Entity, Global};

use super::{Hub, Integrations, SettingsBackend, SettingsSheet, SettingsTarget};
use crate::nav_sections::NavSection;
use crate::views::shell;

/// The section the sheet showed last: the one it opens on when it is asked
/// for with none (`/settings`, `⌘,`). Kept for the run, not between launches.
#[derive(Clone, Copy)]
pub(super) struct Remembered {
    pub(super) section: NavSection,
}

impl Global for Remembered {}

pub(super) fn remembered(cx: &App) -> Remembered {
    cx.try_global::<Remembered>()
        .copied()
        .unwrap_or(Remembered {
            section: NavSection::Providers,
        })
}

/// What opens the sheet on a section: `None` is the one last shown
/// (`/settings`, `⌘,`), and `place` is where in it: a provider's form (the
/// model popover's link), a server's, or a row a search found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Show {
    pub section: Option<NavSection>,
    pub place: SettingsTarget,
}

impl Show {
    #[must_use]
    pub fn section(section: NavSection) -> Self {
        Self {
            section: Some(section),
            place: SettingsTarget::Top,
        }
    }

    #[must_use]
    pub fn provider(provider: ProviderName) -> Self {
        Self {
            section: Some(NavSection::Providers),
            place: SettingsTarget::Provider(provider),
        }
    }
}

/// Open the Settings sheet on `show` over the main window, or show `show` in
/// the one that is up (replacing Help if it is the sheet up). Needs the
/// running app (`Hub`), set when a session came to the front. Done once the
/// update that asked is over: the asking may be the window's own.
pub fn open(show: Show, cx: &mut App) {
    cx.defer(move |cx| {
        let Some(hub) = cx.try_global::<Hub>() else {
            tracing::warn!("Settings was asked for before the app started");
            return;
        };
        let integrations = cx.try_global::<Integrations>().cloned();
        let backend = SettingsBackend::of(hub, integrations);
        let _ = open_with(backend, show, cx);
    });
}

/// `/skills [text | form]`: Settings on Skills, its search holding `text`
/// (`/skills reload` lands on Reload), or a form of `capability_skills::ops`
/// carried out on the page (a removal asks on the skill's row).
pub fn open_skills(arg: &str, cx: &mut App) {
    let command = capability_skills::ops::parse(arg);
    cx.defer(move |cx| {
        let Some(hub) = cx.try_global::<Hub>() else {
            tracing::warn!("Settings was asked for before the app started");
            return;
        };
        let integrations = cx.try_global::<Integrations>().cloned();
        let backend = SettingsBackend::of(hub, integrations);
        let Some(sheet) = open_with(backend, Show::section(NavSection::Skills), cx) else {
            return;
        };
        shell::in_main_window(cx, move |window, cx| {
            sheet.update(cx, |sheet, cx| match command {
                capability_skills::ops::Command::Open(text) if text.is_empty() => {}
                capability_skills::ops::Command::Open(text) => sheet.set_search(&text, window, cx),
                command => sheet.skills_command(command, cx),
            });
        });
    });
}

/// `/plugins [text | form]`: Settings on Plugins, its search holding `text`,
/// or a form of `capability_plugins::ops` carried out on the page (a removal
/// asks on the plugin's row).
pub fn open_plugins(arg: &str, cx: &mut App) {
    let command = lulu_sdk::capabilities::plugins::ops::parse(arg);
    cx.defer(move |cx| {
        let Some(hub) = cx.try_global::<Hub>() else {
            tracing::warn!("Settings was asked for before the app started");
            return;
        };
        let integrations = cx.try_global::<Integrations>().cloned();
        let backend = SettingsBackend::of(hub, integrations);
        let Some(sheet) = open_with(backend, Show::section(NavSection::Plugins), cx) else {
            return;
        };
        shell::in_main_window(cx, move |window, cx| {
            sheet.update(cx, |sheet, cx| match command {
                lulu_sdk::capabilities::plugins::ops::Command::Open(text) if text.is_empty() => {}
                lulu_sdk::capabilities::plugins::ops::Command::Open(text) => {
                    sheet.set_search(&text, window, cx);
                }
                command => sheet.plugins_command(command, cx),
            });
        });
    });
}

/// [`open`] over `backend`, at once: a test's sheet has none of the app's.
pub fn open_with(
    backend: SettingsBackend,
    show: Show,
    cx: &mut App,
) -> Option<Entity<SettingsSheet>> {
    shell::open_settings(backend, show, cx)
}

/// The Settings sheet, if it is the sheet up.
#[must_use]
pub fn current(cx: &App) -> Option<Entity<SettingsSheet>> {
    shell::settings_up(cx)
}
