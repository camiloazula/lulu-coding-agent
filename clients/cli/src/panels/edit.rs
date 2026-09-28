//! Shared configuration and single-line editing behavior.

use std::sync::Arc;

use agent::Config;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

use crate::{config_writer::ConfigWriter, runtime::terminal::Frame};

use super::prefix_span;
use crate::theme::theme;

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
    let mut new_global = (**global_cfg).clone();
    mutate(&mut new_global);
    let mut new_cfg = (**cfg).clone();
    mutate(&mut new_cfg);
    writer.save(new_global.clone());
    after_save(&new_cfg);
    *global_cfg = Arc::new(new_global);
    *cfg = Arc::new(new_cfg);
}
/// Char width of the fixed selection prefix every edit-field row carries
/// ([`prefix_span`] renders `"→ "` / `"  "`). Owned here so the value column,
/// and the cursor column derived from it in [`set_cursor_at_field_end`], stay
/// in one place instead of being re-encoded as a magic offset per panel.
pub(crate) const EDIT_PREFIX_W: u16 = 2;

/// The (value, color) pair for a boolean toggle row: accent `on` / dim `off`.
/// Shared by the panels that render an enabled/headless-style toggle.
pub(crate) fn bool_display(on: bool) -> (String, Color) {
    if on {
        ("on".to_string(), theme().accent)
    } else {
        ("off".to_string(), theme().hint)
    }
}

/// Render a text-field value: the live edit buffer when editing (the real
/// terminal cursor is parked at its end), a dim placeholder when unset,
/// otherwise the stored value.
pub(crate) fn text_value(
    stored: &str,
    edit_buffer: Option<&String>,
    placeholder: &str,
) -> (String, Color) {
    if let Some(buf) = edit_buffer {
        (buf.clone(), theme().accent)
    } else if stored.is_empty() {
        (placeholder.to_string(), theme().hint)
    } else {
        (stored.to_string(), theme().hint)
    }
}

/// Build the standard 3-span edit-field row: the [`prefix_span`] selection
/// marker, a padded bold label (accent when selected, else text), then
/// the value in `value_color`. The fixed [`EDIT_PREFIX_W`] prefix means the
/// value always starts at column `EDIT_PREFIX_W + label_w` — the same column
/// [`set_cursor_at_field_end`] parks the cursor at, so the two can't drift.
/// `editing` says the value is the live edit buffer (never read it off the
/// colour: under `NO_COLOR` every colour is the same).
pub(crate) fn edit_field_line(
    label: &str,
    label_w: usize,
    is_sel: bool,
    editing: bool,
    mut value: String,
    value_color: Color,
    row_width: usize,
) -> Line<'static> {
    // Keep the tail next to the caret visible and reserve one terminal cell
    // for the real cursor.
    if editing {
        value = edit_field_view(&value, row_width, label_w);
    }
    let label_color = if is_sel { theme().accent } else { theme().text };
    Line::from(vec![
        prefix_span(is_sel),
        Span::styled(
            pad(label, label_w),
            Style::default()
                .fg(label_color)
                .add_modifier(Modifier::BOLD),
        ),
        Span::styled(value, Style::default().fg(value_color)),
    ])
}

/// Horizontal viewport for a single-line edit value. The fixed prefix and
/// label consume the left side of the row; one cell remains available for the
/// terminal cursor. Long values retain their tail with a leading ellipsis.
pub(crate) fn edit_field_view(value: &str, row_width: usize, label_w: usize) -> String {
    let fixed = usize::from(EDIT_PREFIX_W).saturating_add(label_w);
    let value_width = row_width.saturating_sub(fixed).saturating_sub(1);
    crate::ui_text::truncate_start_to_width(value, value_width)
}

/// Park the terminal cursor at the end of an edit field's value. `area` is
/// the panel body, `row` the selected row index, `value` the rendered field
/// value, and `label_w` the padded label width. The value column is derived
/// here from the fixed [`EDIT_PREFIX_W`]-cell selection prefix plus the label
/// width, so callers no longer hardcode a magic column offset (which had to
/// stay in lockstep with [`edit_field_line`]). Shared by the edit panels.
pub(crate) fn set_cursor_at_field_end(
    frame: &mut Frame,
    area: Rect,
    row: usize,
    value: &str,
    label_w: usize,
) {
    let col_offset = EDIT_PREFIX_W + label_w as u16;
    let visible = edit_field_view(value, area.width as usize, label_w);
    let value_width = crate::ui_text::display_width(&visible) as u16;
    let cur_x = area.x + col_offset + value_width;
    let cur_y = area.y + row as u16;
    frame.set_cursor_position((cur_x.min(area.right().saturating_sub(1)), cur_y));
}
/// Apply a plain text-edit keystroke to `buf`: Backspace pops, an unmodified
/// Char appends. Returns true if the key was consumed. Like the palette's
/// query editing but without the selection-index reset — for the
/// edit panels' single-field buffers. (Panels needing input validation, e.g.
/// digit-only fields, must keep their own handler.)
pub(crate) fn handle_text_edit_input(key: KeyEvent, buf: &mut String) -> bool {
    use crossterm::event::KeyModifiers;
    match key.code {
        KeyCode::Backspace => {
            buf.pop();
            true
        }
        KeyCode::Char(ch)
            if !key.modifiers.contains(KeyModifiers::CONTROL)
                && !key.modifiers.contains(KeyModifiers::ALT) =>
        {
            buf.push(ch);
            true
        }
        _ => false,
    }
}

/// Append a clipboard paste to a single-line edit buffer, dropping control
/// characters. Bracketed paste delivers the clipboard verbatim, including any
/// trailing newline or embedded tabs; stripping them keeps a multi-line
/// clipboard from corrupting a single-line field (API key, base URL) or
/// smuggling in a literal newline that a panel would treat as a field-save.
pub(crate) fn paste_into_buffer(buf: &mut String, s: &str) {
    buf.extend(s.chars().filter(|c| !c.is_control()));
}
