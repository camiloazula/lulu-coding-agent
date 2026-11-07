//! The status line (design spec §9.3): the permission mode's glyph and word,
//! the model, the effort and the profile on the left, the context meter on
//! the right. It is drawn on every frame, whatever else is open (§7).

use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};

use super::WidthTier;
use crate::app::App;
use crate::format::GUTTER;
use crate::glyph::Glyph;
use crate::theme::theme;

/// Width of the context meter, in cells.
const CTX_BAR_CELLS: usize = 10;

/// Between the status line's facts: spaced like key hints (§9.3).
const SEPARATOR: &str = crate::format::HINT_SEPARATOR;

/// The context meter: 10 `▰` cells, the used share filled in `accent` and
/// the rest in `line`, then the percentage. The filled cells and the
/// percentage turn `warn` once the context reaches the window plan's
/// proactive threshold (80% of the window, or the input budget when that is
/// lower: 75% at a 32k window), where Lulu starts shedding old tool output.
/// Until the model reports a window the meter is empty and reads `0%`.
fn context_usage_spans(app: &App) -> Vec<Span<'static>> {
    let frac = context_usage_fraction(app);
    let filled = ((frac * CTX_BAR_CELLS as f64).round() as usize).min(CTX_BAR_CELLS);
    let (fill, figure) = if context_near_full(app) {
        (theme().warn, theme().warn)
    } else {
        (theme().accent, theme().muted)
    };
    let cells = |n: usize| Glyph::Meter.as_str().repeat(n);
    vec![
        Span::styled(cells(filled), Style::default().fg(fill)),
        Span::styled(
            cells(CTX_BAR_CELLS - filled),
            Style::default().fg(theme().line),
        ),
        Span::raw("  "),
        Span::styled(
            format!("{:>3}", context_percentage(app)),
            Style::default().fg(figure),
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

/// Whether the context has reached the plan's proactive threshold. An
/// unknown window never warns.
fn context_near_full(app: &App) -> bool {
    let window = app.turn.context_window_tokens;
    window > 0 && app.turn.context_used_tokens >= app.window_plan(window).proactive
}

/// The used share in whole percent, rounded down so the figure never reads
/// as the warning threshold before the meter turns `warn`.
fn context_percentage(app: &App) -> String {
    format!("{}%", (context_usage_fraction(app) * 100.0).floor() as u32)
}

/// The reasoning the status line shows, in the words every frontend uses:
/// `Thinking: on · Effort: low`, `Thinking: off`, or `Effort: low` where the
/// engine has no independent switch; empty for a provider with no effort
/// levels.
pub(crate) fn status_reasoning_label(app: &App) -> String {
    app.reasoning_words()
}

/// What the model slot shows: the model's id, as the mockups show it (the
/// provider is in `/model`). No model configured is a real state (fresh
/// install, or the config's `model:` key removed) — say `not set` instead of
/// rendering an empty slot that looks like a glitch. `/model` fills it.
pub(crate) fn status_model_label(app: &App) -> String {
    app.settings.model.as_ref().map_or_else(
        || crate::format::Unset::NotSet.render(),
        |model| model.id.clone(),
    )
}

/// The model's short name for the narrowest status line (§7): the last
/// path component of its id, up to the first `-` or `:`
/// (`nemotron-3.5-lightning` is `nemotron`).
fn short_model_name(id: &str) -> &str {
    let name = id.rsplit('/').next().unwrap_or(id);
    name.split(['-', ':'])
        .find(|part| !part.is_empty())
        .unwrap_or(name)
}

pub(crate) fn render_status_bar(
    app: &App,
    frame: &mut crate::runtime::terminal::Frame,
    status_area: Rect,
) {
    let (left, right) = status_content(app, status_area.width as usize, armed_notice(app));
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

/// What a first press armed and the second would do, while it is live:
/// quit (`ctrl+c`) before clearing the input (`esc`).
fn armed_notice(app: &App) -> Option<&'static str> {
    let live = |armed: Option<std::time::Instant>| {
        armed.is_some_and(|t| t.elapsed() <= crate::app::DOUBLE_PRESS_WINDOW)
    };
    if live(app.turn.ctrl_c_armed_at) {
        Some("press ctrl+c again to exit")
    } else if live(app.composer.esc_armed_at) {
        Some("press esc again to clear")
    } else {
        None
    }
}

/// The two halves of the status line at `width`: the facts on the left, the
/// meter (ending two columns before the edge) on the right, at least one
/// cell apart. An `armed` second press takes the facts' place.
fn status_content(
    app: &App,
    width: usize,
    armed: Option<&'static str>,
) -> (Line<'static>, Line<'static>) {
    let mut meter = context_usage_spans(app);
    meter.push(Span::raw(GUTTER));
    let right = Line::from(meter);
    let left_budget = width.saturating_sub(crate::ui_text::line_width(&right) + 1);
    let left = if let Some(armed) = armed {
        Line::from(vec![
            Span::raw(GUTTER),
            Span::styled(
                armed,
                Style::default()
                    .fg(theme().accent)
                    .add_modifier(Modifier::BOLD),
            ),
        ])
    } else {
        facts_line(app, WidthTier::of(width), left_budget)
    };
    let left = crate::ui_text::fit_line_to_width(left, left_budget);
    let right_budget = width.saturating_sub(crate::ui_text::line_width(&left) + 1);
    (left, crate::ui_text::fit_line_to_width(right, right_budget))
}

/// `● mode  ·  model  ·  reasoning  ·  profile name`, as much as the
/// tier keeps: compact drops the profile, minimal keeps the mode and the
/// model's short name. The mode is the current session's, as the agent last
/// confirmed it (or the configured default before any change): its glyph
/// and word in its own token, in every tier. The model gives up cells first,
/// but never below the cells its short name takes: the reasoning is cut before
/// that, when `budget` is short.
fn facts_line(app: &App, tier: WidthTier, budget: usize) -> Line<'static> {
    let muted = Style::default().fg(theme().muted);
    let hint = Style::default().fg(theme().hint);
    let mut spans = vec![Span::raw(GUTTER)];
    spans.extend(Glyph::mode_spans(app.permission_mode()));

    let mut tail = Vec::new();
    if tier != WidthTier::Minimal {
        // Empty for a provider with no effort levels: the slot stays (the
        // cut below is of the reasoning) and draws nothing.
        tail.push(status_reasoning_label(app));
    }
    if tier == WidthTier::Full {
        tail.push(app.profile().title().to_string());
    }

    let (model, model_style) = match &app.settings.model {
        Some(model) if tier == WidthTier::Minimal => {
            (short_model_name(&model.id).to_string(), muted)
        }
        Some(_) => (status_model_label(app), muted),
        None => (status_model_label(app), hint),
    };
    let separator = crate::ui_text::display_width(SEPARATOR);
    let width_of = |tail: &[String]| {
        crate::ui_text::line_width(&Line::from(spans.clone()))
            + separator
            + tail
                .iter()
                .filter(|fact| !fact.is_empty())
                .map(|fact| separator + crate::ui_text::display_width(fact))
                .sum::<usize>()
    };
    let mut fixed = width_of(&tail);
    // The model's short name outlasts the words beside it: where even that
    // would not fit, the reasoning (the longest fact) is cut instead, so a
    // switch engine's `Thinking: on · Effort: low` never pushes the model
    // out of the compact tier.
    if let (Some(selected), Some(reasoning)) = (&app.settings.model, tail.first_mut()) {
        let floor = crate::ui_text::display_width(short_model_name(&selected.id))
            .min(crate::ui_text::display_width(&model));
        // What the line is over `budget` by once the model has its floor.
        let over = (fixed + floor).saturating_sub(budget);
        if over > 0 {
            let keep = crate::ui_text::display_width(reasoning).saturating_sub(over);
            *reasoning = crate::ui_text::truncate_to_width(reasoning, keep);
            fixed = width_of(&tail);
        }
    }
    let model = crate::ui_text::truncate_to_width(&model, budget.saturating_sub(fixed));

    for (fact, style) in
        std::iter::once((model, model_style)).chain(tail.into_iter().map(|f| (f, muted)))
    {
        if fact.is_empty() {
            continue;
        }
        spans.push(Span::styled(SEPARATOR, hint));
        spans.push(Span::styled(fact, style));
    }
    Line::from(spans)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app(model: Option<agent::ModelRef>) -> App {
        App::new(
            model,
            std::sync::Arc::new(crate::app::test_config()),
            std::sync::Arc::new(crate::app::test_config()),
            None,
            Vec::new(),
        )
    }

    fn text(line: &Line<'static>) -> String {
        line.spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>()
    }

    /// A provider with no effort levels (its protocol cannot be resolved)
    /// shows no `Effort: low`: the label is empty and the facts line leaves
    /// the segment out, with no doubled separator.
    #[test]
    fn a_provider_without_effort_levels_shows_no_effort() {
        let mut cfg = agent::Config::default();
        cfg.providers.insert(
            agent::ProviderName::new("Stray").unwrap(),
            agent::ProviderConfig::default(),
        );
        let app = App::new(
            Some("Stray:model-x".parse().unwrap()),
            std::sync::Arc::new(cfg.clone()),
            std::sync::Arc::new(cfg),
            None,
            Vec::new(),
        );
        assert_eq!(status_reasoning_label(&app), "");
        for tier in [WidthTier::Full, WidthTier::Compact] {
            let line = text(&facts_line(&app, tier, 80));
            assert!(!line.contains("effort"), "{tier:?}: {line}");
            assert!(
                !line.contains(&format!("{SEPARATOR}{SEPARATOR}")),
                "{tier:?}: {line}"
            );
            assert!(line.contains("model-x"), "{tier:?}: {line}");
        }
        // The profile is the fact cut last, not the empty reasoning slot: a
        // line over its budget keeps it.
        let line = text(&facts_line(&app, WidthTier::Full, 40));
        assert!(line.contains("Agents"), "{line}");
    }

    #[test]
    fn status_model_label_names_the_unset_state() {
        let app = test_app(None);
        assert_eq!(status_model_label(&app), "not set");
        assert_eq!(status_reasoning_label(&app), "Effort: not set");
        let app = test_app(Some("openai:gpt".parse().unwrap()));
        assert_eq!(status_model_label(&app), "gpt");
    }

    /// A limit learned from an out-of-memory refusal moves the meter's
    /// warning, as it moves the budget and the compaction: a conversation far
    /// below the window's threshold but past 80% of the limit (still under
    /// the limit itself) reads `warn`.
    #[test]
    fn a_learned_memory_limit_moves_the_meters_warning() {
        let model: agent::ModelRef = "openai:meter-memory".parse().unwrap();
        let mut app = test_app(Some(model.clone()));
        app.turn.context_window_tokens = 100_000;
        app.turn.context_used_tokens = 15_000;
        assert!(!context_near_full(&app), "far below the window's threshold");

        agent::providers::resolve_model(&model, &agent::Config::default())
            .memory_limit(Some(18_000));
        assert_eq!(app.window_plan(100_000).proactive, 14_400);
        assert!(context_near_full(&app), "past 80% of the learned limit");
        app.turn.context_used_tokens = 14_399;
        assert!(!context_near_full(&app), "just under 80% of the limit");
    }

    /// The gauge plans from the profile the agent's model reports (#328):
    /// with an engine named in config and nothing detected yet, and over the
    /// Messages API where `SGLang` records no thinking switch.
    #[test]
    fn the_gauge_reads_the_profile_the_agent_reads() {
        let mut cfg = agent::Config::default();
        cfg.providers.insert(
            agent::ProviderName::new("lab").unwrap(),
            agent::ProviderConfig {
                protocol: Some(agent::model::BackendProtocol::Anthropic),
                base_url: Some("http://gauge-profile.localhost".into()),
                engine: Some(agent::model::EngineChoice::Named(
                    agent::model::Engine::Sglang,
                )),
                effort_levels: Some(crate::app::test_effort_levels()),
                ..Default::default()
            },
        );
        let model: agent::ModelRef = "lab:m".parse().unwrap();
        let mut app = test_app(Some(model.clone()));
        app.settings.config = std::sync::Arc::new(cfg.clone());

        let live = agent::providers::resolve_model(&model, &cfg);
        assert_eq!(app.engine_profile(), live.engine_profile());
        assert_ne!(app.engine_profile(), agent::model::EngineProfile::UNKNOWN);
        assert!(!app.engine_profile().thinking.has_off_switch());
        assert_eq!(
            app.window_plan(0),
            agent::capabilities_core::budget::effective_plan(live.as_ref())
        );
    }

    #[test]
    fn the_short_model_name_is_the_ids_first_word() {
        assert_eq!(short_model_name("nemotron-3.5-lightning"), "nemotron");
        assert_eq!(short_model_name("mlx-community/Qwen3-30B"), "Qwen3");
        assert_eq!(short_model_name("llama3:8b"), "llama3");
        assert_eq!(short_model_name("o3"), "o3");
        assert_eq!(short_model_name("-odd"), "odd");
    }

    #[test]
    fn context_meter_is_a_fixed_width_bar_with_percentage() {
        let mut app = test_app(Some("openai:gpt".parse().unwrap()));
        app.turn.context_used_tokens = 42;
        app.turn.context_window_tokens = 100;
        let spans = context_usage_spans(&app);
        // filled bar + empty track + gap + percentage.
        assert_eq!(spans.len(), 4);
        let filled = spans[0].content.chars().count();
        let empty = spans[1].content.chars().count();
        assert_eq!(filled + empty, CTX_BAR_CELLS, "the bar is always 10 cells");
        assert_eq!(filled, 4, "42% of 10 cells rounds to 4 filled");
        assert!(spans[0].content.chars().all(|c| c == '▰'));
        assert!(spans[1].content.chars().all(|c| c == '▰'));
        assert_eq!(spans[2].content, "  ");
        assert_eq!(spans[3].content, "42%");
        app.turn.context_used_tokens = 47;
        assert_eq!(
            context_usage_spans(&app)[0].content.chars().count(),
            5,
            "47% rounds to 5 cells, as the mockups draw it"
        );
    }

    /// The used share in `accent`, the rest in `line`; at 80% the filled
    /// cells and the figure turn `warn`, in dark and light.
    #[test]
    fn context_meter_is_accent_and_turns_warn_at_80_percent() {
        use crate::theme::{with_theme, Depth, Mode as ThemeMode, Theme};
        use agent::config::DiffPalette;
        let mut app = test_app(Some("openai:gpt".parse().unwrap()));
        // A realistic window: a tiny one holds back a quarter for the reply,
        // which moves the proactive threshold below 80%.
        app.turn.context_window_tokens = 100_000;
        for theme in [
            Theme::default(),
            Theme::new(ThemeMode::Light, Depth::TrueColor, DiffPalette::Standard),
        ] {
            with_theme(theme, || {
                app.turn.context_used_tokens = 79_999;
                let below = context_usage_spans(&app);
                assert_eq!(below[0].style.fg, Some(theme.accent));
                assert_eq!(below[1].style.fg, Some(theme.line));
                assert_eq!(below[3].style.fg, Some(theme.muted));
                assert_eq!(below[3].content, "79%", "rounded down");
                app.turn.context_used_tokens = 80_000;
                let at = context_usage_spans(&app);
                assert_eq!(at[0].style.fg, Some(theme.warn));
                assert_eq!(at[1].style.fg, Some(theme.line));
                assert_eq!(at[3].style.fg, Some(theme.warn));
                assert_eq!(at[3].content, "80%");
                app.turn.context_used_tokens = 100_000;
                let full = context_usage_spans(&app);
                assert_eq!(full[0].content.chars().count(), CTX_BAR_CELLS);
                assert_eq!(full[0].style.fg, Some(theme.warn));
                assert_eq!(full[3].content, "100%");
            });
        }
    }

    #[test]
    fn context_meter_defaults_an_unknown_window_to_zero() {
        let mut app = test_app(Some("openai:gpt".parse().unwrap()));
        app.turn.context_used_tokens = 5_000;
        let spans = context_usage_spans(&app);
        assert_eq!(spans[0].content.chars().count(), 0, "no cells filled");
        assert_eq!(spans[1].content.chars().count(), CTX_BAR_CELLS);
        assert_eq!(spans[3].content, " 0%", "padded like two digits");
        assert_eq!(spans[3].style.fg, Some(theme().muted), "never warns");
    }

    /// A first `esc` on an idle input with text says what the second does;
    /// an armed quit says its own first, and a stale press says nothing.
    #[test]
    fn an_armed_second_press_takes_the_facts_place() {
        let mut app = test_app(Some("openai:gpt".parse().unwrap()));
        assert_eq!(armed_notice(&app), None);
        app.composer.esc_armed_at = Some(std::time::Instant::now());
        assert_eq!(armed_notice(&app), Some("press esc again to clear"));
        let (left, _) = status_content(&app, 120, armed_notice(&app));
        assert_eq!(left.spans[1].content, "press esc again to clear");
        app.turn.ctrl_c_armed_at = Some(std::time::Instant::now());
        assert_eq!(armed_notice(&app), Some("press ctrl+c again to exit"));
        app.turn.ctrl_c_armed_at = None;
        app.composer.esc_armed_at = std::time::Instant::now()
            .checked_sub(crate::app::DOUBLE_PRESS_WINDOW + std::time::Duration::from_millis(1));
        assert_eq!(armed_notice(&app), None);
    }

    /// The mode word the status line shows.
    fn shown_mode(app: &App) -> String {
        let (left, _) = status_content(app, 120, None);
        left.spans[2].content.trim().to_string()
    }

    /// The mode shown is the current session's, from the agent's
    /// `SessionSettingChanged`: no process static, so no lock.
    #[test]
    fn status_permission_label_reads_live_capability_state() {
        let mut app = test_app(None);
        assert_eq!(shown_mode(&app), "Auto");
        app.session_id = Some("s-1".to_string());
        app.session_setting_changed("s-1", "mode", "bypass");
        assert_eq!(shown_mode(&app), "Bypass");
        app.session_setting_changed("s-2", "mode", "auto");
        assert_eq!(
            shown_mode(&app),
            "Bypass",
            "another session's change is not shown"
        );
        app.reset_session_settings();
        assert_eq!(shown_mode(&app), "Auto");
    }

    /// The effort shown is the current session's for the selected provider,
    /// from the agent's `SessionSettingChanged`, else the configured
    /// default: no process static, so no lock.
    #[test]
    fn status_thinking_label_reads_the_sessions_effort() {
        let mut cfg = crate::app::test_config();
        cfg.set_effort(&agent::ProviderName::openai(), "medium");
        let mut app = App::new(
            Some("openai:gpt-test".parse().unwrap()),
            std::sync::Arc::new(cfg.clone()),
            std::sync::Arc::new(cfg),
            None,
            Vec::new(),
        );
        assert_eq!(
            status_reasoning_label(&app),
            "Effort: medium",
            "the default"
        );
        app.session_id = Some("s-1".to_string());
        app.session_setting_changed("s-1", "effort", "high");
        assert_eq!(status_reasoning_label(&app), "Effort: high");
        app.session_setting_changed("s-2", "effort", "none");
        assert_eq!(status_reasoning_label(&app), "Effort: high", "not ours");
        app.settings.model = Some("anthropic:claude-test".parse().unwrap());
        assert_eq!(
            status_reasoning_label(&app),
            format!("Effort: {}", agent::config::DEFAULT_EFFORT),
            "another provider keeps its own level"
        );
        app.reset_session_settings();
        app.settings.model = Some("openai:gpt-test".parse().unwrap());
        assert_eq!(status_reasoning_label(&app), "Effort: medium");
    }

    /// An app on an llama.cpp provider (an independent thinking switch recorded).
    fn switch_app(model: &str) -> App {
        let mut cfg = agent::Config::default();
        cfg.providers.insert(
            agent::ProviderName::openai(),
            agent::ProviderConfig {
                engine: Some(agent::model::EngineChoice::Named(
                    agent::model::Engine::LlamaCpp,
                )),
                effort_levels: Some(crate::app::test_effort_levels()),
                ..Default::default()
            },
        );
        App::new(
            Some(model.parse().unwrap()),
            std::sync::Arc::new(cfg.clone()),
            std::sync::Arc::new(cfg),
            None,
            Vec::new(),
        )
    }

    /// On an engine with a thinking switch the reasoning words are longer
    /// (`Thinking: on · Effort: low`): the model keeps at least as many cells as
    /// its short name has, at every tier, the words are cut before it, and the
    /// full line keeps all.
    #[test]
    fn a_switch_engines_longer_words_never_push_the_model_out() {
        let mut app = switch_app("openai:nemotron-3.5-lightning");
        let left = |app: &App, width| text(&status_content(app, width, None).0);
        assert_eq!(
            left(&app, 120),
            "  ◆ Auto  ·  nemotron-3.5-lightning  ·  Thinking: on · Effort: low  ·  Agents"
        );
        for width in [60, 70, 99] {
            let line = left(&app, width);
            assert!(line.contains("nemotro"), "{width}: {line}");
            assert!(line.contains("Thinking:"), "{width}: {line}");
            assert!(
                crate::ui_text::display_width(&line) <= width,
                "{width}: {line}"
            );
        }
        // Thinking off shows that alone.
        app.session_id = Some("s-1".to_string());
        app.session_setting_changed("s-1", "thinking", "off");
        assert_eq!(
            left(&app, 120),
            "  ◆ Auto  ·  nemotron-3.5-lightning  ·  Thinking: off  ·  Agents"
        );
        // The longest level cannot push the model out either.
        app.session_setting_changed("s-1", "thinking", "on");
        app.session_setting_changed("s-1", "effort", "xhigh");
        assert!(left(&app, 60).contains("nemotro"), "{}", left(&app, 60));
    }

    /// Labels without colons, facts apart with `  ·  `; each tier keeps
    /// what §7 says: full at 100 columns and up, compact drops the profile,
    /// minimal keeps the mode and the model's short name.
    #[test]
    fn each_width_tier_keeps_its_facts() {
        let app = test_app(Some("openai:gpt-5-codex".parse().unwrap()));
        let effort = status_reasoning_label(&app);
        let left = |width| text(&status_content(&app, width, None).0);
        assert_eq!(
            left(100),
            format!("  ◆ Auto  ·  gpt-5-codex  ·  {effort}  ·  Agents")
        );
        assert_eq!(left(99), format!("  ◆ Auto  ·  gpt-5-codex  ·  {effort}"));
        // The words are longer than `effort low` was: short of room the
        // model's name gives way first.
        assert_eq!(left(60), format!("  ◆ Auto  ·  gpt-5-codex  ·  {effort}"));
        assert_eq!(left(59), "  ◆ Auto  ·  gpt");
        for width in [120, 80, 50] {
            assert_eq!(
                text(&status_content(&app, width, None).1),
                "▰▰▰▰▰▰▰▰▰▰   0%  ",
                "the meter at {width}"
            );
        }
    }

    /// Each mode is its own glyph and its word, both in its own token:
    /// `● Manual` in `mode_manual`, `◆ Auto` in `mode_auto`, `▲ Bypass`
    /// in `mode_bypass`, in every width tier.
    #[test]
    fn the_mode_glyph_and_word_take_the_modes_token() {
        let mut app = test_app(Some("openai:gpt".parse().unwrap()));
        app.session_id = Some("s-1".to_string());
        for (mode, glyph, token) in [
            ("manual", "●", theme().mode_manual),
            ("auto", "◆", theme().mode_auto),
            ("bypass", "▲", theme().mode_bypass),
        ] {
            app.session_setting_changed("s-1", "mode", mode);
            for width in [120, 80, 50] {
                let (left, _) = status_content(&app, width, None);
                assert_eq!(left.spans[1].content, glyph, "{mode} at {width}");
                assert_eq!(left.spans[1].style.fg, Some(token), "{mode} at {width}");
                assert_eq!(
                    left.spans[2].content,
                    format!(
                        " {}",
                        capability_permission::Mode::parse(mode).unwrap().title()
                    )
                );
                assert_eq!(left.spans[2].style.fg, Some(token), "{mode} at {width}");
            }
        }
    }

    #[test]
    fn status_content_keeps_both_sides_visible_across_common_widths() {
        let app = test_app(Some(
            "openai:本地模型-with-a-very-long-name".parse().unwrap(),
        ));

        for width in [40, 50, 80, 120] {
            let (left, right) = status_content(&app, width, None);
            let left_text = text(&left);
            let right_text = text(&right);
            assert!(
                left_text.contains("Auto"),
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
