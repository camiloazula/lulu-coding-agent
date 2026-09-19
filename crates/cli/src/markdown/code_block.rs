//! Framed code block rendering.
//!
//! The frame is two dim horizontal rules with the language label tucked
//! into the top rule (`─── lang ─────`), and the code body indented and
//! dim-styled between them. We do not yet do syntax highlighting; that's
//! a follow-up if it becomes worth the dep.

use ratatui::{
    style::{Modifier, Style},
    text::{Line, Span},
};

use crate::markdown::highlighter::highlight;
use crate::theme::DIM_COLOR;

pub(crate) struct CodeBlockFrame {
    lang: Option<String>,
    body: String,
}

impl CodeBlockFrame {
    pub(crate) fn new(lang: Option<String>) -> Self {
        let lang = lang.and_then(|s| {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        });
        Self {
            lang,
            body: String::new(),
        }
    }

    pub(crate) fn push_text(&mut self, t: &str) {
        self.body.push_str(t);
    }

    pub(crate) fn render(self, width: u16) -> Vec<Line<'static>> {
        // Mermaid flowcharts render as inline box-art; on any unsupported
        // diagram type or parse failure this returns None and we fall through
        // to the normal framed-code rendering of the raw source.
        if self.lang.as_deref() == Some("mermaid") {
            if let Some(lines) = crate::markdown::mermaid::render_mermaid(self.body.trim(), width) {
                return lines;
            }
        }

        let rule_width = (width as usize).clamp(8, 80).saturating_sub(2);
        let mut lines: Vec<Line<'static>> = Vec::new();

        // Top rule with language label.
        let top = match &self.lang {
            Some(lang) => {
                let label = format!(" {lang} ");
                let remaining =
                    rule_width.saturating_sub(crate::ui_text::display_width(&label) + 3);
                vec![
                    Span::styled("───".to_string(), Style::default().fg(DIM_COLOR)),
                    Span::styled(
                        label,
                        Style::default().fg(DIM_COLOR).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled("─".repeat(remaining), Style::default().fg(DIM_COLOR)),
                ]
            }
            None => vec![Span::styled(
                "─".repeat(rule_width),
                Style::default().fg(DIM_COLOR),
            )],
        };
        lines.push(Line::from(top));

        // Code body. Try syntax highlighting first. Otherwise (unknown
        // language, no language tag, or highlighting failed), fall back to
        // plain dim styling for the whole body.
        let body = self.body.trim_end_matches('\n');
        if let Some(highlighted) = highlight(body, self.lang.as_deref()) {
            for hl_line in highlighted {
                lines.push(Line::from(hl_line.spans));
            }
        } else {
            for raw in body.split('\n') {
                lines.push(Line::from(Span::styled(
                    raw.to_string(),
                    Style::default().fg(DIM_COLOR),
                )));
            }
        }

        // Bottom rule.
        lines.push(Line::from(Span::styled(
            "─".repeat(rule_width),
            Style::default().fg(DIM_COLOR),
        )));

        lines
    }
}
