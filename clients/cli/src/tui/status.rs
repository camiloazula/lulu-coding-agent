//! Bottom status bar (mode + model + thinking level).

use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::app::App;
use crate::format::FACT_SEPARATOR;
use crate::glyph::Glyph;
use crate::theme::{theme, Token};

/// Width of the context-utilisation meter, in cells.
const CTX_BAR_CELLS: usize = 10;

/// Context-utilisation indicator: a fixed-width meter of `▰` cells, the
/// filled ones ramping from the `text` token (empty) to the `accent` (full)
/// as the context window fills and the rest in `line`, then the
/// percentage. Until the model reports a window, the compact status display
/// uses the same readable `0%` fallback as an empty meter.
fn context_usage_spans(app: &App) -> Vec<Span<'static>> {
    let frac = context_usage_fraction(app);
    let filled = ((frac * CTX_BAR_CELLS as f64).round() as usize).min(CTX_BAR_CELLS);
    let color = theme().ramp(Token::Text, Token::Accent, frac);
    let cells = |n: usize| Glyph::Meter.as_str().repeat(n);
    vec![
        Span::styled(cells(filled), Style::default().fg(color)),
        Span::styled(
            cells(CTX_BAR_CELLS - filled),
            Style::default().fg(theme().line),
        ),
        Span::styled(
            format!(" {}", context_percentage(app)),
            Style::default().fg(theme().muted),
        ),
    ]
}

fn context_usage_fraction(app: &App) -> f64 {
    if app.turn.context_window_tokens == 0 {
        0.0
    } else {
        (app.turn.context_used_tokens as f64 / app.turn.context_window_tokens as f64)
            .clamp(0.0, 1.0)
    }
}

fn context_percentage(app: &App) -> String {
    if app.turn.context_window_tokens == 0 {
        "0%".to_string()
    } else {
        format!("{:.0}%", context_usage_fraction(app) * 100.0)
    }
}

/// The current session's permission mode, as the agent last confirmed it
/// (or the configured default before any change).
pub(crate) fn status_permission_mode_label(app: &App) -> &'static str {
    app.permission_mode().as_str()
}

pub(crate) fn status_thinking_level_label(app: &App) -> String {
    app.thinking_level()
}

/// What the model slot shows. No model configured is a real state (fresh
/// install, or the config's `model:` key removed) — say `not set` instead of
/// rendering an empty slot that looks like a glitch. `/model` fills it.
pub(crate) fn status_model_label(app: &App) -> String {
    app.model_label()
}

pub(crate) fn render_status_bar(
    app: &App,
    frame: &mut crate::runtime::terminal::Frame,
    status_area: Rect,
    _width: usize,
) {
    let ctrl_c_armed = app
        .turn
        .ctrl_c_armed_at
        .is_some_and(|t| t.elapsed() <= crate::app::CTRL_C_QUIT_WINDOW);
    let (left, right) = status_content(app, status_area.width as usize, ctrl_c_armed);
    let left_width = crate::ui_text::line_width(&left).min(status_area.width as usize) as u16;
    let right_width = crate::ui_text::line_width(&right).min(status_area.width as usize) as u16;
    let right_x = status_area.right().saturating_sub(right_width);
    let left_area = Rect::new(
        status_area.x,
        status_area.y,
        left_width.min(right_x.saturating_sub(status_area.x)),
        1,
    );
    let right_area = Rect::new(right_x, status_area.y, right_width, 1);
    frame.render_widget(Paragraph::new(left), left_area);
    frame.render_widget(Paragraph::new(right), right_area);
}

