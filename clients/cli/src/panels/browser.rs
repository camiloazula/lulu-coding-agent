//! The browser sheet (§10 `/browser`): the `browser` capability
//! (chromiumoxide driving Chrome).
//!
//! A headless switch, the window size (`WxH`) and the Chrome executable as
//! values, and Restart (Start while Chrome is not running) and Stop as
//! actions; the detail line says whether Chrome runs. Settings are saved to
//! `capabilities.browser.configurations` and applied through
//! [`capability_browser::BrowserCapability::configure_from`], which Chrome
//! reads at its next launch: a change while it runs applies after a restart.

use std::sync::Arc;

use agent::Config;

use super::sheet::{Row, RowId, Scope, Sheet, SheetEvent, SheetOwner};
use super::{apply_config_change_with, PanelAction};
use crate::config_writer::ConfigWriter;
use crate::format::Unset;

/// The setting rows, each its id and label.
const HEADLESS: RowId = RowId {
    id: "headless",
    label: "Headless",
};
const WINDOW: RowId = RowId {
    id: "window",
    label: "Window size",
};
const CHROME: RowId = RowId {
    id: "chrome",
    label: "Chrome path",
};
/// Every setting row, in row order, for the label-style test.
#[cfg(test)]
pub(super) const ROWS: [RowId; 3] = [HEADLESS, WINDOW, CHROME];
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
        let sheet =
            Sheet::new("Browser", Scope::Saved, rows(cfg, running)).with_note(note(running));
        Self { browser, sheet }
    }
}

/// Whether Chrome runs, and when a change reaches it.
const fn note(running: bool) -> &'static str {
    if running {
        "Chrome is running; a change applies after a restart."
    } else {
        "Chrome is not running; a change applies when it starts."
    }
}

fn rows(cfg: &Config, running: bool) -> Vec<Row> {
    let stored = |key: &str| {
        Some(cfg.capability_config_str("browser", key, "")).filter(|value| !value.is_empty())
    };
    let headless = cfg.capability_config_str("browser", HEADLESS.id, "true") != "false";
    vec![
        Row::toggle(HEADLESS.id, HEADLESS.label, headless).describe("Chrome without a window"),
        Row::value(
            WINDOW.id,
            WINDOW.label,
            stored(WINDOW.id).as_deref(),
            Unset::Default(None),
        )
        .detail("Width x height, such as 1280x800; anything else is the default."),
        Row::value(
            CHROME.id,
            CHROME.label,
            stored(CHROME.id).as_deref(),
            Unset::Default(Some("auto-detect")),
        ),
        Row::action(
            RESTART,
            if running {
                "Restart browser"
            } else {
                "Start browser"
            },
            false,
        ),
        Row::action(STOP, "Stop browser", false),
    ]
}

/// Normalize a window size to canonical `WxH` (or empty for the default).
/// Anything that isn't `<digits>x<digits>` becomes empty, so `configure_from`
/// reads it as the default: a lenient "clear" for typos, `default` or blank.
fn normalize_window(text: &str) -> String {
    let text = text.trim().to_lowercase();
    if let Some((w, h)) = text.split_once('x') {
        if let (Ok(w), Ok(h)) = (w.trim().parse::<u32>(), h.trim().parse::<u32>()) {
            return format!("{w}x{h}");
        }
    }
    String::new()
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
        self.sheet.set_note(note(running));
    }

    fn answer(
        &mut self,
        event: SheetEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        let (key, value) = match event {
            SheetEvent::Close => return PanelAction::Close,
            // The CLI awaits the close or relaunch; the sheet stays open and
            // its detail line follows Chrome.
            SheetEvent::Run(row) if row == RESTART => return PanelAction::BrowserRestart,
            SheetEvent::Run(row) if row == STOP => return PanelAction::BrowserStop,
            SheetEvent::Toggle(row) if row == HEADLESS.id => {
                let on = cfg.capability_config_str("browser", HEADLESS.id, "true") != "false";
                (HEADLESS.id, (!on).to_string())
            }
            SheetEvent::Save { row, value } if row == WINDOW.id => {
                (WINDOW.id, normalize_window(&value))
            }
            SheetEvent::Save { row, value } if row == CHROME.id => {
                (CHROME.id, value.trim().to_string())
            }
            _ => return PanelAction::None,
        };
        let browser = Arc::clone(&self.browser);
        apply_config_change_with(
            cfg,
            global_cfg,
            writer,
            |c| c.set_capability_config_str("browser", key, &value),
            move |config| browser.configure_from(config),
        );
        self.refresh(cfg, global_cfg);
        PanelAction::None
    }
}

#[cfg(test)]
mod tests {
    use super::normalize_window;

    #[test]
    fn normalize_window_canonicalizes_or_clears() {
        assert_eq!(normalize_window("1280x800"), "1280x800");
        assert_eq!(normalize_window(" 1024 X 768 "), "1024x768");
        assert_eq!(normalize_window("default"), "");
        assert_eq!(normalize_window(""), "");
        assert_eq!(normalize_window("junk"), "");
    }
}
