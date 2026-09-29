//! `/provider`, `/logger`, `/telemetry`, `/help`, `/exit`, `/quit`.

use std::sync::Arc;

use crate::app::App;
use crate::panels::{self, ActivePanel};

pub(crate) fn help(app: &mut App) {
    app.panel = ActivePanel::Keys(panels::KeysSheet::new(&super::palette(app)));
}

pub(crate) fn capabilities(app: &mut App) {
    app.panel = ActivePanel::Capabilities(panels::CapabilitiesSheet::new(
        &app.settings.config,
        Arc::clone(&app.settings.capabilities.registry),
    ));
}

pub(crate) fn logger(app: &mut App) {
    app.panel = ActivePanel::Logs(panels::LogsSheet::new(&app.settings.config));
}

pub(crate) fn telemetry(app: &mut App) {
    app.panel = ActivePanel::Telemetry(panels::TelemetrySheet::new(&app.settings.config));
}

pub(crate) fn browser(app: &mut App) {
    app.panel = ActivePanel::Browser(panels::BrowserSheet::new(
        app.settings.capabilities.browser.clone(),
        &app.settings.config,
    ));
}

pub(crate) fn ddg(app: &mut App) {
    web_search(app, "web-search-ddg");
}

pub(crate) fn exa(app: &mut App) {
    web_search(app, "web-search-exa");
}

pub(crate) fn tavily(app: &mut App) {
    web_search(app, "web-search-tavily");
}

/// The capabilities sheet, open on the web-search slot with backend `id`'s
/// first setting focused.
fn web_search(app: &mut App, id: &str) {
    app.panel = ActivePanel::Capabilities(panels::CapabilitiesSheet::opened_on(
        &app.settings.config,
        Arc::clone(&app.settings.capabilities.registry),
        id,
    ));
}
