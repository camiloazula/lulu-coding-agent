//! `ThinkingPanel`: reasoning-effort picker for the active model's provider.
//!
//! The level list is built dynamically from the active provider's supported
//! efforts (owned by the provider crate, plus the universal "off"), so the
//! picker shows ONLY valid levels for the current model — no cross-provider
//! annotations. Enter picks the effort under the cursor for this session, `s`
//! also saves it as the provider's default (see `agent::effort`).

use std::sync::Arc;

use crate::runtime::terminal::Frame;
use agent::Config;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
};

use super::{
    handle_arrow_navigation, prefix_span, render_hints, render_table_list, split_panel, PanelAction,
};
use crate::theme::theme;

#[derive(Debug)]
pub(crate) struct ThinkingPanel {
    /// Selectable level names for the active provider, in display order. Always
    /// starts with "off"; the rest are the provider's own supported efforts.
    levels: Vec<&'static str>,
    /// Cursor across the rows.
    idx: usize,
    /// Currently-active level (the one with the `●` marker).
    sel: usize,
}

impl ThinkingPanel {
    pub(crate) fn new(levels: Vec<&'static str>, current_level: &str) -> Self {
        let sel = levels.iter().position(|l| *l == current_level).unwrap_or(0);
        Self {
            levels,
            idx: sel,
            sel,
        }
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config) {
        let (body, hints) = split_panel(area);
        render_table_list(frame, body, self.levels.len(), self.idx, |i, is_sel| {
            let name = self.levels[i];
            let active = if i == self.sel { "● " } else { "  " };
            let color = if is_sel { theme().accent } else { theme().text };
            Line::from(vec![
                prefix_span(is_sel),
                Span::styled(active.to_string(), Style::default().fg(theme().accent)),
                Span::styled(
                    name.to_string(),
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ),
            ])
        });
        render_hints(
            frame,
            hints,
            &[
                ("↑↓", "navigate"),
                ("↵/space", "this session"),
                ("s", "save as default"),
                ("esc", "close"),
            ],
        );
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent, _cfg: &mut Arc<Config>) -> PanelAction {
        if handle_arrow_navigation(key, &mut self.idx, self.levels.len()) {
            return PanelAction::None;
        }
        // Enter picks the level for this session; `s` also saves it as the
        // configured default, as in the permissions picker.
        let save = match key.code {
            KeyCode::Enter | KeyCode::Char(' ') => false,
            KeyCode::Char('s' | 'S') => true,
            _ => return PanelAction::None,
        };
        self.sel = self.idx;
        PanelAction::SetThinking {
            level: self.levels[self.sel].to_string(),
            save,
        }
    }
}

#[cfg(test)]
mod tests {
    /// The picker shows "off" first, then each provider's OWN effort values —
    /// `OpenAI`'s `none`/`xhigh` and Anthropic's `max` are not interchangeable.
    #[test]
    fn picker_shows_each_providers_own_levels() {
        let openai = agent::providers::effort_level_names(agent::Provider::OpenAi);
        assert_eq!(openai[0], "off");
        assert!(openai.contains(&"none"), "openai exposes its own `none`");
        assert!(openai.contains(&"xhigh"), "openai exposes `xhigh`");
        assert!(!openai.contains(&"max"), "`max` is Anthropic-only");

        let anthropic = agent::providers::effort_level_names(agent::Provider::Anthropic);
        assert_eq!(anthropic[0], "off");
        assert!(anthropic.contains(&"max"), "anthropic exposes `max`");
        assert!(!anthropic.contains(&"none"), "`none` is OpenAI-only");
    }
}
