//! Read-only command result panel for slash commands that do not have their own
//! dedicated interactive panel.

use std::sync::Arc;

use crate::runtime::terminal::Frame;
use agent::Config;
use crossterm::event::{KeyCode, KeyEvent};
use ratatui::{
    layout::Rect,
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

use super::{inset_panel_content, pad, split_panel, PanelAction, CLOSE};
use crate::keymap::{Action, Binding, Key, Keymap};
use crate::theme::theme;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CommandResultTone {
    Info,
    Success,
    Warning,
    Error,
}

impl CommandResultTone {
    fn label(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Success => "done",
            Self::Warning => "check",
            Self::Error => "error",
        }
    }

    fn color(self) -> Color {
        match self {
            Self::Info => theme().info,
            Self::Success => theme().ok,
            Self::Warning => theme().accent,
            Self::Error => theme().err,
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct CommandResultSection {
    heading: String,
    rows: Vec<(String, String)>,
}

#[derive(Debug, Clone)]
pub(crate) struct CommandResultPanel {
    title: String,
    tone: CommandResultTone,
    sections: Vec<CommandResultSection>,
    notes: Vec<String>,
    warnings: Vec<String>,
    scroll: usize,
}

impl CommandResultPanel {
    pub(crate) fn new(title: impl Into<String>, tone: CommandResultTone) -> Self {
        Self {
            title: title.into(),
            tone,
            sections: Vec::new(),
            notes: Vec::new(),
            warnings: Vec::new(),
            scroll: 0,
        }
    }

    pub(crate) fn with_section(
        mut self,
        heading: impl Into<String>,
        rows: impl IntoIterator<Item = (String, String)>,
    ) -> Self {
        self.sections.push(CommandResultSection {
            heading: heading.into(),
            rows: rows.into_iter().collect(),
        });
        self
    }

    pub(crate) fn with_note(mut self, note: impl Into<String>) -> Self {
        self.notes.push(note.into());
        self
    }

    pub(crate) fn with_warning(mut self, warning: impl Into<String>) -> Self {
        self.warnings.push(warning.into());
        self
    }

    #[cfg(test)]
    pub(crate) fn title(&self) -> &str {
        &self.title
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config) {
        let (body, footer) = split_panel(area);
        let content = inset_panel_content(body);
        let lines = self.lines();
        let page = content.height as usize;
        let max_scroll = lines.len().saturating_sub(page);
        let scroll = self.scroll.min(max_scroll);
        let visible = lines
            .into_iter()
            .skip(scroll)
            .take(page)
            .collect::<Vec<_>>();

        super::render_panel_lines(frame, content, visible);

        self.keymap().render_hint_row(frame, footer);
    }

    pub(crate) fn keymap(&self) -> Keymap {
        Keymap::sheet(vec![
            Binding::new(
                &[Key::UP, Key::DOWN, Key::PAGE_UP, Key::PAGE_DOWN, Key::HOME],
                Action::Scroll,
            ),
            CLOSE,
        ])
    }

    pub(crate) fn handle_key(&mut self, key: KeyEvent, _cfg: &mut Arc<Config>) -> PanelAction {
        match key.code {
            KeyCode::Up => {
                self.scroll = self.scroll.saturating_sub(1);
                PanelAction::None
            }
            KeyCode::Down => {
                self.scroll = self.scroll.saturating_add(1);
                PanelAction::None
            }
            KeyCode::PageUp => {
                self.scroll = self.scroll.saturating_sub(6);
                PanelAction::None
            }
            KeyCode::PageDown => {
                self.scroll = self.scroll.saturating_add(6);
                PanelAction::None
            }
            KeyCode::Home => {
                self.scroll = 0;
                PanelAction::None
            }
            _ => PanelAction::None,
        }
    }

    fn lines(&self) -> Vec<Line<'static>> {
        let mut lines = Vec::new();
        lines.push(Line::from(vec![
            Span::styled(
                self.title.clone(),
                Style::default()
                    .fg(self.tone.color())
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("  {}", self.tone.label()),
                Style::default().fg(theme().hint),
            ),
        ]));

        for section in &self.sections {
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                section.heading.clone(),
                Style::default()
                    .fg(theme().text)
                    .add_modifier(Modifier::BOLD),
            )));
            let label_w = section
                .rows
                .iter()
                .map(|(label, _)| crate::ui_text::display_width(label))
                .max()
                .unwrap_or(0)
                .clamp(12, 20);
            for (label, value) in &section.rows {
                lines.push(Line::from(vec![
                    Span::styled(
                        pad(label, label_w + 2),
                        Style::default()
                            .fg(theme().text)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(value.clone(), Style::default().fg(theme().text)),
                ]));
            }
        }

        if !self.notes.is_empty() {
            lines.push(Line::from(""));
            for note in &self.notes {
                lines.push(Line::from(Span::styled(
                    note.clone(),
                    Style::default().fg(theme().hint),
                )));
            }
        }

        if !self.warnings.is_empty() {
            let warning_color = CommandResultTone::Warning.color();
            lines.push(Line::from(""));
            lines.push(Line::from(Span::styled(
                "Warnings",
                Style::default()
                    .fg(warning_color)
                    .add_modifier(Modifier::BOLD),
            )));
            for warning in &self.warnings {
                lines.push(Line::from(vec![
                    Span::styled(
                        "! ",
                        Style::default()
                            .fg(warning_color)
                            .add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(warning.clone(), Style::default().fg(warning_color)),
                ]));
            }
        }

        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warning_rows_have_a_glyph_and_warning_color() {
        let lines = CommandResultPanel::new("Status", CommandResultTone::Info)
            .with_warning("No model configured.")
            .lines();
        let text = |line: &Line<'_>| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        };

        let heading = lines
            .iter()
            .find(|line| text(line) == "Warnings")
            .expect("warning heading");
        assert_eq!(heading.spans[0].style.fg, Some(theme().accent));

        let warning = lines
            .iter()
            .find(|line| text(line) == "! No model configured.")
            .expect("warning row");
        assert_eq!(warning.spans[0].style.fg, Some(theme().accent));
        assert_eq!(warning.spans[1].style.fg, Some(theme().accent));
        assert_ne!(warning.spans[1].style.fg, Some(theme().hint));
    }
}
