//! `/provider`, `/logger`, `/telemetry`, `/help`, `/exit`, `/quit`.

use std::sync::Arc;

use crate::app::App;
use crate::panels::{self, ActivePanel};

pub(crate) fn help(app: &mut App) {
    let commands = super::palette(app)
        .into_iter()
        .map(|cmd| panels::HelpCommand {
            name: cmd.name,
            desc: cmd.desc,
            usage: cmd.usage,
            aliases: cmd.aliases,
        })
        .collect();
    app.panel = ActivePanel::Help(panels::HelpPanel::new(commands));
}

pub(crate) fn capabilities(app: &mut App) {
    app.panel = ActivePanel::Capabilities(panels::CapabilitiesPanel::new(
        &app.settings.config,
        Arc::clone(&app.settings.capabilities.registry),
    ));
}

pub(crate) fn logger(app: &mut App) {
    app.panel = ActivePanel::Logs(panels::LogsSheet::new(&app.settings.config));
}

pub(crate) fn telemetry(app: &mut App) {
    app.panel = ActivePanel::Telemetry(panels::TelemetryPanel::new());
}

pub(crate) fn browser(app: &mut App) {
    app.panel = ActivePanel::Browser(panels::BrowserPanel::new(
        app.settings.capabilities.browser.clone(),
    ));
}

pub(crate) fn ddg(app: &mut App) {
    app.panel = ActivePanel::CapabilitySettings(panels::CapabilitySettingsPanel::new(
        "web-search-ddg",
        &app.settings.config,
        &app.settings.capabilities.registry,
    ));
}

pub(crate) fn exa(app: &mut App) {
    app.panel = ActivePanel::CapabilitySettings(panels::CapabilitySettingsPanel::new(
        "web-search-exa",
        &app.settings.config,
        &app.settings.capabilities.registry,
    ));
}

pub(crate) fn tavily(app: &mut App) {
    app.panel = ActivePanel::CapabilitySettings(panels::CapabilitySettingsPanel::new(
        "web-search-tavily",
        &app.settings.config,
        &app.settings.capabilities.registry,
    ));
}
