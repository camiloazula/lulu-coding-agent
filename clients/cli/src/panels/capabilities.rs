//! `CapabilitiesPanel`: show every capability as a tree.
//!
//! Layout:
//! - A capability whose kind is unique is shown as a level-0 row by name.
//! - Multiple non-open capabilities with the same kind are grouped under a
//!   level-0 kind row; the parent enables/disables the kind, and the children
//!   are radio choices for the selected implementation.
//! - Locked capabilities stay visible but cannot be enabled or disabled.

use std::sync::Arc;

use crate::config_writer::ConfigWriter;
use agent::Config;
use agent::Registry;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::runtime::terminal::Frame;

use super::{
    handle_arrow_navigation_skip, render_hints, render_table_list, split_panel, PanelAction,
};
use crate::theme::theme;

mod view_model;

#[cfg(test)]
use agent::capabilities_core::{capability_statuses_from, Capability, CapabilityKind};
#[cfg(test)]
use view_model::group_capabilities;
use view_model::{build_rows, first_actionable_row, CapabilityNode, GroupState, Row};

const CHILD_INDENT: &str = "  ";
const NAME_COLUMN_WIDTH: usize = 20;
#[derive(Debug)]
pub(crate) struct CapabilitiesPanel {
    /// The agent's registry: the panel lists its capabilities, no others.
    registry: Arc<Registry>,
    rows: Vec<Row>,
    /// Selected row index (skips locked rows on navigation).
    idx: usize,
}

impl CapabilitiesPanel {
    pub(crate) fn new(cfg: &Config, registry: Arc<Registry>) -> Self {
        let rows = build_rows(cfg, &registry);
        let idx = first_actionable_row(&rows).unwrap_or(0);
        Self {
            registry,
            rows,
            idx,
        }
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config) {
        let (b, f) = split_panel(area);
        let n = self.rows.len();
        let sel = self.idx.min(n.saturating_sub(1));
        render_table_list(frame, b, n, sel, |i, is_sel| match &self.rows[i] {
            Row::Group { label, state, .. } => render_group_row(label, *state, is_sel),
            Row::Capability {
                level,
                parent_disabled,
                cap,
            } => render_capability_row(cap, *level, *parent_disabled, is_sel),
        });

        render_hints(
            frame,
            f,
            &[
                ("↑↓", "navigate"),
                ("↵", "select"),
                ("space", "enable/disable"),
                ("esc", "close"),
            ],
        );
    }

    pub(crate) fn handle_key(
        &mut self,
        key: KeyEvent,
        cfg: &mut Arc<Config>,
        global_cfg: &mut Arc<Config>,
        writer: &ConfigWriter,
    ) -> PanelAction {
        if matches!(
            key.code,
            KeyCode::Up | KeyCode::Down | KeyCode::Home | KeyCode::End
        ) {
            let n = self.rows.len();
            let mut idx = self.idx;
            let consumed =
                handle_arrow_navigation_skip(key, &mut idx, n, |i| self.rows[i].actionable());
            self.idx = idx;
            if consumed {
                return PanelAction::None;
            }
        }

        let activate = matches!(key.code, KeyCode::Enter);
        let toggle = matches!(key.code, KeyCode::Char(' '));
        if !activate && !toggle {
            return PanelAction::None;
        }
        let Some(row) = self.rows.get(self.idx).cloned() else {
            return PanelAction::None;
        };

        let changed = match row {
            Row::Group {
                children, state, ..
            } if state != GroupState::Locked => {
                let enable = state != GroupState::Enabled;
                super::apply_config_change(cfg, global_cfg, writer, |c| {
                    for cap in children.iter().filter(|cap| !cap.locked) {
                        c.capabilities.entry(cap.id.clone()).or_default().enabled = enable;
                    }
                });
                true
            }
            Row::Capability { cap, .. } if !cap.locked => {
                super::apply_config_change(cfg, global_cfg, writer, |c| {
                    if cap.multi_slot {
                        if let Some(slot) = cap.slot {
                            c.set_capability_slot(slot.to_string(), cap.id.clone());
                        }
                    } else {
                        let enabled = !cap.enabled;
                        if enabled || cap.selected {
                            if let Some(slot) = cap.slot {
                                c.set_capability_slot(slot.to_string(), cap.id.clone());
                            }
                        }
                        c.capabilities.entry(cap.id.clone()).or_default().enabled = enabled;
                    }
                });
                true
            }
            _ => false,
        };

        if changed {
            self.rows = build_rows(cfg, &self.registry);
            self.idx = self.idx.min(self.rows.len().saturating_sub(1));
            if !self.rows.get(self.idx).is_some_and(Row::actionable) {
                if let Some(idx) = first_actionable_row(&self.rows) {
                    self.idx = idx;
                }
            }
            // Rebuild the agent so capability changes take effect on the next
            // turn, never in the middle of an in-flight model/tool loop.
            PanelAction::ReloadConfig
        } else {
            PanelAction::None
        }
    }
}

fn render_group_row(label: &str, state: GroupState, is_sel: bool) -> Line<'static> {
    let marker = match state {
        GroupState::Enabled | GroupState::Locked => "◉ ",
        GroupState::Disabled => "○ ",
        GroupState::Mixed => "◐ ",
    };
    let marker_color = if state == GroupState::Locked || (state == GroupState::Disabled && !is_sel)
    {
        theme().hint
    } else {
        theme().accent
    };
    let color = if is_sel {
        theme().accent
    } else if matches!(state, GroupState::Locked | GroupState::Disabled) {
        theme().muted
    } else {
        theme().text
    };

    Line::from(vec![
        super::prefix_span(is_sel),
        Span::styled(marker.to_string(), Style::default().fg(marker_color)),
        Span::styled(
            label.to_string(),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
    ])
}

fn render_capability_row(
    cap: &CapabilityNode,
    level: usize,
    parent_disabled: bool,
    is_sel: bool,
) -> Line<'static> {
    let marker = capability_marker(cap, parent_disabled);
    let active = !parent_disabled && cap.active;
    let color = if is_sel {
        theme().accent
    } else if cap.locked || parent_disabled {
        theme().muted
    } else if active {
        theme().text
    } else {
        theme().muted
    };
    // ◉ enabled in `ok` / ○ disabled in `hint` — the glyph AND colour carry
    // on/off, rather than the same ☑ tinted two ways. Locked caps stay dim.
    let marker_color = if cap.locked || parent_disabled {
        theme().hint
    } else if active {
        theme().ok
    } else {
        theme().hint
    };
    let name_width = NAME_COLUMN_WIDTH.saturating_sub(CHILD_INDENT.len() * level);
    let mut spans = vec![super::prefix_span(is_sel)];
    if level > 0 {
        spans.push(Span::styled(
            CHILD_INDENT.to_string(),
            Style::default().fg(theme().hint),
        ));
    }
    spans.extend([
        Span::styled(marker.to_string(), Style::default().fg(marker_color)),
        Span::styled(
            format!("{:<name_width$}", cap.name),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
        Span::styled(cap.description.clone(), Style::default().fg(theme().hint)),
    ]);
    Line::from(spans)
}

fn capability_marker(cap: &CapabilityNode, parent_disabled: bool) -> &'static str {
    if parent_disabled && !cap.locked {
        "○ "
    } else if cap.locked {
        "◉ "
    } else if cap.multi_slot {
        if cap.selected {
            "◉ "
        } else {
            "○ "
        }
    } else if cap.enabled {
        "◉ "
    } else {
        "○ "
    }
}

#[cfg(test)]
mod tests;
