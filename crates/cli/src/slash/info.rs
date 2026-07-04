//! `/provider`, `/logger`, `/telemetry`, `/help`, `/exit`, `/quit`.

use engine::EngineOp;
use tokio::sync::mpsc;

use crate::app::App;
use crate::panels::{self, ActivePanel};

use super::sys_msg;

pub(crate) async fn exit(op_tx: &mpsc::Sender<EngineOp>) {
    op_tx.send(EngineOp::Shutdown).await.ok();
}

pub(crate) fn help(app: &mut App) {
    // Generate the command list from the same source the palette uses —
    // built-in COMMANDS ++ each loaded capability's contributions — so
    // /help never drifts from the actual dispatcher or omits capability
    // verbs.
    let mut lines: Vec<String> = Vec::new();
    for c in super::palette(app) {
        lines.push(format!("{:<15} {}", c.name, c.desc));
    }
    lines.push(String::new());
    lines.push("Prefix @ with a path to inline a file or folder — e.g. @src/app.rs".to_string());
    lines.push("Prefix a line with ! to run a shell command.".to_string());
    lines.push(String::new());
    lines.push(
        "Keyboard: Ctrl+C ×2 exit  ·  Ctrl+Q exit  ·  Ctrl+C cancel  ·  Esc cancel/clear  ·  ↑↓ history".to_string(),
    );
    lines.push(
        "          Tab complete  ·  Shift+Tab cycle mode  ·  Shift+Enter newline".to_string(),
    );
    sys_msg(app, lines.join("\n"));
}

pub(crate) fn capabilities(app: &mut App) {
    app.panel = ActivePanel::Capabilities(panels::CapabilitiesPanel::new(&app.config));
}

pub(crate) fn logger(app: &mut App) {
    app.panel = ActivePanel::Logger(panels::LoggerPanel::new());
}

pub(crate) fn telemetry(app: &mut App) {
    app.panel = ActivePanel::Telemetry(panels::TelemetryPanel::new());
}

pub(crate) fn browser(app: &mut App) {
    app.panel = ActivePanel::Browser(panels::BrowserPanel::new());
}

pub(crate) fn ddg(app: &mut App) {
    app.panel = ActivePanel::CapabilitySettings(panels::CapabilitySettingsPanel::web_search(
        "DuckDuckGo",
        "web-search-ddg",
        None,
        &app.config,
    ));
}

pub(crate) fn exa(app: &mut App) {
    app.panel = ActivePanel::CapabilitySettings(panels::CapabilitySettingsPanel::web_search(
        "Exa",
        "web-search-exa",
        Some("api_key"),
        &app.config,
    ));
}

pub(crate) fn tavily(app: &mut App) {
    app.panel = ActivePanel::CapabilitySettings(panels::CapabilitySettingsPanel::web_search(
        "Tavily",
        "web-search-tavily",
        Some("api_key"),
        &app.config,
    ));
}
