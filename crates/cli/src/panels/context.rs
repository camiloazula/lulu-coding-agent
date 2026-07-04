//! `ContextPanel`: a read-only view of the model's context-window usage.
//!
//! Opened by `/context`. Shows the live breakdown (messages / tool schemas /
//! system prompt, plus the autocompact buffer and free space) against the
//! model's window. The window itself is a per-model setting now — change it in
//! `/model-settings` (it feeds `Model::context_window_tokens()`), not here.

use std::sync::Arc;

use crate::runtime::terminal::Frame;
use capabilities_core::budget::BudgetLadder;
use config::Config;
use crossterm::event::KeyEvent;
use engine::ContextBreakdown;
use ratatui::{
    layout::Rect,
    style::{Color, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use super::{pad, render_hints, split_panel, PanelAction, DIM_COLOR, PRIMARY, SECONDARY};

#[derive(Debug)]
pub(crate) struct ContextPanel {
    model_name: String,
    /// Sum of the live "used" segments.
    used_tokens: usize,
    /// The fixed used segments (messages / tool schemas / system prompt).
    used: Vec<(String, usize)>,
    /// The model's context window (from `Model::context_window_tokens()`).
    window: usize,
}

impl ContextPanel {
    pub(crate) fn new(model_name: String, breakdown: &ContextBreakdown) -> Self {
        let used = breakdown
            .segments
            .iter()
            .map(|s| (s.label.clone(), s.tokens))
            .collect();
        Self {
            model_name,
            used_tokens: breakdown.used_tokens,
            used,
            window: breakdown.window_tokens,
        }
    }

    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, _cfg: &Config) {
        let (b, f) = split_panel(area);
        let window = self.window;

        let mut lines: Vec<Line<'static>> = Vec::new();

        // ── report header ───────────────────────────────────────────────────
        lines.push(Line::from(vec![
            Span::styled(
                format!("  {}", self.model_name),
                Style::default().fg(SECONDARY),
            ),
            Span::styled(
                format!(
                    "  ·  {} / {} ({:.0}%)",
                    fmt_tokens(self.used_tokens),
                    fmt_tokens(window),
                    pct_of(self.used_tokens, window),
                ),
                Style::default().fg(DIM_COLOR),
            ),
        ]));

        // ── segment rows ────────────────────────────────────────────────────
        for (label, tokens) in &self.used {
            lines.push(segment_line(label, *tokens, window));
        }
        // Reserve = the compaction headroom kept free; free = the remainder.
        let reserve = window.saturating_sub(BudgetLadder::new(window).compact_trigger);
        let free = window
            .saturating_sub(self.used_tokens)
            .saturating_sub(reserve);
        lines.push(segment_line("Autocompact buffer", reserve, window));
        lines.push(segment_line("Free space", free, window));

        lines.push(Line::from(Span::raw("")));
        lines.push(Line::from(Span::styled(
            "  set the window in /model-settings (context_window)",
            Style::default().fg(DIM_COLOR),
        )));

        frame.render_widget(Paragraph::new(lines), b);

        render_hints(frame, f, &[("esc", "close")]);
    }

    pub(crate) fn handle_key(&mut self, _key: KeyEvent, _cfg: &mut Arc<Config>) -> PanelAction {
        // Read-only view; Esc-to-close is handled by `ActivePanel`.
        PanelAction::None
    }
}

/// Color a row by how much of the window it occupies: heavy rows glow
/// PRIMARY orange, mid rows SECONDARY orange, light rows fade to white.
fn usage_color(pct: f64) -> Color {
    if pct >= 40.0 {
        PRIMARY
    } else if pct >= 15.0 {
        SECONDARY
    } else {
        Color::White
    }
}

fn segment_line(label: &str, tokens: usize, window: usize) -> Line<'static> {
    let pct = pct_of(tokens, window);
    let color = usage_color(pct);
    Line::from(vec![
        Span::styled("  ● ", Style::default().fg(color)),
        Span::styled(pad(label, 20), Style::default().fg(color)),
        Span::styled(
            format!("{:>7}", fmt_tokens(tokens)),
            Style::default().fg(color),
        ),
        Span::styled(format!("  {pct:>5.1}%"), Style::default().fg(DIM_COLOR)),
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
    if window == 0 {
        0.0
    } else {
        tokens as f64 / window as f64 * 100.0
    }
}
