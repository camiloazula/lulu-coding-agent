//! The browser sheet (§10 `/browser`): the `browser` capability
//! (chromiumoxide driving Chrome).
//!
//! A headless switch, the window size (`WxH`) and the Chrome executable as
//! values, and Restart (Start while Chrome is not running) and Stop as
//! actions; the note says whether Chrome runs. Settings are saved to
//! `capabilities.browser.configurations` and applied through
//! [`capability_browser::BrowserCapability::configure_from`], which Chrome
//! reads at its next launch: a change while it runs applies after a restart.
//! The fields, their words and the changes are
//! `agent::settings_fields::browser`'s, the same the app's window uses.

use std::sync::Arc;

use agent::settings_fields::browser::{self, CHROME, HEADLESS, WINDOW};
use agent::Config;

use super::sheet::{Row, Scope, Sheet, SheetEvent, SheetOwner};
use super::PanelAction;
use crate::format::Unset;
use agent::config_writer::ConfigWriter;

/// The action rows' ids; their labels follow whether Chrome runs.
const RESTART: &str = "restart";
const STOP: &str = "stop";

#[derive(Debug)]
pub(crate) struct BrowserSheet {
    browser: Arc<capability_browser::BrowserCapability>,
    sheet: Sheet,
}

impl BrowserSheet {
    pub(crate) fn new(browser: Arc<capability_browser::BrowserCapability>, cfg: &Config) -> Self {
        let running = browser.is_running();
        let sheet = Sheet::new(browser::TITLE, Scope::Saved, rows(cfg, running))
            .with_note(browser::note(running));
        Self { browser, sheet }
    }
}

fn rows(cfg: &Config, running: bool) -> Vec<Row> {
    vec![
        Row::toggle(HEADLESS.id, HEADLESS.label, browser::headless(cfg))
            .describe(browser::HEADLESS_DESCRIPTION),
        Row::value(
            WINDOW.id,
            WINDOW.label,
            browser::stored(cfg, WINDOW.id).as_deref(),
            Unset::Default(None),
        )
        .detail(browser::WINDOW_DETAIL),
        Row::value(
            CHROME.id,
            CHROME.label,
            browser::stored(cfg, CHROME.id).as_deref(),
            Unset::Default(Some(browser::CHROME_DEFAULT)),
        ),
        Row::action(RESTART, browser::restart_label(running), false),
        Row::action(STOP, browser::STOP_LABEL, false),
    ]
}

impl SheetOwner for BrowserSheet {
    fn sheet(&self) -> &Sheet {
        &self.sheet
    }

    fn sheet_mut(&mut self) -> &mut Sheet {
        &mut self.sheet
    }

    fn refresh(&mut self, cfg: &Config, _global_cfg: &Config) {
        let running = self.browser.is_running();
        self.sheet.set_rows(rows(cfg, running));
        self.sheet.set_note(browser::note(running));
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let applied = Arc::clone(&self.browser);
        let after_save = move |config: &Config| applied.configure_from(config);
        match event {
            SheetEvent::Close => return PanelAction::Close,
            // The CLI awaits the close or relaunch; the sheet stays open and
            // its note follows Chrome.
            SheetEvent::Run(row) if row == RESTART => return PanelAction::BrowserRestart,
            SheetEvent::Run(row) if row == STOP => return PanelAction::BrowserStop,
            SheetEvent::Toggle(row) if row == HEADLESS.id => {
                browser::toggle_headless(cfg, global_cfg, writer, after_save);
            }
            SheetEvent::Save { row, value } if row == WINDOW.id => {
                browser::set_window(&value, cfg, global_cfg, writer, after_save);
            }
            SheetEvent::Save { row, value } if row == CHROME.id => {
                browser::set_chrome(&value, cfg, global_cfg, writer, after_save);
            }
            _ => return PanelAction::None,
        }
        self.refresh(cfg, global_cfg);
        PanelAction::None
    }
}
