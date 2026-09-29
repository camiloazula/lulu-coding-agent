//! `/settings` and the commands that open one of its tabs (§10), and
//! `/keys`.

use std::sync::Arc;

use crate::app::App;
use crate::panels::integrations::{BROWSER, DDG, EXA, MCP, TAVILY};
use crate::panels::{self, ActivePanel, SettingsContext, SettingsSheet, SettingsTab};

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
    let handles = &app.settings.capabilities;
    let context = SettingsContext {
        registry: Arc::clone(&handles.registry),
        mcp: Arc::clone(&handles.mcp),
        browser: Arc::clone(&handles.browser),
        mode: app.permission_mode(),
        profile: app.profile(),
        effort_levels: app
            .settings
            .model
            .as_ref()
            .map(|model| agent::providers::effort_level_names(model.provider))
            .unwrap_or_default(),
        effort: app.thinking_level(),
    };
    app.panel = ActivePanel::Settings(Box::new(SettingsSheet::open(
        context,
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