fn status_content(app: &App, width: usize, ctrl_c_armed: bool) -> (Line<'static>, Line<'static>) {
    let mode_label = status_permission_mode_label(app);
    let left_full = if ctrl_c_armed {
        Line::from(vec![
            Span::raw("  "),
            Span::styled(
                "press ctrl+c again to exit",
                Style::default()
                    .fg(theme().accent)
                    .add_modifier(Modifier::BOLD),
            ),
        ])
    } else {
        Line::from(vec![
            Span::raw("  "),
            Span::styled("⏵⏵ ", Style::default().fg(theme().accent)),
            Span::styled(
                mode_label,
                Style::default()
                    .fg(theme().accent)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(" (shift+tab to cycle)", Style::default().fg(theme().hint)),
        ])
    };
    let left_compact = if ctrl_c_armed {
        left_full.clone()
    } else {
        Line::from(vec![
            Span::raw("  "),
            Span::styled("⏵⏵ ", Style::default().fg(theme().accent)),
            Span::styled(
                mode_label,
                Style::default()
                    .fg(theme().accent)
                    .add_modifier(Modifier::BOLD),
            ),
        ])
    };

    let preferred_left = if width >= 100 {
        left_full
    } else {
        left_compact
    };
    let minimum_right: usize = if width >= 56 { 18 } else { 6 };
    let left_budget = width.saturating_sub(minimum_right.saturating_add(1));
    let left = crate::ui_text::fit_line_to_width(preferred_left, left_budget);
    let right_budget = width
        .saturating_sub(crate::ui_text::line_width(&left))
        .saturating_sub(1);
    let right = if width >= 100 {
        full_status_right(app, right_budget)
    } else if width >= 56 {
        compact_status_right(app, right_budget, true)
    } else {
        compact_status_right(app, right_budget, false)
    };
    (left, right)
}

fn model_style(app: &App) -> Style {
    if app.settings.model.is_none() {
        Style::default().fg(theme().hint)
    } else {
        Style::default().fg(theme().muted)
    }
}

fn full_status_right(app: &App, width: usize) -> Line<'static> {
    let thinking = status_thinking_level_label(app);
    let sep = crate::ui_text::display_width(FACT_SEPARATOR);
    let fixed_width = crate::ui_text::display_width("model ")
        + sep
        + crate::ui_text::display_width("effort ")
        + crate::ui_text::display_width(&thinking)
        + sep
        + CTX_BAR_CELLS
        + crate::ui_text::display_width(&format!(" {}", context_percentage(app)))
        + 2;
    if fixed_width >= width {
        return compact_status_right(app, width, true);
    }
    let model = crate::ui_text::truncate_to_width(&status_model_label(app), width - fixed_width);

    let mut right_spans = vec![
        Span::styled("model ", Style::default().fg(theme().text)),
        Span::styled(model, model_style(app)),
        Span::styled(FACT_SEPARATOR, Style::default().fg(theme().hint)),
        Span::styled("effort ", Style::default().fg(theme().text)),
        Span::styled(thinking, Style::default().fg(theme().muted)),
        Span::styled(FACT_SEPARATOR, Style::default().fg(theme().hint)),
    ];
    right_spans.extend(context_usage_spans(app));
    right_spans.push(Span::raw("  "));
    crate::ui_text::fit_line_to_width(Line::from(right_spans), width)
}

