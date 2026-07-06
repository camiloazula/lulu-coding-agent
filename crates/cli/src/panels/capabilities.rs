//! `CapabilitiesPanel`: show every capability as a tree.
//!
//! Layout:
//! - A capability whose kind is unique is shown as a level-0 row by name.
//! - Multiple non-open capabilities with the same kind are grouped under a
//!   level-0 kind row; the parent enables/disables the kind, and the children
//!   are radio choices for the selected implementation.
//! - Locked capabilities stay visible but cannot be enabled or disabled.

use std::{collections::HashMap, sync::Arc};

use crate::config_writer::ConfigWriter;
use capabilities_core::{instantiate_all, Capability, CapabilityKind};
use config::Config;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::runtime::terminal::Frame;

use super::{
    handle_arrow_navigation_skip, render_hints, render_table_list, split_panel, PanelAction,
    ADD_COLOR, DIM_COLOR, PRIMARY, SECONDARY, THIRD,
};

const CHILD_INDENT: &str = "  ";
const NAME_COLUMN_WIDTH: usize = 20;

#[derive(Debug, Clone)]
struct CapabilityNode {
    slot: Option<&'static str>,
    id: String,
    name: String,
    description: String,
    selected: bool,
    enabled: bool,
    locked: bool,
    multi_slot: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GroupState {
    Enabled,
    Disabled,
    Mixed,
    Locked,
}

/// One renderable row in the capability tree.
#[derive(Debug, Clone)]
enum Row {
    Group {
        label: String,
        children: Vec<CapabilityNode>,
        state: GroupState,
    },
    Capability {
        level: usize,
        parent_disabled: bool,
        cap: CapabilityNode,
    },
}

impl Row {
    fn actionable(&self) -> bool {
        match self {
            Self::Group { state, .. } => *state != GroupState::Locked,
            Self::Capability { cap, .. } => !cap.locked,
        }
    }
}

#[derive(Debug)]
pub(crate) struct CapabilitiesPanel {
    rows: Vec<Row>,
    /// Selected row index (skips locked rows on navigation).
    idx: usize,
}

impl CapabilitiesPanel {
    pub(crate) fn new(cfg: &Config) -> Self {
        let rows = build_rows(cfg);
        let idx = first_actionable_row(&rows).unwrap_or(0);
        Self { rows, idx }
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
            self.rows = build_rows(cfg);
            self.idx = self.idx.min(self.rows.len().saturating_sub(1));
            if !self.rows.get(self.idx).is_some_and(Row::actionable) {
                if let Some(idx) = first_actionable_row(&self.rows) {
                    self.idx = idx;
                }
            }
            // Rebuild the agent so capability changes take effect on the next
            // turn, never in the middle of an in-flight model/tool loop.
            PanelAction::RefreshConfig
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
        DIM_COLOR
    } else {
        PRIMARY
    };
    let color = if is_sel {
        PRIMARY
    } else if matches!(state, GroupState::Locked | GroupState::Disabled) {
        THIRD
    } else {
        SECONDARY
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
    let active = !parent_disabled && (cap.enabled || cap.selected);
    let color = if is_sel {
        PRIMARY
    } else if cap.locked || parent_disabled {
        THIRD
    } else if active {
        SECONDARY
    } else {
        THIRD
    };
    // ◉ enabled in ADD_COLOR / ○ disabled in DIM — the glyph AND colour carry
    // on/off, rather than the same ☑ tinted two ways. Locked caps stay dim.
    let marker_color = if cap.locked || parent_disabled {
        DIM_COLOR
    } else if active {
        ADD_COLOR
    } else {
        DIM_COLOR
    };
    let name_width = NAME_COLUMN_WIDTH.saturating_sub(CHILD_INDENT.len() * level);
    let mut spans = vec![super::prefix_span(is_sel)];
    if level > 0 {
        spans.push(Span::styled(
            CHILD_INDENT.to_string(),
            Style::default().fg(DIM_COLOR),
        ));
    }
    spans.extend([
        Span::styled(marker.to_string(), Style::default().fg(marker_color)),
        Span::styled(
            format!("{:<name_width$}", cap.name),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
        Span::styled(cap.description.clone(), Style::default().fg(DIM_COLOR)),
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

/// Build the row list from the current registry + config state.
fn build_rows(cfg: &Config) -> Vec<Row> {
    let all = instantiate_all(cfg);
    let active_slots = active_slot_picks(cfg, &all);
    let groups = group_capabilities(&all);
    let mut rows = Vec::new();
    for group in groups {
        let multi_kind = group.caps.len() > 1;
        let nodes: Vec<CapabilityNode> = group
            .caps
            .iter()
            .map(|cap| build_node(cfg, cap.as_ref(), multi_kind, &active_slots))
            .collect();
        if multi_kind {
            let state = group_state(&nodes);
            rows.push(Row::Group {
                label: group.label.clone(),
                state,
                children: nodes.clone(),
            });
            let parent_disabled = state == GroupState::Disabled;
            rows.extend(nodes.into_iter().map(|cap| Row::Capability {
                level: 1,
                parent_disabled,
                cap,
            }));
        } else if let Some(cap) = nodes.into_iter().next() {
            rows.push(Row::Capability {
                level: 0,
                parent_disabled: false,
                cap,
            });
        }
    }
    rows
}

struct CapabilityGroup<'a> {
    label: String,
    caps: Vec<&'a Arc<dyn Capability>>,
}

fn group_capabilities(caps: &[Arc<dyn Capability>]) -> Vec<CapabilityGroup<'_>> {
    let mut groups: Vec<CapabilityGroup<'_>> = Vec::new();
    for cap in caps {
        let label = group_label(cap.as_ref());
        if let Some(group) = groups.iter_mut().find(|group| group.label == label) {
            group.caps.push(cap);
        } else {
            groups.push(CapabilityGroup {
                label,
                caps: vec![cap],
            });
        }
    }
    for group in &mut groups {
        group.caps.sort_by_key(|cap| display_label(cap.name()));
    }
    groups.sort_by(|a, b| {
        group_sort_label(a)
            .cmp(&group_sort_label(b))
            .then_with(|| a.label.cmp(&b.label))
    });
    groups
}

fn group_sort_label(group: &CapabilityGroup<'_>) -> String {
    if group.caps.len() == 1 {
        display_label(group.caps[0].name())
    } else {
        title_case_label(&group.label)
    }
}

fn build_node(
    cfg: &Config,
    cap: &dyn Capability,
    multi_kind: bool,
    active_slots: &HashMap<&'static str, String>,
) -> CapabilityNode {
    let slot = match cap.kind() {
        CapabilityKind::Slot(slot) => Some(slot),
        CapabilityKind::Mandatory | CapabilityKind::Open => None,
    };
    let active = slot
        .and_then(|slot| active_slots.get(slot))
        .is_some_and(|name| name == cap.name());
    CapabilityNode {
        slot,
        id: cap.name().to_string(),
        name: display_label(cap.name()),
        description: cap.description().to_string(),
        selected: active,
        enabled: capability_enabled(cfg, cap),
        locked: cap.locked(),
        multi_slot: multi_kind && slot.is_some(),
    }
}

fn active_slot_picks(cfg: &Config, caps: &[Arc<dyn Capability>]) -> HashMap<&'static str, String> {
    let mut by_slot: HashMap<&'static str, Vec<&Arc<dyn Capability>>> = HashMap::new();
    for cap in caps {
        if let CapabilityKind::Slot(slot) = cap.kind() {
            by_slot.entry(slot).or_default().push(cap);
        }
    }

    let mut active = HashMap::new();
    for (slot, candidates) in by_slot {
        let winner = match configured_slot_pick(cfg.capability_slots(), slot) {
            Some(configured) => candidates.iter().find(|cap| cap.name() == configured),
            None => candidates.first(),
        };
        if let Some(winner) = winner {
            active.insert(slot, winner.name().to_string());
        }
    }
    active
}

fn group_state(caps: &[CapabilityNode]) -> GroupState {
    let mut unlocked = caps.iter().filter(|cap| !cap.locked).peekable();
    if unlocked.peek().is_none() {
        return GroupState::Locked;
    }
    let mut any_enabled = false;
    let mut any_disabled = false;
    for cap in unlocked {
        if cap.enabled {
            any_enabled = true;
        } else {
            any_disabled = true;
        }
    }
    match (any_enabled, any_disabled) {
        (true, true) => GroupState::Mixed,
        (true, false) => GroupState::Enabled,
        (false, true) => GroupState::Disabled,
        (false, false) => GroupState::Locked,
    }
}

fn capability_enabled(cfg: &Config, cap: &dyn Capability) -> bool {
    cap.locked() || cfg.capability_enabled(cap.name())
}

fn first_actionable_row(rows: &[Row]) -> Option<usize> {
    rows.iter().position(Row::actionable)
}

fn group_label(cap: &dyn Capability) -> String {
    match cap.kind() {
        CapabilityKind::Open => display_label(cap.name()),
        other => title_case_label(kind_label(other)),
    }
}

fn kind_label(kind: CapabilityKind) -> &'static str {
    match kind {
        CapabilityKind::Mandatory => "mandatory",
        CapabilityKind::Open => unreachable!("open capabilities are grouped by capability name"),
        CapabilityKind::Slot(slot) => slot,
    }
}

fn configured_slot_pick<'a>(
    slot_picks: &'a HashMap<String, String>,
    slot: &'static str,
) -> Option<&'a str> {
    slot_picks
        .get(slot)
        .or_else(|| {
            if slot == "web-search" {
                slot_picks.get("web")
            } else {
                None
            }
        })
        .map(String::as_str)
}

