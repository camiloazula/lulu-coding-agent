//! `/settings` and the commands that open one of its tabs (§10), and
//! `/keys`.

use crate::app::App;
use crate::panels::integrations::{BROWSER, DDG, EXA, MCP, TAVILY};
use crate::panels::{self, ActivePanel, SettingsSheet, SettingsTab};

/// `/keys` (`/help`, `?` on an empty input): every key and command.
pub(crate) fn keys(app: &mut App) {
    app.panel = ActivePanel::Keys(panels::KeysSheet::new(&super::palette(app)));
}

/// `/settings`: the settings sheet, on the tab last used.
pub(crate) fn settings(app: &mut App) {
    open(app, app.settings_tab, None);
}

/// Open the settings sheet on `tab`, row `focus` focused when given (the
/// tab's own default otherwise: its chosen option, or its first row).
pub(crate) fn open(app: &mut App, tab: SettingsTab, focus: Option<&str>) {
    app.panel = ActivePanel::Settings(Box::new(SettingsSheet::open(
        app.settings_context(),
        tab,
        focus,
        &app.settings.config,
        &app.settings.global_config,
    )));
    app.settings_tab = tab;
}

pub(crate) fn capabilities(app: &mut App) {
    open(app, SettingsTab::Capabilities, None);
}

pub(crate) fn logger(app: &mut App) {
    open(app, SettingsTab::Logs, Some(panels::settings::LOGGING));
}

pub(crate) fn telemetry(app: &mut App) {
    open(app, SettingsTab::Logs, Some(panels::telemetry::ENABLED));
}

pub(crate) fn mcp(app: &mut App) {
    open(app, SettingsTab::Integrations, Some(MCP));
}

pub(crate) fn browser(app: &mut App) {
    open(app, SettingsTab::Integrations, Some(BROWSER));
}

pub(crate) fn ddg(app: &mut App) {
    open(app, SettingsTab::Integrations, Some(DDG));
}

pub(crate) fn exa(app: &mut App) {
    open(app, SettingsTab::Integrations, Some(EXA));
}

pub(crate) fn tavily(app: &mut App) {
    open(app, SettingsTab::Integrations, Some(TAVILY));
}
