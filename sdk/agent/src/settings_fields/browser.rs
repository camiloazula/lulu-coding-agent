//! The browser page (design spec §10 `/browser`): the `browser`
//! capability (chromiumoxide driving Chrome).
//!
//! A headless switch, the window size (`WxH`) and the Chrome executable as
//! values, and Restart (Start while Chrome is not running) and Stop as
//! actions; the note says whether Chrome runs. Settings are saved to
//! `capabilities.browser.configurations`; the client applies them through
//! the capability (`after_save`), which Chrome reads at its next launch: a
//! change while it runs applies after a restart.

use std::sync::Arc;

use config::Config;

use super::FieldId;
use crate::config_writer::{apply_config_change_with, ConfigWriter};

/// The capability the settings belong to.
pub const CAPABILITY: &str = "browser";

/// The page's title.
pub const TITLE: &str = "Browser";

/// The setting rows, each its id and label.
pub const HEADLESS: FieldId = FieldId {
    id: "headless",
    label: "Headless",
};
pub const WINDOW: FieldId = FieldId {
    id: "window",
    label: "Window size",
};
pub const CHROME: FieldId = FieldId {
    id: "chrome",
    label: "Chrome path",
};

/// What the headless switch says it is.
pub const HEADLESS_DESCRIPTION: &str = "Chrome without a window";
/// The window size's detail line.
pub const WINDOW_DETAIL: &str = "Width x height, such as 1280x800; anything else is the default.";
/// What the Chrome path is when none is set.
pub const CHROME_DEFAULT: &str = "auto-detect";

/// The Stop action's label.
pub const STOP_LABEL: &str = "Stop browser";

/// The Restart action's label: `Start browser` while Chrome is not running.
#[must_use]
pub const fn restart_label(running: bool) -> &'static str {
    if running {
        "Restart browser"
    } else {
        "Start browser"
    }
}

/// Whether Chrome runs, and when a change reaches it.
#[must_use]
pub const fn note(running: bool) -> &'static str {
    if running {
        "Chrome is running; a change applies after a restart."
    } else {
        "Chrome is not running; a change applies when it starts."
    }
}

/// Whether Chrome runs without a window: on unless the config says `false`.
#[must_use]
pub fn headless(cfg: &Config) -> bool {
    cfg.capability_config_str(CAPABILITY, HEADLESS.id, "true") != "false"
}

/// What the config stores for browser setting `key`, `None` when unset.
#[must_use]
pub fn stored(cfg: &Config, key: &str) -> Option<String> {
    Some(cfg.capability_config_str(CAPABILITY, key, "")).filter(|value| !value.is_empty())
}

/// Normalize a window size to canonical `WxH` (or empty for the default).
/// Anything that isn't `<digits>x<digits>` becomes empty, so the browser
/// reads it as the default: a lenient "clear" for typos, `default` or blank.
#[must_use]
pub fn normalize_window(text: &str) -> String {
    let text = text.trim().to_lowercase();
    if let Some((w, h)) = text.split_once('x') {
        if let (Ok(w), Ok(h)) = (w.trim().parse::<u32>(), h.trim().parse::<u32>()) {
            return format!("{w}x{h}");
        }
    }
    String::new()
}

fn set(
    key: &str,
    value: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
    after_save: impl FnOnce(&Config),
) {
    apply_config_change_with(
        cfg,
        global_cfg,
        writer,
        |c| c.set_capability_config_str(CAPABILITY, key, value),
        after_save,
    );
}

/// Flip the headless switch. `after_save` runs on the new config once it is
/// saved: the client hands it to the browser capability.
pub fn toggle_headless(
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
    after_save: impl FnOnce(&Config),
) {
    let next = (!headless(cfg)).to_string();
    set(HEADLESS.id, &next, cfg, global_cfg, writer, after_save);
}

/// Save the window size, as [`normalize_window`] reads `text`.
pub fn set_window(
    text: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
    after_save: impl FnOnce(&Config),
) {
    set(
        WINDOW.id,
        &normalize_window(text),
        cfg,
        global_cfg,
        writer,
        after_save,
    );
}

/// Save the Chrome executable's path (empty: auto-detect).
pub fn set_chrome(
    text: &str,
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
    after_save: impl FnOnce(&Config),
) {
    set(CHROME.id, text.trim(), cfg, global_cfg, writer, after_save);
}

/// What a restart that worked says.
pub const RESTARTED: &str = "Browser restarted.";
/// What a stop says.
pub const STOPPED: &str = "Browser stopped.";

/// What a restart that failed says.
#[must_use]
pub fn restart_failed(error: &str) -> String {
    format!("Browser restart failed: {error}")
}

#[cfg(test)]
mod tests;
