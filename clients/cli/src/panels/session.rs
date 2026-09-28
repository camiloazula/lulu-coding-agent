//! `SessionPanel`: browse / load / delete saved sessions.

use std::sync::Arc;

use crate::runtime::terminal::Frame;
use agent::Config;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::Style,
    text::{Line, Span},
};

use super::{
    handle_arrow_navigation, pad, render_table_list, split_panel, PanelAction, CLOSE, MOVE, USE_ROW,
};
use crate::keymap::{Action, Binding, Key, Keymap};
use crate::theme::theme;

#[derive(Debug)]
pub(crate) struct SessionPanel {
    sessions: Vec<agent::capabilities_core::SessionMeta>,
    idx: usize,
}

impl SessionPanel {
    pub(crate) fn new(sessions: Vec<agent::capabilities_core::SessionMeta>) -> Self {
        Self { sessions, idx: 0 }
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config) {
        let (b, f) = split_panel(area);

        let n = self.sessions.len();
        let sel = self.idx.min(n.saturating_sub(1));
        render_table_list(frame, b, n, sel, |i, is_sel| {
            let s = &self.sessions[i];
            let ts: String = s.timestamp.chars().take(19).collect();
            let id_color = if is_sel { theme().accent } else { theme().text };
            Line::from(vec![
                super::prefix_span(is_sel),
                Span::styled(pad(&s.id, 28), Style::default().fg(id_color)),
                Span::styled(
                    pad(&format!("{} turns", s.turns), 10),
                    Style::default().fg(theme().hint),
                ),
                Span::styled(pad(&ts, 21), Style::default().fg(theme().hint)),
                Span::styled(pad(&s.model, 32), Style::default().fg(theme().hint)),
            ])
        });

        self.keymap().render_hint_row(frame, f);
    }

    pub(crate) fn keymap(&self) -> Keymap {
        if self.sessions.is_empty() {
            return Keymap::sheet(vec![CLOSE]);
        }
        Keymap::sheet(vec![
            MOVE,
            Binding::new(USE_ROW, Action::Load),
            Binding::new(const { &[Key::char('d')] }, Action::Delete),
            CLOSE,
        ])
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent, _cfg: &mut Arc<Config>) -> PanelAction {
        let n = self.sessions.len();
        if handle_arrow_navigation(key, &mut self.idx, n) {
            return PanelAction::None;
        }
        if matches!(key.code, KeyCode::Enter | KeyCode::Char(' ')) && !self.sessions.is_empty() {
            let session_id = self.sessions[self.idx.min(n - 1)].id.clone();
            // Hand the id to the CLI, which dispatches `AgentOp::LoadSession`
            // as a pending reply so the event loop stays responsive and a
            // failed load is reported instead of silently dropped.
            return PanelAction::LoadSession(session_id);
        }
        if key.code == KeyCode::Char('d') && !self.sessions.is_empty() {
            // The panel handler is sync, so the delete itself is handed to the
            // CLI's panel dispatcher, which runs it through session memory,
            // reports the outcome, and drops the row only once the session is
            // gone (the active session can be refused mid-turn).
            let session_id = self.sessions[self.idx.min(n - 1)].id.clone();
            return PanelAction::DeleteSession(session_id);
        }
        PanelAction::None
    }

    /// Drop the row for a session that no longer exists.
    pub(crate) fn remove_session(&mut self, session_id: &str) {
        self.sessions.retain(|session| session.id != session_id);
        if self.idx >= self.sessions.len() && self.idx > 0 {
            self.idx = self.sessions.len().saturating_sub(1);
        }
    }

    #[cfg(test)]
    pub(crate) fn session_ids(&self) -> Vec<&str> {
        self.sessions
            .iter()
            .map(|session| session.id.as_str())
            .collect()
    }
}
