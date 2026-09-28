//! `PermissionsPanel`: pick the permission mode.

use std::sync::Arc;

use crate::runtime::terminal::Frame;
use agent::Config;
use capability_permission::Mode;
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
pub(crate) struct PermissionsPanel {
    idx: usize,
    /// The session's mode when the picker opened, marked `●`.
    current: Mode,
}

/// The one-line blurb for a mode (presentation copy only — spelling and order
/// stay owned by the enum). An exhaustive match, so adding a mode without a
/// blurb is a compile error rather than a row that silently never renders,
/// which is what the previous parallel `const` array would have produced.
fn mode_blurb(mode: Mode) -> &'static str {
    match mode {
        Mode::Default => "Confirm every file write/edit and shell command before it runs.",
        Mode::Auto => "A model screens each write/shell call: routine runs, risky asks.",
        Mode::Bypass => "Skip all permission checks. Exercise caution.",
    }
}

impl PermissionsPanel {
    pub(crate) fn new(current_mode: &str) -> Self {
        let current = Mode::from_config_str(current_mode);
        let idx = Mode::ALL.iter().position(|m| *m == current).unwrap_or(0);
        Self { idx, current }
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config) {
        let (b, f) = split_panel(area);
        let current_mode = self.current;

        let n = Mode::ALL.len();
        let sel = self.idx.min(n - 1);
        render_table_list(frame, b, n, sel, |i, is_sel| {
            let (mode, desc) = (Mode::ALL[i], mode_blurb(Mode::ALL[i]));
            let is_active = mode == current_mode;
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
                    pad(mode.as_str(), 14),
                    Style::default().fg(name_color).add_modifier(Modifier::BOLD),
                ),
                Span::styled(desc.to_string(), Style::default().fg(theme().hint)),
            ])
        });

        render_hints(
            frame,
            f,
            &[
                ("↑↓", "navigate"),
                ("↵/space", "this session"),
                ("s", "save as default"),
                ("esc", "close"),
            ],
        );
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent, _cfg: &mut Arc<Config>) -> PanelAction {
        if handle_arrow_navigation(key, &mut self.idx, Mode::ALL.len()) {
            return PanelAction::None;
        }
        // Enter picks the mode for this session; `s` also saves it as the
        // configured default. The App applies either through the one path
        // that asks the agent; the panel never touches state itself.
        let save = match key.code {
            KeyCode::Enter | KeyCode::Char(' ') => false,
            KeyCode::Char('s' | 'S') => true,
            _ => return PanelAction::None,
        };
        PanelAction::SetPermissionMode {
            mode: Mode::ALL[self.idx],
            save,
        }
    }
}
