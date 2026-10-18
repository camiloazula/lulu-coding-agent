//! `/settings` and the commands that open one of its tabs (§10), `/keys`
//! and `/expand`.

use crate::app::App;
use crate::panels::integrations::{BROWSER, MCP};
use crate::panels::{self, ActivePanel, SettingsSheet, SettingsTab};
use agent::capability_rows::WEB_SEARCH;

/// `/keys` (`/help`, `?` on an empty input): every key and command.
pub(crate) fn keys(app: &mut App) {
    app.panel = ActivePanel::Keys(panels::KeysSheet::new(&super::palette(app)));
}

/// `/expand`: the detail view on the last step (§9.15), as `ctrl+o` opens
/// it; a notice when there is no step to open yet.
pub(crate) fn expand(app: &mut App) {
    if !app.open_detail() {
        super::sys_msg(app, "No step to open yet");
    }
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
    open(
        app,
        SettingsTab::Logs,
        Some(agent::settings_fields::logs::TELEMETRY_ENABLED.id),
    );
}

/// `/provider`: Settings › Providers.
pub(crate) fn providers(app: &mut App) {
    open(app, SettingsTab::Providers, None);
}

pub(crate) fn mcp(app: &mut App) {
    open(app, SettingsTab::Integrations, Some(MCP));
}

pub(crate) fn browser(app: &mut App) {
    open(app, SettingsTab::Integrations, Some(BROWSER));
}

/// `/websearch`: the web search section, on the provider chosen.
pub(crate) fn websearch(app: &mut App) {
    open(app, SettingsTab::Integrations, Some(WEB_SEARCH));
}
