//! `ProfilePanel`: pick the current session's agent convention profile.
//!
//! Enter picks the profile under the cursor for this session, `s` also saves
//! it as the configured default, as in the permissions and thinking pickers.

use std::sync::Arc;

use crate::runtime::terminal::Frame;
use agent::config::{Config, Profile};
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
};

use super::{
    handle_arrow_navigation, pad, render_hints, render_table_list, split_panel, PanelAction,
};
use crate::theme::theme;

#[derive(Debug)]
pub(crate) struct ProfilePanel {
    idx: usize,
    /// The session's profile (the row with the `●` marker).
    active: Profile,
}

impl ProfilePanel {
    pub(crate) fn new(active: Profile) -> Self {
        let idx = Profile::ALL
            .iter()
            .position(|profile| *profile == active)
            .unwrap_or(0);
        Self { idx, active }
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config) {
        let (body, footer) = split_panel(area);
        let n = Profile::ALL.len();
        let sel = self.idx.min(n - 1);

        render_table_list(frame, body, n, sel, |i, is_sel| {
            let profile = Profile::ALL[i];
            let is_active = profile == self.active;
            let marker = if is_active { "● " } else { "  " };
            let name_color = if is_sel {
                theme().accent
            } else if is_active {
                theme().text
            } else {
                theme().hint
            };
            Line::from(vec![
                super::prefix_span(is_sel),
                Span::styled(marker.to_string(), Style::default().fg(theme().accent)),
                Span::styled(
                    pad(profile.as_str(), 14),
                    Style::default().fg(name_color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(
                    profile.description().to_string(),
                    Style::default().fg(theme().hint),
                ),
                Span::raw("  "),
                Span::styled(
                    profile.instruction_files().join(", "),
                    Style::default().fg(theme().muted),
                ),
            ])
        });

        render_hints(
            frame,
            footer,
            &[
                ("↑↓", "navigate"),
                ("↵/space", "this session"),
                ("s", "save as default"),
                ("esc", "close"),
            ],
        );
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent, _cfg: &mut Arc<Config>) -> PanelAction {
        if handle_arrow_navigation(key, &mut self.idx, Profile::ALL.len()) {
            return PanelAction::None;
        }
        let save = match key.code {
            KeyCode::Enter | KeyCode::Char(' ') => false,
            KeyCode::Char('s' | 'S') => true,
            _ => return PanelAction::None,
        };
        PanelAction::SetProfile {
            profile: Profile::ALL[self.idx],
            save,
        }
    }
}
