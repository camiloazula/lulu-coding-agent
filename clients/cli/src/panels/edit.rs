//! Changing the config from a panel, and the text helpers its sheet uses.

use std::sync::Arc;

use agent::Config;

use crate::config_writer::ConfigWriter;

pub(crate) fn pad(s: &str, w: usize) -> String {
    let len = crate::ui_text::display_width(s);
    match len.cmp(&w) {
        std::cmp::Ordering::Equal => s.to_string(),
        std::cmp::Ordering::Greater => crate::ui_text::truncate_to_width(s, w),
        std::cmp::Ordering::Less => {
            let mut out = s.to_string();
            out.push_str(&" ".repeat(w - len));
            out
        }
    }
}

/// Clone the active runtime/global configs, apply `mutate`, enqueue the global
/// doc for persistence, and swap both Arcs. The single path panels take to
/// change persisted config, so the clone → save → swap contract lives here.
pub(crate) fn apply_config_change(
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
    mutate: impl Fn(&mut Config),
) {
    apply_config_change_with(cfg, global_cfg, writer, mutate, |_| {});
}

/// Like [`apply_config_change`], but runs `after_save` on the new config
/// after it is persisted and before the `Arc` swap — for live-apply side
/// effects (e.g. re-initialising telemetry) that must read the saved values.
pub(crate) fn apply_config_change_with(
    cfg: &mut Arc<Config>,
    global_cfg: &mut Arc<Config>,
    writer: &ConfigWriter,
    mutate: impl Fn(&mut Config),
    after_save: impl FnOnce(&Config),
) {
    let mut new_cfg = (**cfg).clone();
    mutate(&mut new_cfg);
    let mut new_global = (**global_cfg).clone();
    mutate(&mut new_global);
    // A provider only the project file declares gets a global section from an
    // edit: it takes its protocol along, or the global doc would stop loading.
    new_global.inherit_protocols(&new_cfg);
    // What the next start would compute for each provider's key: the route test
    // between the user's file as it now is and the merged view. An edit that
    // gives a project-defined provider the address in the user's own file (the
    // advice of the withheld-key notice) frees its key in this session too, and
    // one that leaves it unfixed keeps it withheld, instead of a stale mark that
    // lasts until the next start.
    let providers: Vec<_> = new_cfg.providers.keys().cloned().collect();
    for provider in &providers {
        new_cfg.withhold_by_route(&new_global, provider);
    }
    writer.save(new_global.clone());
    after_save(&new_cfg);
    *global_cfg = Arc::new(new_global);
    *cfg = Arc::new(new_cfg);
}

/// Append a clipboard paste to a single-line edit buffer, dropping control
/// characters. Bracketed paste delivers the clipboard verbatim, including any
/// trailing newline or embedded tabs; stripping them keeps a multi-line
/// clipboard from corrupting a single-line field (API key, base URL) or
/// smuggling in a literal newline that a sheet would treat as a field-save.
pub(crate) fn paste_into_buffer(buf: &mut String, s: &str) {
    buf.extend(s.chars().filter(|c| !c.is_control()));
}
