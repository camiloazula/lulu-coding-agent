//! Bottom status bar (mode + model + thinking level).

use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::app::App;
use crate::theme::{DIM_COLOR, PRIMARY, SECONDARY, THIRD};

/// Five-step circular fill glyphs, ordered empty → full. Indexed by the
/// utilisation fraction rounded to the nearest quarter, so the single
/// glyph reads as a pie chart of how full the context window is.
const CTX_CIRCLE_GLYPHS: [&str; 5] = ["○", "◔", "◑", "◕", "●"];

/// Linearly interpolate between two `Rgb` colours by `t` ∈ [0, 1]. Drives
/// the context circle's colour ramp from the secondary accent (empty) to
/// the primary accent (full). Non-`Rgb` inputs fall back to `to`.
fn lerp_rgb(from: Color, to: Color, t: f64) -> Color {
    let t = t.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| (f64::from(a) + (f64::from(b) - f64::from(a)) * t).round() as u8;
    match (from, to) {
        (Color::Rgb(fr, fg, fb), Color::Rgb(tr, tg, tb)) => {
            Color::Rgb(mix(fr, tr), mix(fg, tg), mix(fb, tb))
        }
        _ => to,
    }
}

/// Context-utilisation indicator: a pie-circle whose colour ramps from the
/// secondary accent (empty) to the primary accent (full) as the context
/// window fills, followed by the percentage. Rendered from the very first
/// frame — before any usage event lands it reads `○ 0%`.
fn context_usage_spans(app: &App) -> Vec<Span<'static>> {
    let frac = if app.context_window_tokens == 0 {
        0.0
    } else {
        (app.context_used_tokens as f64 / app.context_window_tokens as f64).clamp(0.0, 1.0)
    };
    let pct = (frac * 100.0).round() as u32;
    let glyph = CTX_CIRCLE_GLYPHS[((frac * 4.0).round() as usize).min(4)];
    let color = lerp_rgb(SECONDARY, PRIMARY, frac);
    vec![
        Span::styled(
            format!("{glyph} "),
            Style::default().fg(color).add_modifier(Modifier::BOLD),
        ),
        Span::styled(format!("{pct}%"), Style::default().fg(THIRD)),
    ]
}

pub(crate) fn status_permission_mode_label() -> &'static str {
    capability_permission::get_mode().as_str()
}

pub(crate) fn status_thinking_level_label(app: &App) -> String {
    capability_thinking::current_level(capability_thinking::provider_of(&app.model_name))
}

/// What the `Model:` slot shows. No model configured is a real state (fresh
/// install, or the config's `model:` key removed) — name it `none` instead of
/// rendering an empty slot that looks like a glitch. `/model` fills it.
pub(crate) fn status_model_label(app: &App) -> &str {
    if app.model_name.is_empty() {
        "none"
    } else {
        &app.model_name
    }
}

pub(crate) fn render_status_bar(
    app: &App,
    frame: &mut crate::runtime::terminal::Frame,
    status_area: Rect,
    _width: usize,
) {
    let mode_label = status_permission_mode_label();
    // Working is rendered in the top input border above, not here. Status
    // bar stays focused on persistent info: mode + cycle hint — except while
    // a first Ctrl+C has armed the quit sequence, when the slot shows the
    // press-again prompt instead (any other key disarms and restores it).
    let ctrl_c_armed = app
        .ctrl_c_armed_at
        .is_some_and(|t| t.elapsed() <= crate::app::CTRL_C_QUIT_WINDOW);
    let left = if ctrl_c_armed {
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                "press ctrl+c again to exit",
                Style::default().fg(PRIMARY).add_modifier(Modifier::BOLD),
            ),
        ])
    } else {
        Line::from(vec![
            Span::raw("  "),
            Span::styled("⏵⏵ ", Style::default().fg(PRIMARY)),
            Span::styled(
                mode_label,
                Style::default().fg(PRIMARY).add_modifier(Modifier::BOLD),
            ),
            Span::styled(" (shift+tab to cycle)", Style::default().fg(DIM_COLOR)),
        ])
    };

    // An unset model renders dim: it's the absence of a choice, not a value.
    let model_style = if app.model_name.is_empty() {
        Style::default().fg(DIM_COLOR)
    } else {
        Style::default().fg(THIRD)
    };
    let mut right_spans = vec![
        Span::styled("Model: ", Style::default().fg(SECONDARY)),
        Span::styled(status_model_label(app).to_string(), model_style),
        Span::styled(" │ ", Style::default().fg(DIM_COLOR)),
        Span::styled("Thinking: ", Style::default().fg(SECONDARY)),
        Span::styled(status_thinking_level_label(app), Style::default().fg(THIRD)),
        Span::styled(" │ ", Style::default().fg(DIM_COLOR)),
    ];
    // Context-utilisation circle sits last on the right, after Thinking.
    right_spans.extend(context_usage_spans(app));
    right_spans.push(Span::raw("  "));
    let right = Line::from(right_spans);
    let right_total: usize = right.spans.iter().map(|s| s.content.chars().count()).sum();
    let status_chunks = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Min(0),
            Constraint::Length(right_total as u16 + 2),
        ])
        .split(status_area);
    frame.render_widget(Paragraph::new(left), status_chunks[0]);
    frame.render_widget(Paragraph::new(right), status_chunks[1]);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Mutex, PoisonError};

    static CAPABILITY_STATE_LOCK: Mutex<()> = Mutex::new(());

    fn test_app(model_name: &str) -> App {
        App::new(
            model_name.to_string(),
            std::sync::Arc::new(config::Config::default()),
            std::sync::Arc::new(config::Config::default()),
            None,
            Vec::new(),
        )
    }

    #[test]
    fn status_model_label_names_the_unset_state() {
        let app = test_app("");
        assert_eq!(status_model_label(&app), "none");
        let app = test_app("openai:gpt");
        assert_eq!(status_model_label(&app), "openai:gpt");
    }

    #[test]
    fn status_permission_label_reads_live_capability_state() {
        let _guard = CAPABILITY_STATE_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        capability_permission::set_mode(capability_permission::Mode::Bypass);
        assert_eq!(status_permission_mode_label(), "bypass");
        capability_permission::set_mode(capability_permission::Mode::Default);
    }

    #[test]
    fn status_thinking_label_reads_live_capability_state() {
        let _guard = CAPABILITY_STATE_LOCK
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let app = test_app("openai:gpt-test");
        capability_thinking::set_level(config::Provider::OpenAi, "high");
        assert_eq!(status_thinking_level_label(&app), "high");
        capability_thinking::set_level(
            config::Provider::OpenAi,
            capability_thinking::DEFAULT_LEVEL,
        );
    }
}
