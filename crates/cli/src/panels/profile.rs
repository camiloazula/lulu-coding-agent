//! `ProfilePanel`: pick the active agent convention profile.

use std::sync::Arc;

use crate::runtime::terminal::Frame;
use capability_profile::Profile;
use config::Config;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
};

use super::{
    handle_arrow_navigation, pad, render_hints, render_table_list, split_panel, PanelAction,
    DIM_COLOR, PRIMARY, SECONDARY, THIRD,
};

#[derive(Debug)]
pub(crate) struct ProfilePanel {
    idx: usize,
}

impl ProfilePanel {
    pub(crate) fn new(cfg: &Config) -> Self {
        let current = capability_profile::profile_from_config(cfg);
        let idx = Profile::ALL
            .iter()
            .position(|profile| *profile == current)
            .unwrap_or(0);
        Self { idx }
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, cfg: &Config) {
        let (body, footer) = split_panel(area);
        let active = capability_profile::profile_from_config(cfg);
        let n = Profile::ALL.len();
        let sel = self.idx.min(n - 1);

        render_table_list(frame, body, n, sel, |i, is_sel| {
            let profile = Profile::ALL[i];
            let is_active = profile == active;
            let marker = if is_active { "● " } else { "  " };
            let name_color = if is_sel {
                PRIMARY
            } else if is_active {
                SECONDARY
            } else {
                DIM_COLOR
            };
            Line::from(vec![
                super::prefix_span(is_sel),
                Span::styled(marker.to_string(), Style::default().fg(PRIMARY)),
                Span::styled(
                    pad(profile.as_str(), 14),
                    Style::default().fg(name_color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    profile.description().to_string(),
                    Style::default().fg(DIM_COLOR),
                ),
                Span::raw("  "),
                Span::styled(
                    profile.instruction_files().join(", "),
                    Style::default().fg(THIRD),
                ),
            ])
        });

        render_hints(
            frame,
            footer,
            &[("↑↓", "navigate"), ("↵/space", "select"), ("esc", "close")],
        );
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent, _cfg: &mut Arc<Config>) -> PanelAction {
        if handle_arrow_navigation(key, &mut self.idx, Profile::ALL.len()) {
            return PanelAction::None;
        }
        if matches!(key.code, KeyCode::Enter | KeyCode::Char(' ')) {
            return PanelAction::SetProfile(Profile::ALL[self.idx].as_str().to_string());
        }
        PanelAction::None
    }
}