fn compact_status_right(app: &App, width: usize, include_thinking: bool) -> Line<'static> {
    let thinking = status_thinking_level_label(app);
    let percentage = context_percentage(app);
    // Compact: the values alone, `gpt · high · 42%`.
    let sep = crate::ui_text::display_width(FACT_SEPARATOR);
    let fixed_width = if include_thinking {
        sep + crate::ui_text::display_width(&thinking)
            + sep
            + crate::ui_text::display_width(&percentage)
            + 2
    } else {
        sep + crate::ui_text::display_width(&percentage) + 2
    };
    let model_budget = width.saturating_sub(fixed_width);
    let model = crate::ui_text::truncate_to_width(&status_model_label(app), model_budget);
    let mut spans = Vec::new();
    if !model.is_empty() {
        spans.push(Span::styled(model, model_style(app)));
    }
    if include_thinking {
        spans.extend([
            Span::styled(FACT_SEPARATOR, Style::default().fg(theme().hint)),
            Span::styled(thinking, Style::default().fg(theme().muted)),
        ]);
    }
    spans.extend([
        Span::styled(FACT_SEPARATOR, Style::default().fg(theme().hint)),
        Span::styled(percentage, Style::default().fg(theme().muted)),
        Span::raw("  "),
    ]);
    crate::ui_text::fit_line_to_width(Line::from(spans), width)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app(model: Option<agent::ModelRef>) -> App {
        App::new(
            model,
            std::sync::Arc::new(agent::Config::default()),
            std::sync::Arc::new(agent::Config::default()),
            None,
            Vec::new(),
        )
    }

    #[test]
    fn status_model_label_names_the_unset_state() {
        let app = test_app(None);
        assert_eq!(status_model_label(&app), "not set");
        assert_eq!(status_thinking_level_label(&app), "not set");
        let app = test_app(Some("openai:gpt".parse().unwrap()));
        assert_eq!(status_model_label(&app), "openai:gpt");
    }

    #[test]
    fn context_meter_is_a_fixed_width_bar_with_percentage() {
        let mut app = test_app(Some("openai:gpt".parse().unwrap()));
        app.turn.context_used_tokens = 42;
        app.turn.context_window_tokens = 100;
        let spans = context_usage_spans(&app);
        // filled bar + empty track + percentage.
        assert_eq!(spans.len(), 3);
        let filled = spans[0].content.chars().count();
        let empty = spans[1].content.chars().count();
        assert_eq!(filled + empty, CTX_BAR_CELLS, "the bar is always 10 cells");
        assert_eq!(filled, 4, "42% of 10 cells rounds to 4 filled");
        assert!(spans[0].content.chars().all(|c| c == '▰'));
        assert!(spans[1].content.chars().all(|c| c == '▰'));
        assert_eq!(spans[2].content, " 42%");
    }

    #[test]
    fn context_meter_warms_from_text_to_accent_in_the_theme() {
        use crate::theme::{with_theme, Depth, Mode, Theme};
        use agent::config::DiffPalette;
        let mut app = test_app(Some("openai:gpt".parse().unwrap()));
        app.turn.context_window_tokens = 100;
        for theme in [
            Theme::default(),
            Theme::new(Mode::Light, Depth::TrueColor, DiffPalette::Standard),
        ] {
            with_theme(theme, || {
                app.turn.context_used_tokens = 100;
                let full = context_usage_spans(&app);
                assert_eq!(full[0].style.fg, Some(theme.accent));
                assert_eq!(full[1].style.fg, Some(theme.line));
                assert_eq!(full[2].style.fg, Some(theme.muted));
                app.turn.context_used_tokens = 10;
                let low = context_usage_spans(&app);
                assert_eq!(
                    low[0].style.fg,
                    Some(theme.ramp(Token::Text, Token::Accent, 0.1))
                );
            });
        }
    }

    #[test]
    fn context_meter_defaults_an_unknown_window_to_zero() {
        let app = test_app(Some("openai:gpt".parse().unwrap()));
        let spans = context_usage_spans(&app);
        assert_eq!(spans[0].content.chars().count(), 0, "no cells filled");
        assert_eq!(spans[1].content.chars().count(), CTX_BAR_CELLS);
        assert_eq!(spans[2].content, " 0%");
    }

    /// The mode shown is the current session's, from the agent's
    /// `SessionSettingChanged`: no process static, so no lock.
    #[test]
    fn status_permission_label_reads_live_capability_state() {
        let mut app = test_app(None);
        assert_eq!(status_permission_mode_label(&app), "default");
        app.session_id = Some("s-1".to_string());
        app.session_setting_changed("s-1", "mode", "bypass");
        assert_eq!(status_permission_mode_label(&app), "bypass");
        app.session_setting_changed("s-2", "mode", "auto");
        assert_eq!(
            status_permission_mode_label(&app),
            "bypass",
            "another session's change is not shown"
        );
        app.reset_session_settings();
        assert_eq!(status_permission_mode_label(&app), "default");
    }

    /// The effort shown is the current session's for the selected provider,
    /// from the agent's `SessionSettingChanged`, else the configured
    /// default: no process static, so no lock.
    #[test]
    fn status_thinking_label_reads_the_sessions_effort() {
        let mut cfg = agent::Config::default();
        cfg.set_effort(agent::Provider::OpenAi, "medium");
        let mut app = App::new(
            Some("openai:gpt-test".parse().unwrap()),
            std::sync::Arc::new(cfg.clone()),
            std::sync::Arc::new(cfg),
            None,
            Vec::new(),
        );
        assert_eq!(status_thinking_level_label(&app), "medium", "the default");
        app.session_id = Some("s-1".to_string());
        app.session_setting_changed("s-1", "effort", "high");
        assert_eq!(status_thinking_level_label(&app), "high");
        app.session_setting_changed("s-2", "effort", "none");
        assert_eq!(status_thinking_level_label(&app), "high", "not ours");
        app.settings.model = Some("anthropic:claude-test".parse().unwrap());
        assert_eq!(
            status_thinking_level_label(&app),
            agent::config::DEFAULT_EFFORT,
            "another provider keeps its own level"
        );
        app.reset_session_settings();
        app.settings.model = Some("openai:gpt-test".parse().unwrap());
        assert_eq!(status_thinking_level_label(&app), "medium");
    }

    /// Labels without colons, facts apart with ` · `: `model gpt · effort
    /// high` wide, the values alone when compact.
    #[test]
    fn the_status_line_names_its_facts_without_colons() {
        let app = test_app(Some("openai:gpt".parse().unwrap()));
        let text = |line: Line<'static>| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>()
        };
        let effort = status_thinking_level_label(&app);
        let (_, wide) = status_content(&app, 120, false);
        assert!(
            text(wide).starts_with(&format!("model openai:gpt · effort {effort} · ")),
            "wide"
        );
        let (_, compact) = status_content(&app, 80, false);
        assert_eq!(text(compact), format!("openai:gpt · {effort} · 0%  "));
    }

    #[test]
    fn status_content_keeps_both_sides_visible_across_common_widths() {
        let app = test_app(Some(
            "openai:本地模型-with-a-very-long-name".parse().unwrap(),
        ));

        for width in [40, 80, 120] {
            let (left, right) = status_content(&app, width, false);
            let left_text = left
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>();
            let right_text = right
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect::<String>();
            assert!(
                left_text.contains("default"),
                "mode remains visible at {width}"
            );
            assert!(
                right_text.contains("0%"),
                "unknown context uses the readable zero fallback at {width}"
            );
            assert!(
                crate::ui_text::line_width(&left) + 1 + crate::ui_text::line_width(&right) <= width,
                "status columns do not overlap at {width}"
            );
        }
    }
}
