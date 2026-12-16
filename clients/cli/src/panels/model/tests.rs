use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use super::*;
use crate::format::Unset;
use crate::panels::providers::form::{
    API_KEY, API_KEY_ENV, BASE_URL, ENGINE, NAME, PROTOCOL, STRICT_TOOLS, TEST_CONNECTION,
};
use crate::panels::sheet::RowKind;
use crate::panels::NextAction;
use agent::config::BackendProtocol;
use agent::credentials::ExposeSecret;
use agent::model::{Engine, EngineChoice};
use agent::model_ops::{spawn_models_fetch, spawn_models_fetch_within};
use agent::present::ActionWords;
use std::sync::Mutex;

fn sheet(cfg: &Config) -> ModelSheet {
    ModelSheet::with_loaded_models(
        cfg,
        &[
            (ProviderName::anthropic(), vec!["claude-test".to_string()]),
            (
                ProviderName::openai(),
                vec!["gpt-a".to_string(), "gpt-test".to_string()],
            ),
        ],
    )
}

/// A config with the `anthropic` and `openai` providers and `model` in use.
fn in_use(model: &str) -> Config {
    let mut cfg = Config {
        model: Some(model.parse().unwrap()),
        ..Config::default()
    };
    crate::app::with_cloud_providers(&mut cfg);
    cfg
}

/// Press `code` (with `modifiers`) on the sheet, as `ActivePanel` hands keys
/// over. A key write the form starts is finished on the spot
/// (`KeyJob::run_to_end`) and what comes back is the action the run loop
/// would take after it.
fn press_with(
    sheet: &mut ModelSheet,
    code: KeyCode,
    modifiers: KeyModifiers,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> PanelAction {
    match press_raw(sheet, code, modifiers, cfg, global_cfg, writer) {
        PanelAction::WriteKey(job) => {
            let store = Arc::clone(writer.credentials());
            let (settled, next) = job.run_to_end(store.as_ref(), cfg, global_cfg, writer);
            sheet.key_write_settled(&settled, cfg);
            next.into_action()
        }
        action => action,
    }
}

/// A key as the run loop gets it: a key write is left for it to run.
fn press_raw(
    sheet: &mut ModelSheet,
    code: KeyCode,
    modifiers: KeyModifiers,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> PanelAction {
    SheetOwner::take_key(
        sheet,
        KeyEvent::new(code, modifiers),
        cfg,
        global_cfg,
        writer,
    )
}

fn press(
    sheet: &mut ModelSheet,
    code: KeyCode,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) -> PanelAction {
    press_with(sheet, code, KeyModifiers::NONE, cfg, global_cfg, writer)
}

fn type_text(
    sheet: &mut ModelSheet,
    text: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
) {
    for ch in text.chars() {
        press(sheet, KeyCode::Char(ch), cfg, global_cfg, writer);
    }
}

fn ids(sheet: &ModelSheet) -> Vec<String> {
    sheet
        .sheet()
        .rows()
        .iter()
        .map(|row| row.id.clone())
        .collect()
}

fn focused(sheet: &ModelSheet) -> String {
    sheet.sheet().focused().map(|row| row.id.clone()).unwrap()
}

mod api_keys;
mod engine;
mod groups;
mod named;