fn display_capability_name(name: &str) -> &str {
    match name {
        "web-fetch-direct" => "web-fetch",
        "web-search-ddg" => "duckduckgo",
        "web-search-exa" => "exa",
        "web-search-tavily" => "tavily",
        other => other,
    }
}

fn display_label(name: &str) -> String {
    title_case_label(display_capability_name(name))
}

fn title_case_label(label: &str) -> String {
    let mut chars = label.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    first.to_uppercase().chain(chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct SlotCap(&'static str);

    impl Capability for SlotCap {
        fn name(&self) -> &'static str {
            self.0
        }

        fn kind(&self) -> CapabilityKind {
            CapabilityKind::Slot("web-search")
        }
    }

    #[test]
    fn multi_slot_children_are_always_radio_markers() {
        let disabled_selected = CapabilityNode {
            slot: Some("web-search"),
            id: "web-search-exa".into(),
            name: "Exa".into(),
            description: String::new(),
            selected: true,
            enabled: false,
            locked: false,
            multi_slot: true,
        };
        let enabled_unselected = CapabilityNode {
            selected: false,
            enabled: true,
            id: "web-search-tavily".into(),
            name: "Tavily".into(),
            ..disabled_selected.clone()
        };

        assert_eq!(capability_marker(&disabled_selected, false), "◉ ");
        assert_eq!(capability_marker(&enabled_unselected, false), "○ ");
        assert_eq!(capability_marker(&disabled_selected, true), "○ ");
    }

    #[test]
    fn slot_pick_is_displayed_even_when_candidate_is_disabled() {
        let mut cfg = Config::default();
        cfg.set_capability_slot("web-search", "web-search-exa");
        cfg.capabilities
            .entry("web-search-exa".into())
            .or_default()
            .enabled = false;

        let caps: Vec<Arc<dyn Capability>> = vec![
            Arc::new(SlotCap("web-search-ddg")),
            Arc::new(SlotCap("web-search-exa")),
        ];

        let active = active_slot_picks(&cfg, &caps);
        assert_eq!(
            active.get("web-search").map(String::as_str),
            Some("web-search-exa")
        );
    }
}
