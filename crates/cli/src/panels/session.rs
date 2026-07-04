//! `SessionPanel`: browse / load / delete saved sessions.

use std::sync::Arc;

use crate::runtime::terminal::Frame;
use config::Config;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::Style,
    text::{Line, Span},
};

use super::{
    handle_arrow_navigation, pad, render_hints, render_table_list, split_panel, PanelAction,
    DIM_COLOR, PRIMARY, SECONDARY,
};

#[derive(Debug)]
pub(crate) struct SessionPanel {
    sessions: Vec<sessions::SessionMeta>,
    idx: usize,
}

impl SessionPanel {
    pub(crate) fn new(sessions: Vec<sessions::SessionMeta>) -> Self {
        Self { sessions, idx: 0 }
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config) {
        let (b, f) = split_panel(area);

        let n = self.sessions.len();
        let sel = self.idx.min(n.saturating_sub(1));
        render_table_list(frame, b, n, sel, |i, is_sel| {
            let s = &self.sessions[i];
            let ts: String = s.timestamp.chars().take(19).collect();
            let id_color = if is_sel { PRIMARY } else { SECONDARY };
            Line::from(vec![
                super::prefix_span(is_sel),
                Span::styled(pad(&s.id, 28), Style::default().fg(id_color)),
                Span::styled(
                    pad(&format!("{} turns", s.turns), 10),
                    Style::default().fg(DIM_COLOR),
                ),
                Span::styled(pad(&ts, 21), Style::default().fg(DIM_COLOR)),
                Span::styled(pad(&s.model, 32), Style::default().fg(DIM_COLOR)),
            ])
        });

        render_hints(
            frame,
            f,
            &[
                ("↑↓", "navigate"),
                ("↵/space", "load"),
                ("d", "delete"),
                ("esc", "close"),
            ],
        );
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent, _cfg: &mut Arc<Config>) -> PanelAction {
        let n = self.sessions.len();
        if handle_arrow_navigation(key, &mut self.idx, n) {
            return PanelAction::None;
        }
        if matches!(key.code, KeyCode::Enter | KeyCode::Char(' ')) && !self.sessions.is_empty() {
            let session_id = self.sessions[self.idx.min(n - 1)].id.clone();
            // Hand the id to the CLI, which dispatches `EngineOp::LoadSession`
            // as a pending reply so the event loop stays responsive and a
            // failed load is reported instead of silently dropped.
            return PanelAction::LoadSession(session_id);
        }
        if key.code == KeyCode::Char('d') && !self.sessions.is_empty() {
            // Pop the entry locally; the actual delete fires on tokio block — but
            // the panel handler is sync. We surface the delete via a message and
            // let the CLI's panel-dispatcher handle the async work.
            let removed = self.sessions.remove(self.idx.min(n - 1));
            if self.idx >= self.sessions.len() && self.idx > 0 {
                self.idx -= 1;
            }
            // Schedule the actual disk delete on a detached task — best-effort.
            tokio::spawn(async move {
                let _ = sessions::delete_session(&removed.id).await;
            });
            return PanelAction::None;
        }
        PanelAction::None
    }
}
