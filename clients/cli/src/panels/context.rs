//! `ContextPanel`: a read-only view of the model's context-window usage.
//!
//! Opened by `/context`. Shows the live breakdown (messages / tool schemas /
//! system prompt, plus the autocompact buffer and free space when the window is
//! known) against the model's window. The window itself is a per-model setting
//! now — change it from `/model` by opening the selected model's settings, not
//! here.

use std::sync::Arc;

use crate::runtime::terminal::Frame;
use agent::capabilities_core::budget::BudgetLadder;
use agent::Config;
use agent::ContextBreakdown;
use crossterm::event::KeyEvent;
use ratatui::{
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
};

use super::{
    inset_panel_content, pad, render_hints, split_panel, PanelAction, DIM_COLOR, PRIMARY, SECONDARY,
};

#[derive(Debug)]
pub(crate) struct ContextPanel {
    /// Display-only rendering of the active selection. Never parsed back —
    /// see `agent::ModelRef` for why a model id is not a decidable string.
    model_label: String,
    /// Sum of the live "used" segments.
    used_tokens: usize,
    /// The fixed used segments (messages / tool schemas / system prompt).
    used: Vec<(String, usize)>,
    /// The model's context window (from `Model::context_window_tokens()`), or
    /// `0` when the endpoint did not advertise one.
    window: usize,
}

impl ContextPanel {
    pub(crate) fn new(model_label: String, breakdown: &ContextBreakdown) -> Self {
        let used = breakdown
            .segments
            .iter()
            .map(|s| (s.label.clone(), s.tokens))
            .collect();
        Self {
            model_label,
            used_tokens: breakdown.used_tokens,
            used,
            window: breakdown.window_tokens,
        }
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config) {
        let (b, f) = split_panel(area);
        let content = inset_panel_content(b);
        super::render_panel_lines(frame, content, self.lines());

        render_hints(frame, f, &[("esc", "close")]);
    }

    fn lines(&self) -> Vec<Line<'static>> {
        let window = self.window;

        let mut lines: Vec<Line<'static>> = Vec::new();

        // ── report header ───────────────────────────────────────────────────
        let usage_summary = if window == 0 {
            format!(
                "  ·  {} used  ·  window unknown",
                fmt_tokens(self.used_tokens)
            )
        } else {
            format!(
                "  ·  {} / {} ({:.0}%)",
                fmt_tokens(self.used_tokens),
                fmt_tokens(window),
                pct_of(self.used_tokens, window),
            )
        };
        lines.push(Line::from(vec![
            Span::styled(self.model_label.clone(), Style::default().fg(SECONDARY)),
            Span::styled(usage_summary, Style::default().fg(DIM_COLOR)),
        ]));

        // ── segment rows ────────────────────────────────────────────────────
        for (label, tokens) in &self.used {
            lines.push(segment_line(label, *tokens, window));
        }
        if window != 0 {
            // Reserve = the compaction headroom kept free; free = the remainder.
            let reserve = window.saturating_sub(BudgetLadder::new(window).compact_trigger);
            let free = window
                .saturating_sub(self.used_tokens)
                .saturating_sub(reserve);
            lines.push(segment_line("Autocompact buffer", reserve, window));
            lines.push(segment_line("Free space", free, window));
        }

        lines.push(Line::from(Span::raw("")));
        lines.push(Line::from(Span::styled(
            "set context_window in /model -> model settings",
            Style::default().fg(DIM_COLOR),
        )));

        lines
    }

    pub(crate) fn handle_key(&mut self, _key: KeyEvent, _cfg: &mut Arc<Config>) -> PanelAction {
        // Read-only view; Esc-to-close is handled by `ActivePanel`.
        PanelAction::None
    }
}

/// Color a row by how much of the window it occupies: heavy rows glow
/// PRIMARY orange, mid rows SECONDARY orange, and light rows inherit the
/// terminal foreground for dark/light compatibility.
fn usage_color(pct: f64) -> Color {
    if pct >= 40.0 {
        PRIMARY
    } else if pct >= 15.0 {
        SECONDARY
    } else {
        Color::Reset
    }
}

fn segment_line(label: &str, tokens: usize, window: usize) -> Line<'static> {
    let pct = (window != 0).then(|| pct_of(tokens, window));
    let color = pct.map_or(Color::Reset, usage_color);
    let percentage = pct.map_or_else(|| "      —".to_string(), |pct| format!("  {pct:>5.1}%"));
    Line::from(vec![
        Span::styled("● ", Style::default().fg(color)),
        Span::styled(pad(label, 20), Style::default().fg(color)),
        Span::styled(
            format!("{:>7}", fmt_tokens(tokens)),
            Style::default().fg(color),
        ),
        Span::styled(percentage, Style::default().fg(DIM_COLOR)),
    ])
}

/// Compact token count: `86.1k` / `33k` / `512`.
fn fmt_tokens(n: usize) -> String {
    if n >= 1000 {
        let s = format!("{:.1}", n as f64 / 1000.0);
        let s = s.strip_suffix(".0").map_or(s.clone(), str::to_string);
        format!("{s}k")
    } else {
        n.to_string()
    }
}

fn pct_of(tokens: usize, window: usize) -> f64 {
    debug_assert_ne!(window, 0);
    tokens as f64 / window as f64 * 100.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line_text(line: &Line<'_>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect()
    }

    #[test]
    fn unknown_window_is_named_without_fake_capacity_or_percentages() {
        let panel = ContextPanel {
            model_label: "openai:custom".to_string(),
            used_tokens: 4_371,
            used: vec![("Messages".to_string(), 4_000)],
            window: 0,
        };
        let text = panel
            .lines()
            .iter()
            .map(line_text)
            .collect::<Vec<_>>()
            .join("\n");

        assert!(text.contains("4.4k used  ·  window unknown"));
        assert!(text.contains('—'));
        assert!(!text.contains("(0%)"));
        assert!(!text.contains("Autocompact buffer"));
        assert!(!text.contains("Free space"));
    }

    #[test]
    fn known_window_keeps_percentages_and_capacity_rows() {
        let panel = ContextPanel {
            model_label: "openai:gpt".to_string(),
            used_tokens: 50_000,
            used: vec![("Messages".to_string(), 40_000)],
            window: 100_000,
        };
        let text = panel
            .lines()
            .iter()
            .map(line_text)
            .collect::<Vec<_>>()
            .join("\n");

        assert!(text.contains("50k / 100k (50%)"));
        assert!(text.contains("Autocompact buffer"));
        assert!(text.contains("Free space"));
    }
}
