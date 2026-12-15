//! `/settings` and the commands that open one of its tabs (§10), `/keys`
//! and `/expand`.

use std::sync::Arc;

use crate::app::App;
use crate::panels::integrations::MCP;
use crate::panels::integrations::WEB_SEARCH;
use crate::panels::{self, ActivePanel, SettingsSheet, SettingsTab};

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

/// `/security`: Settings › Security, on the sandbox switch; `/security keys
/// keyring|env` saves where provider keys are kept, as the sheet's rows do
/// (`agent::commands::security`). It applies at the next start, so the agent is
/// not reloaded.
pub(crate) fn security(app: &mut App, arg: &str) {
    use agent::commands::security::{apply_key_store, parse, SecurityAsk};
    match parse(arg) {
        SecurityAsk::Open => open_security(app),
        SecurityAsk::SetKeyStore { store, said } => {
            let settings = &mut app.settings;
            agent::config_writer::apply_config_change(
                &mut settings.config,
                &mut settings.global_config,
                &settings.config_writer,
                |cfg| apply_key_store(cfg, store),
            );
            super::sys_msg(app, said);
        }
        SecurityAsk::Error(words) => super::feedback::error_msg(app, words),
    }
}

/// Settings › Security with the sandbox switch focused: what `/security` and
/// the bare `/sandbox` open.
pub(crate) fn open_security(app: &mut App) {
    use agent::capabilities_core::sandbox::{CAPABILITY, SANDBOX};
    let switch = agent::capability_rows::setting_id(CAPABILITY, SANDBOX);
    open(app, SettingsTab::Security, Some(&switch));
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

/// `/websearch`: the web search section, on the one chosen. `/websearch
/// <name>` chooses one (`agent::capability_rows::web_search_ask`, ACP's flow
/// too): saved, and the agent reloaded from it.
pub(crate) async fn websearch(
    app: &mut App,
    op_tx: &tokio::sync::mpsc::Sender<agent::AgentOp>,
    pending_tx: &crate::events::pending_reply::PendingReplySender,
    arg: &str,
) {
    use agent::capability_rows::{apply_web_search_choice, web_search_ask, WebSearchAsk};
    let registry = Arc::clone(&app.settings.capabilities.registry);
    let folders = Arc::clone(&app.settings.workspace_dirs);
    match web_search_ask(&app.settings.config, &registry, &folders, arg) {
        WebSearchAsk::Open => open(app, SettingsTab::Integrations, Some(WEB_SEARCH)),
        WebSearchAsk::Choose { id, said } => {
            let settings = &mut app.settings;
            agent::config_writer::apply_config_change(
                &mut settings.config,
                &mut settings.global_config,
                &settings.config_writer,
                |cfg| {
                    apply_web_search_choice(cfg, &registry, &folders, &id);
                },
            );
            let cfg = (*app.settings.config).clone();
            let _ = crate::events::pending_reply::start_config_reload(
                app,
                op_tx,
                pending_tx,
                cfg,
                Some(said),
                None,
                Vec::new(),
            )
            .await;
        }
        WebSearchAsk::Say(words) => super::feedback::sys_msg(app, words),
        WebSearchAsk::Error(words) => super::feedback::error_msg(app, words),
    }
}
