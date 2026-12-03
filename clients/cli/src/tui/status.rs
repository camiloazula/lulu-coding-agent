//! The status row (design spec §9.3): the last row inside the input box,
//! under the rule. The facts stand on the left, in the column of the input's
//! text: the permission mode's glyph and word, the provider and the model,
//! the reasoning behind `✻` and the profile behind `♙`. On the right ends the
//! one hint the keymap offers (`Keymap::slot`) and the context meter, one
//! ring and its figure. The row is drawn on every frame, whatever else is
//! open (§7), and the detail view draws it bare, in the same columns.

use ratatui::{
    layout::Rect,
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};

use super::input::BOX_SIDE;
use super::WidthTier;
use crate::app::App;
use crate::glyph::Glyph;
use crate::keymap::{Armed, Slot};
use crate::theme::theme;

/// Between the facts: three spaces, as the app's tray draws them apart.
const FACT_GAP: &str = "   ";

/// Between the hint slot and the meter.
const SLOT_GAP: &str = "  ";

/// The rule between the provider and the model, with its spaces.
const PROVIDER_RULE: &str = "│";

/// The context meter: a ring that fills with the used share, then the
/// figure. Both turn `warn` once the context reaches the window plan's
/// proactive threshold (80% of the window, or the input budget when that is
/// lower: 75% at a 32k window), where Lulu starts shedding old tool output.
/// Until the model reports a window the ring is empty and the figure `0%`.
fn context_usage_spans(app: &App) -> Vec<Span<'static>> {
    let percent = context_percent(app);
    let (ring, figure) = if context_near_full(app) {
        (theme().warn, theme().warn)
    } else {
        (theme().accent, theme().muted)
    };
    vec![
        Span::styled(Glyph::meter(percent).as_str(), Style::default().fg(ring)),
        Span::raw(" "),
        Span::styled(format!("{percent}%"), Style::default().fg(figure)),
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
fn context_percent(app: &App) -> u32 {
    (context_usage_fraction(app) * 100.0).floor() as u32
}

/// Draw the status row in `status_area`: the content column, two cells in
/// from each side, as the input's text and the hint row sit. `hint_row` is
/// whether the hint row is drawn under the box this frame (§9.2).
pub(crate) fn render_status_bar(
    app: &App,
    frame: &mut crate::runtime::terminal::Frame,
    status_area: Rect,
    hint_row: bool,
) {
    let inner = Rect::new(
        status_area.x + BOX_SIDE,
        status_area.y,
        status_area.width.saturating_sub(2 * BOX_SIDE),
        1,
    );
    let (left, right) = status_content(app, status_area.width as usize, hint_row);
    let right_width = (crate::ui_text::line_width(&right) as u16).min(inner.width);
    let left_width = (crate::ui_text::line_width(&left) as u16).min(inner.width - right_width);
    frame.render_widget(
        Paragraph::new(left),
        Rect::new(inner.x, inner.y, left_width, 1),
    );
    frame.render_widget(
        Paragraph::new(right),
        Rect::new(inner.right() - right_width, inner.y, right_width, 1),
    );
}

/// What a first press armed and the second would do, while it is live:
/// quit (`ctrl+c`) before clearing the input (`esc`).
fn armed_notice(app: &App) -> Option<Armed> {
    let live = |armed: Option<std::time::Instant>| {
        armed.is_some_and(|t| t.elapsed() <= crate::app::DOUBLE_PRESS_WINDOW)
    };
    if live(app.turn.ctrl_c_armed_at) {
        Some(Armed::Quit)
    } else if live(app.composer.esc_armed_at) {
        Some(Armed::Clear)
    } else {
        None
    }
}

/// What the row keeps as it narrows (§7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Kept {
    /// The hint slot.
    slot: bool,
    profile: bool,
    provider: bool,
    reasoning: bool,
    /// The model by its short name instead of its id.
    short_model: bool,
}

impl Kept {
    /// Each way the row can be, from the most it keeps to the least: the
    /// slot goes first, then the profile, the provider, the reasoning, and
    /// the model gives way to its short name (§7). The tier starts the walk
    /// where it says: compact has no profile, minimal only the mode, the
    /// short name and the meter. An `armed` second press is never given up.
    fn steps(tier: WidthTier, armed: bool) -> Vec<Self> {
        let all = Self {
            slot: true,
            profile: true,
            provider: true,
            reasoning: true,
            short_model: false,
        };
        let first = match tier {
            WidthTier::Full => all,
            WidthTier::Compact => Self {
                profile: false,
                ..all
            },
            WidthTier::Minimal => Self {
                slot: armed,
                profile: false,
                provider: false,
                reasoning: false,
                short_model: true,
            },
        };
        let narrowings: [fn(&mut Self); 5] = [
            |kept| kept.slot = false,
            |kept| kept.profile = false,
            |kept| kept.provider = false,
            |kept| kept.reasoning = false,
            |kept| kept.short_model = true,
        ];
        let mut steps = vec![first];
        for narrow in narrowings {
            let mut next = steps[steps.len() - 1];
            let slot = next.slot;
            narrow(&mut next);
            if armed {
                next.slot = slot;
            }
            if next != steps[steps.len() - 1] {
                steps.push(next);
            }
        }
        steps
    }
}

/// The fewest cells an armed press's words keep when they are cut: fewer
/// would say nothing, so they are dropped instead.
const MIN_ARMED_CELLS: usize = 10;

/// The fewest cells the meter keeps (`○ 0%`): in less room it is dropped
/// rather than drawn as a ring and an ellipsis.
const MIN_METER_CELLS: usize = 4;

/// The two halves of the status row for a terminal `width` cells wide: the
/// facts on the left and, on the right, the hint slot and the meter. Both fit
/// the content column (`width` less the input box's side on each side).
/// `hint_row` is whether the hint row is drawn under the box this frame: the
/// slot leaves out the keys it draws.
///
/// The facts give up in the order of [`Kept::steps`]; while one of those fits
/// whole, the halves are at least [`FACT_GAP`] apart. When none does, the row
/// is cut, and what it guarantees is:
/// - the mode's glyph and word are shown whole and never followed by an
///   ellipsis: the facts are cut only where there is room for the mode, the
///   gap and one more cell, and otherwise the mode stands alone;
/// - the meter is whole where the mode and one cell of gap leave it room, cut
///   below that, and dropped under [`MIN_METER_CELLS`] rather than drawn as
///   a ring and an ellipsis; an armed press's words come before it, cut to
///   what is left after the mode and a full [`FACT_GAP`] (dropped under
///   [`MIN_ARMED_CELLS`]);
/// - the halves are [`FACT_GAP`] apart where the width allows it (always where
///   the right half holds words) and one cell apart where it does not, so
///   they never touch;
/// - a provider that does not work keeps its `!`, after the cut model and
///   never straight after the mode: where no model fits, there is no mark.
fn status_content(app: &App, width: usize, hint_row: bool) -> (Line<'static>, Line<'static>) {
    let inner = width.saturating_sub(2 * usize::from(BOX_SIDE));
    let armed = armed_notice(app);
    let keymap = crate::events::keys::keymap(app);
    // A hint row drawn under the box has its keys: the slot offers none of
    // them. One the layout gave no row (a short screen) draws nothing.
    let on_hint_row = if hint_row && keymap.context() == crate::keymap::Context::Input {
        keymap.hint_bindings(inner)
    } else {
        Vec::new()
    };
    let slot = keymap.slot(armed, app.turn.is_streaming, &on_hint_row);
    let meter = context_usage_spans(app);
    let right_of = |kept: Kept| {
        let mut spans = Vec::new();
        if let Some(slot) = slot.filter(|_| kept.slot) {
            spans.extend(slot.spans());
            spans.push(Span::raw(SLOT_GAP));
        }
        spans.extend(meter.clone());
        Line::from(spans)
    };
    let steps = Kept::steps(WidthTier::of(width), matches!(slot, Some(Slot::Armed(_))));
    let gap = crate::ui_text::display_width(FACT_GAP);
    for kept in &steps {
        let (left, right) = (facts_line(app, *kept), right_of(*kept));
        if crate::ui_text::line_width(&left) + gap + crate::ui_text::line_width(&right) <= inner {
            return (left, right);
        }
    }

    // Nothing fits whole. The right side first: the meter, with the armed
    // press's words before it while they keep a meaningful part.
    let kept = steps[steps.len() - 1];
    let mode = Glyph::mode_spans(app.permission_mode());
    let mode_width = mode
        .iter()
        .map(|span| crate::ui_text::display_width(&span.content))
        .sum::<usize>();
    // The meter needs a cell of gap at least and 4 cells of its own; the
    // armed words, a full gap from the mode.
    let meter_room = inner.saturating_sub(mode_width + 1);
    let right = if meter_room < MIN_METER_CELLS {
        Line::default()
    } else {
        let mut spans = Vec::new();
        if let Some(slot) = slot.filter(|_| kept.slot) {
            let words_room = inner.saturating_sub(mode_width + gap).saturating_sub(
                crate::ui_text::line_width(&Line::from(meter.clone()))
                    + crate::ui_text::display_width(SLOT_GAP),
            );
            if words_room >= MIN_ARMED_CELLS {
                spans.extend(
                    crate::ui_text::fit_line_to_width(Line::from(slot.spans()), words_room).spans,
                );
                spans.push(Span::raw(SLOT_GAP));
            }
        }
        spans.extend(meter.clone());
        crate::ui_text::fit_line_to_width(Line::from(spans), meter_room)
    };
    let right_width = crate::ui_text::line_width(&right);
    let between = if right_width == 0 {
        0
    } else {
        gap.min(inner.saturating_sub(mode_width + right_width))
            .max(1)
    };
    let room = inner.saturating_sub(right_width + between);
    (fit_facts(app, kept, room, &mode), right)
}

/// The facts of `kept` cut to `room` cells. The mode is whole and never
/// followed by an ellipsis: with no room for it, the gap, one more cell and
/// a provider's `!` when one is owed, it stands alone, and with no mark (a
/// `!` straight after the mode would read as the mode being faulty).
/// Otherwise the rest is cut with an ellipsis, and the `!` of a provider that
/// does not work, which the width gave up, is added after the model.
fn fit_facts(app: &App, kept: Kept, room: usize, mode: &[Span<'static>; 2]) -> Line<'static> {
    let mode_width = mode
        .iter()
        .map(|span| crate::ui_text::display_width(&span.content))
        .sum::<usize>();
    let mark = faulty_mark(app, kept);
    let mark_width = mark
        .iter()
        .map(|span| crate::ui_text::display_width(&span.content))
        .sum::<usize>();
    let gap = crate::ui_text::display_width(FACT_GAP);
    if room < mode_width + gap + 1 + mark_width {
        return Line::from(mode.to_vec());
    }
    let mut line = crate::ui_text::fit_line_to_width(
        Line::from(facts_spans(app, kept, false)),
        room - mark_width,
    );
    line.spans.extend(mark);
    line
}

/// ` !` in `err` after the model, when the selected provider does not work
/// and the row has given its name up for width; empty otherwise (a provider
/// that is shown carries its own `!`).
fn faulty_mark(app: &App, kept: Kept) -> Vec<Span<'static>> {
    let faulty = app.settings.model.is_some() && app.provider_problem().is_some();
    if faulty && !kept.provider {
        vec![Span::styled(
            format!(" {}", Glyph::Faulty),
            Style::default().fg(theme().err),
        )]
    } else {
        Vec::new()
    }
}

/// `ϟ Auto   provider │ model   ✻ Low   ♙ Agents`, as much as `kept` has:
/// the mode's glyph and word in its own token always, a provider that does
/// not work in `err` followed by `!` (after the model when the provider is
/// given up), a model that is not set as `not set` in `hint` (and no
/// provider), the reasoning as the SDK words it briefly (nothing for a
/// provider that has none), the profile's title.
fn facts_line(app: &App, kept: Kept) -> Line<'static> {
    Line::from(facts_spans(app, kept, true))
}

/// [`facts_line`]'s spans, with or without the `!` after the model that
/// [`faulty_mark`] draws.
fn facts_spans(app: &App, kept: Kept, with_mark: bool) -> Vec<Span<'static>> {
    let muted = Style::default().fg(theme().muted);
    let hint = Style::default().fg(theme().hint);
    let err = Style::default().fg(theme().err);
    let mut spans = Glyph::mode_spans(app.permission_mode()).to_vec();

    spans.push(Span::raw(FACT_GAP));
    match &app.settings.model {
        Some(model) => {
            let faulty = app.provider_problem().is_some();
            if kept.provider {
                if faulty {
                    spans.push(Span::styled(model.provider.as_str().to_string(), err));
                    spans.push(Span::styled(format!(" {}", Glyph::Faulty), err));
                } else {
                    spans.push(Span::styled(model.provider.as_str().to_string(), muted));
                }
                spans.push(Span::raw(" "));
                spans.push(Span::styled(
                    PROVIDER_RULE,
                    Style::default().fg(theme().line),
                ));
                spans.push(Span::raw(" "));
            }
            let id = if kept.short_model {
                agent::present::short_model_name(&model.id)
            } else {
                &model.id
            };
            spans.push(Span::styled(id.to_string(), muted));
            // The provider is given up for width: its mark is not.
            if with_mark {
                spans.extend(faulty_mark(app, kept));
            }
        }
        None => spans.push(Span::styled(crate::format::Unset::NotSet.render(), hint)),
    }

    let reasoning = app.reasoning_brief();
    if kept.reasoning && !reasoning.is_empty() {
        spans.push(Span::raw(FACT_GAP));
        spans.push(Glyph::Reasoning.span());
        spans.push(Span::styled(reasoning, muted));
    }
    if kept.profile {
        spans.push(Span::raw(FACT_GAP));
        spans.push(Glyph::Profile.span());
        spans.push(Span::styled(app.profile().title().to_string(), muted));
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keymap::Action;

    /// The status row as the layout draws it: a new session's hint row has its
    /// row.
    fn status_content(app: &App, width: usize) -> (Line<'static>, Line<'static>) {
        super::status_content(app, width, app.hint_row_wanted())
    }

    /// A config whose `openai` and `anthropic` providers send to a local
    /// address, so neither needs a key and none is marked faulty.
    fn working_config() -> agent::Config {
        let mut cfg = crate::app::test_config();
        for provider in [
            agent::ProviderName::openai(),
            agent::ProviderName::anthropic(),
        ] {
            cfg.providers.entry(provider).or_default().base_url =
                Some("http://status.localhost".into());
        }
        cfg
    }

    fn app_with(cfg: agent::Config, model: Option<&str>) -> App {
        App::new(
            model.map(|model| model.parse().unwrap()),
            std::sync::Arc::new(cfg.clone()),
            std::sync::Arc::new(cfg),
            None,
            Vec::new(),
        )
    }

    /// A session in use: something was typed, so there is no hint row.
    fn test_app(model: Option<agent::ModelRef>) -> App {
        let mut app = new_session(model);
        app.spend_hint_row();
        app
    }

    /// A new session: nothing typed or sent, so the hint row is under the
    /// input.
    fn new_session(model: Option<agent::ModelRef>) -> App {
        App::new(
            model,
            std::sync::Arc::new(working_config()),
            std::sync::Arc::new(working_config()),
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

    /// The row's left half at `width`.
    fn left(app: &App, width: usize) -> String {
        text(&status_content(app, width).0)
    }

    /// The row's right half at `width`.
    fn right(app: &App, width: usize) -> String {
        text(&status_content(app, width).1)
    }

    /// A provider with no effort levels (its protocol cannot be resolved)
    /// has no reasoning to show: the brief is empty, the row leaves the fact
    /// out whole, with no lone `✻`, and the facts around it keep one gap.
    #[test]
    fn a_provider_without_effort_levels_shows_no_reasoning() {
        let mut cfg = agent::Config::default();
        cfg.providers.insert(
            agent::ProviderName::new("Stray").unwrap(),
            agent::ProviderConfig::default(),
        );
        let app = app_with(cfg, Some("Stray:model-x"));
        assert_eq!(app.reasoning_brief(), "");
        for width in [120, 100] {
            let line = left(&app, width);
            assert!(!line.contains(Glyph::Reasoning.as_str()), "{width}: {line}");
            assert!(!line.contains("    "), "{width}: {line}");
            assert!(line.contains("model-x"), "{width}: {line}");
            assert!(line.contains("Agents"), "{width}: {line}");
        }
    }

    #[test]
    fn a_model_that_is_not_set_is_named_and_has_no_provider() {
        let app = app_with(working_config(), None);
        assert_eq!(
            left(&app, 120),
            "ϟ Auto   not set   ✻ Not set   ♙ Agents",
            "no provider, no model, nothing to reason with"
        );
        let line = status_content(&app, 120).0;
        let model = line
            .spans
            .iter()
            .find(|span| span.content == "not set")
            .unwrap();
        assert_eq!(model.style.fg, Some(theme().hint));
        assert!(!text(&line).contains(PROVIDER_RULE));
    }

    /// The facts, in order: the mode, the provider and the model apart by a
    /// rule, the reasoning behind `✻`, the profile behind `♙`; three spaces
    /// between facts, no `·`.
    #[test]
    fn the_facts_read_mode_provider_model_reasoning_profile() {
        let app = test_app(Some("openai:gpt-5-codex".parse().unwrap()));
        let effort = app.reasoning_brief();
        assert_eq!(effort, "Low");
        assert_eq!(
            left(&app, 120),
            format!("ϟ Auto   openai │ gpt-5-codex   ✻ {effort}   ♙ Agents")
        );
        let line = status_content(&app, 120).0;
        let styled = |content: &str| {
            line.spans
                .iter()
                .find(|span| span.content == content)
                .unwrap_or_else(|| panic!("{content}"))
                .style
                .fg
        };
        assert_eq!(styled("openai"), Some(theme().muted));
        assert_eq!(styled("│"), Some(theme().line));
        assert_eq!(styled("gpt-5-codex"), Some(theme().muted));
        assert_eq!(styled("✻ "), Some(theme().hint));
        assert_eq!(styled(&effort), Some(theme().muted));
        assert_eq!(styled("♙ "), Some(theme().hint));
        assert_eq!(styled("Agents"), Some(theme().muted));
    }

    /// The reasoning is the SDK's brief words, never the long ones: `Low`
    /// from an effort, `On` and `Off` where the engine has a thinking switch.
    #[test]
    fn the_reasoning_is_the_sdks_brief() {
        let mut cfg = working_config();
        cfg.set_effort(&agent::ProviderName::openai(), "low");
        let mut app = app_with(cfg, Some("openai:gpt-test"));
        assert_eq!(app.reasoning_brief(), "Low");
        assert!(left(&app, 120).contains("✻ Low"), "{}", left(&app, 120));
        assert!(!left(&app, 120).contains("Effort"), "{}", left(&app, 120));
        app.session_id = Some("s-1".to_string());
        app.session_setting_changed("s-1", "effort", "high");
        assert!(left(&app, 120).contains("✻ High"), "{}", left(&app, 120));

        let mut switch = working_config();
        switch.providers.insert(
            agent::ProviderName::openai(),
            agent::ProviderConfig {
                engine: Some(agent::model::EngineChoice::Named(
                    agent::model::Engine::LlamaCpp,
                )),
                effort_levels: Some(crate::app::test_effort_levels()),
                base_url: Some("http://status.localhost".into()),
                ..Default::default()
            },
        );
        let mut app = app_with(switch, Some("openai:nemotron-3.5-lightning"));
        assert_eq!(app.reasoning_words(), "Thinking: on · Effort: low");
        assert!(left(&app, 120).contains("✻ Low"), "{}", left(&app, 120));
        app.session_id = Some("s-1".to_string());
        app.session_setting_changed("s-1", "thinking", "off");
        assert!(left(&app, 120).contains("✻ Off"), "{}", left(&app, 120));
    }

    /// A provider the SDK says does not work (here: no key to send) is drawn
    /// in `err` followed by `!`; one that works is plain.
    #[test]
    fn a_provider_that_does_not_work_is_marked() {
        let mut cfg = crate::app::test_config();
        cfg.providers
            .entry(agent::ProviderName::openai())
            .or_default()
            .base_url = None;
        // Neither a key from the config nor one from the environment.
        cfg.providers
            .entry(agent::ProviderName::openai())
            .or_default()
            .api_key_env = Some("LULU_STATUS_TEST_NO_SUCH_KEY".into());
        let app = app_with(cfg, Some("openai:gpt-test"));
        assert!(app.provider_problem().is_some());
        let line = status_content(&app, 120).0;
        assert!(
            text(&line).contains("openai ! │ gpt-test"),
            "{}",
            text(&line)
        );
        let name = line.spans.iter().find(|s| s.content == "openai").unwrap();
        assert_eq!(name.style.fg, Some(theme().err));
        let mark = line.spans.iter().find(|s| s.content == " !").unwrap();
        assert_eq!(mark.style.fg, Some(theme().err));

        let app = test_app(Some("openai:gpt-test".parse().unwrap()));
        assert!(app.provider_problem().is_none());
        assert!(!left(&app, 120).contains('!'), "{}", left(&app, 120));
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

        agent::providers::resolve_model(&model, &working_config()).memory_limit(Some(18_000));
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

    /// The meter is one ring and its figure: empty at 0%, a quarter up to
    /// 37%, a half to 62%, three quarters to 87%, full from 88%; the figure
    /// is the used share rounded down.
    #[test]
    fn the_meter_is_a_ring_and_a_figure() {
        let mut app = test_app(Some("openai:gpt".parse().unwrap()));
        app.turn.context_window_tokens = 1_000;
        for (used, ring, figure) in [
            (0, "○", "0%"),
            (4, "○", "0%"),
            (10, "◔", "1%"),
            (370, "◔", "37%"),
            (380, "◑", "38%"),
            (620, "◑", "62%"),
            (630, "◕", "63%"),
            (870, "◕", "87%"),
            (880, "●", "88%"),
            (1_000, "●", "100%"),
        ] {
            app.turn.context_used_tokens = used;
            let spans = context_usage_spans(&app);
            assert_eq!(spans.len(), 3, "{used}");
            assert_eq!(spans[0].content, ring, "{used}");
            assert_eq!(spans[1].content, " ", "{used}");
            assert_eq!(spans[2].content, figure, "{used}");
            assert_eq!(
                right(&app, 120),
                format!("? keys  {ring} {figure}"),
                "{used}"
            );
        }
    }

    /// The ring is in `accent` and the figure in `muted`; at the plan's
    /// threshold, 80% of the window, both turn `warn`, in dark and light.
    #[test]
    fn the_meter_is_accent_and_turns_warn_at_80_percent() {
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
                assert_eq!(below[2].style.fg, Some(theme.muted));
                assert_eq!(below[2].content, "79%", "rounded down");
                assert_eq!(below[0].content, "◕");
                app.turn.context_used_tokens = 80_000;
                let at = context_usage_spans(&app);
                assert_eq!(at[0].style.fg, Some(theme.warn));
                assert_eq!(at[2].style.fg, Some(theme.warn));
                assert_eq!(at[2].content, "80%");
                app.turn.context_used_tokens = 100_000;
                let full = context_usage_spans(&app);
                assert_eq!(full[0].content, "●");
                assert_eq!(full[0].style.fg, Some(theme.warn));
                assert_eq!(full[2].content, "100%");
            });
        }
    }

    #[test]
    fn the_meter_defaults_an_unknown_window_to_zero() {
        let mut app = test_app(Some("openai:gpt".parse().unwrap()));
        app.turn.context_used_tokens = 5_000;
        let spans = context_usage_spans(&app);
        assert_eq!(spans[0].content, "○", "an empty ring");
        assert_eq!(spans[2].content, "0%");
        assert_eq!(spans[2].style.fg, Some(theme().muted), "never warns");
    }

    /// A first press that arms a second says what the second does, in bold
    /// `accent`, in the slot before the meter; the facts stay. A stale
    /// press says nothing.
    #[test]
    fn an_armed_second_press_takes_the_slot_and_the_facts_stay() {
        let mut app = test_app(Some("openai:gpt".parse().unwrap()));
        assert_eq!(armed_notice(&app), None);
        app.composer.esc_armed_at = Some(std::time::Instant::now());
        assert_eq!(armed_notice(&app), Some(Armed::Clear));
        let (facts, meter) = status_content(&app, 120);
        assert!(text(&facts).contains("openai │ gpt"), "{}", text(&facts));
        assert_eq!(text(&meter), "press esc again to clear  ○ 0%");
        let armed = &meter.spans[0];
        assert_eq!(armed.style.fg, Some(theme().accent));
        assert!(armed
            .style
            .add_modifier
            .contains(ratatui::style::Modifier::BOLD));
        app.turn.ctrl_c_armed_at = Some(std::time::Instant::now());
        assert_eq!(armed_notice(&app), Some(Armed::Quit));
        assert_eq!(right(&app, 120), "press ctrl+c again to exit  ○ 0%");
        app.turn.ctrl_c_armed_at = None;
        app.composer.esc_armed_at = std::time::Instant::now()
            .checked_sub(crate::app::DOUBLE_PRESS_WINDOW + std::time::Duration::from_millis(1));
        assert_eq!(armed_notice(&app), None);
    }

    /// The slot is the one key the keymap offers: `? keys` on an empty
    /// input, `ctrl+o expand` once there is a step, nothing while typing,
    /// nothing while a list, a sheet or a question has the keyboard.
    #[test]
    fn the_slot_shows_the_one_key_the_keymap_offers() {
        let mut app = test_app(Some("openai:gpt".parse().unwrap()));
        assert_eq!(right(&app, 120), "? keys  ○ 0%");
        let key = status_content(&app, 120).1.spans[0].clone();
        assert_eq!(key.content, "?");
        assert_eq!(key.style.fg, Some(theme().text));
        assert!(key
            .style
            .add_modifier
            .contains(ratatui::style::Modifier::BOLD));
        let words = status_content(&app, 120).1.spans[2].clone();
        assert_eq!(words.content, "keys");
        assert_eq!(words.style.fg, Some(theme().hint));

        app.composer.input_buf = "hello".to_string();
        assert_eq!(right(&app, 120), "○ 0%", "typing: the slot is empty");
        app.composer.input_buf = "/mo".to_string();
        assert_eq!(right(&app, 120), "○ 0%", "the command list has its keys");
        app.composer.input_buf.clear();

        app.panel = crate::panels::ActivePanel::settings(crate::panels::PermissionsSheet::new(
            capability_permission::Mode::Manual,
        ));
        assert_eq!(right(&app, 120), "○ 0%", "a sheet has its keys");
        app.panel = crate::panels::ActivePanel::None;

        app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
            1,
            "bash",
            serde_json::Value::Null,
        ));
        assert_eq!(right(&app, 120), "○ 0%", "a question has its keys");
    }

    /// A new session's hint row draws `? keys`, so the slot offers nothing;
    /// once a key is typed the row is gone and the slot is back.
    #[test]
    fn a_new_sessions_hint_row_has_the_slot_offer_nothing_it_draws() {
        let mut app = new_session(Some("openai:gpt".parse().unwrap()));
        assert!(app.hint_row_wanted());
        assert_eq!(right(&app, 120), "○ 0%");
        app.insert_char('x');
        app.composer.input_buf.clear();
        app.composer.cursor_pos = 0;
        assert!(!app.hint_row_wanted());
        assert_eq!(right(&app, 120), "? keys  ○ 0%");
    }

    /// While a turn runs the live line shows `esc stop`, so the slot does
    /// not; a card's `esc` is shown, and a `!cmd` going shows `esc stop`
    /// between turns.
    #[test]
    fn the_slot_does_not_repeat_the_live_lines_esc_stop() {
        let mut app = test_app(Some("openai:gpt".parse().unwrap()));
        app.turn.is_streaming = true;
        assert_eq!(
            crate::events::keys::keymap(&app)
                .binding(Action::Stop)
                .map(crate::keymap::Binding::label),
            Some("esc".to_string())
        );
        assert_eq!(
            right(&app, 120),
            "? keys  ○ 0%",
            "no `esc stop`: the live line says it"
        );
        app.composer.input_buf = "hello".to_string();
        assert_eq!(right(&app, 120), "○ 0%", "typing: nothing");
    }

    /// Each width tier keeps what §7 says: full at 100 columns, compact
    /// without the profile, minimal with the mode, the model's short name and
    /// the meter.
    #[test]
    fn each_width_tier_keeps_its_facts() {
        let app = test_app(Some("openai:gpt-5-codex".parse().unwrap()));
        let full = "ϟ Auto   openai │ gpt-5-codex   ✻ Low   ♙ Agents";
        for width in [120, 100] {
            assert_eq!(left(&app, width), full, "{width}");
            assert_eq!(right(&app, width), "? keys  ○ 0%", "{width}");
        }
        let compact = "ϟ Auto   openai │ gpt-5-codex   ✻ Low";
        for width in [99, 80, 60] {
            assert_eq!(left(&app, width), compact, "{width}");
            assert_eq!(right(&app, width), "? keys  ○ 0%", "{width}");
        }
        for width in [59, 50, 40] {
            assert_eq!(left(&app, width), "ϟ Auto   gpt", "{width}");
            assert_eq!(right(&app, width), "○ 0%", "{width}");
        }
        for width in [120, 100, 99, 80, 60, 59, 40, 30] {
            let (left, right) = status_content(&app, width);
            assert!(text(&left).contains("Auto"), "the mode at {width}");
            assert!(
                crate::ui_text::line_width(&left)
                    + crate::ui_text::display_width(FACT_GAP)
                    + crate::ui_text::line_width(&right)
                    <= width - 4
                    || width < 40,
                "no overlap at {width}"
            );
        }
    }

    /// Narrower than its facts the row gives up, in order, the slot, the
    /// profile, the provider, the reasoning, then the model down to its short
    /// name (§7). At 100 columns the content column is 96 cells: a model id
    /// of `n` cells leaves the facts `37 + n` wide, and the slot and the
    /// meter 12.
    #[test]
    fn the_row_gives_up_its_facts_in_order() {
        let at = |length: usize| {
            let id = format!("model-{}", "x".repeat(length - "model-".len()));
            let app = test_app(Some(format!("openai:{id}").parse().unwrap()));
            (id, left(&app, 100), right(&app, 100))
        };
        // Everything, the slot too.
        let (id, facts, slot) = at(44);
        assert_eq!(facts, format!("ϟ Auto   openai │ {id}   ✻ Low   ♙ Agents"));
        assert_eq!(slot, "? keys  ○ 0%");
        // The slot goes first.
        let (id, facts, slot) = at(45);
        assert_eq!(facts, format!("ϟ Auto   openai │ {id}   ✻ Low   ♙ Agents"));
        assert_eq!(slot, "○ 0%");
        // Then the profile.
        let (id, facts, slot) = at(53);
        assert_eq!(facts, format!("ϟ Auto   openai │ {id}   ✻ Low"));
        assert_eq!(slot, "○ 0%");
        // Then the provider.
        let (id, facts, _) = at(64);
        assert_eq!(facts, format!("ϟ Auto   {id}   ✻ Low"));
        // Then the reasoning.
        let (id, facts, _) = at(73);
        assert_eq!(facts, format!("ϟ Auto   {id}"));
        // Last, the model gives way to its short name.
        let (_, facts, slot) = at(81);
        assert_eq!(facts, "ϟ Auto   model");
        assert_eq!(slot, "○ 0%");
    }

    /// An armed press is not given up for the facts: it stays, and the facts
    /// around it narrow.
    #[test]
    fn an_armed_press_outlasts_the_facts() {
        let mut app = test_app(Some("openai:gpt-5-codex".parse().unwrap()));
        app.composer.esc_armed_at = Some(std::time::Instant::now());
        for width in [120, 80, 60, 50] {
            let (left, right) = status_content(&app, width);
            assert!(
                text(&right).starts_with("press esc again to clear"),
                "{width}"
            );
            assert!(text(&left).contains("Auto"), "{width}");
        }
    }

    /// The mode's glyph and word are never cut, armed press or not, at every
    /// width from 20 to 60: the left side starts with the whole mode and is
    /// never the mode with an ellipsis glued to it, the meter is there, and
    /// the halves never touch.
    #[test]
    fn the_mode_is_never_cut_at_any_width() {
        let mut app = test_app(Some("openai:gpt-5-codex".parse().unwrap()));
        app.session_id = Some("s-1".to_string());
        for armed in [false, true] {
            app.composer.esc_armed_at = armed.then(std::time::Instant::now);
            for (mode, whole) in [
                ("manual", "‖ Manual"),
                ("auto", "ϟ Auto"),
                ("bypass", "» Bypass"),
            ] {
                app.session_setting_changed("s-1", "mode", mode);
                for width in 20..=60 {
                    let (left, right) = status_content(&app, width);
                    let (left_text, right_text) = (text(&left), text(&right));
                    let case =
                        format!("{mode} armed {armed} at {width}: `{left_text}` `{right_text}`");
                    assert!(left_text.starts_with(whole), "{case}");
                    assert!(!left_text.starts_with(&format!("{whole}…")), "{case}");
                    assert!(right_text.ends_with("0%"), "{case}");
                    assert!(
                        crate::ui_text::line_width(&left) + 1 + crate::ui_text::line_width(&right)
                            <= width - 4,
                        "touching: {case}"
                    );
                    // Wherever the right half holds the armed words, a full
                    // gap lies between the two halves.
                    if right_text.starts_with("press") {
                        assert!(
                            crate::ui_text::line_width(&left)
                                + crate::ui_text::display_width(FACT_GAP)
                                + crate::ui_text::line_width(&right)
                                <= width - 4,
                            "gap: {case}"
                        );
                    }
                }
            }
        }
    }

    /// The halves never touch at any width from 12 (the widest mode fills a
    /// row of 8 cells), and the meter at 100% is whole at 20 columns. Where it
    /// has no room the meter is dropped rather than pushed against the mode.
    #[test]
    fn the_halves_never_touch_and_a_full_meter_fits_at_20_columns() {
        let mut app = test_app(Some("openai:gpt-5-codex".parse().unwrap()));
        app.session_id = Some("s-1".to_string());
        app.turn.context_window_tokens = 1_000;
        for used in [0, 1_000] {
            app.turn.context_used_tokens = used;
            for (mode, whole) in [
                ("manual", "‖ Manual"),
                ("auto", "ϟ Auto"),
                ("bypass", "» Bypass"),
            ] {
                app.session_setting_changed("s-1", "mode", mode);
                for width in 12..=60 {
                    let (left, right) = status_content(&app, width);
                    let case = format!(
                        "{mode} {used} at {width}: `{}` `{}`",
                        text(&left),
                        text(&right)
                    );
                    assert!(text(&left).starts_with(whole), "{case}");
                    assert!(
                        right.spans.is_empty()
                            || crate::ui_text::line_width(&left)
                                + 1
                                + crate::ui_text::line_width(&right)
                                <= width - 4,
                        "touching: {case}"
                    );
                }
                // Under 4 cells of room the meter is dropped, not drawn as a
                // ring and an ellipsis: after `» Bypass` and a cell of gap,
                // 16 columns leave 3.
                if mode == "bypass" {
                    assert_eq!(right(&app, 16), "", "{used}");
                    if used == 0 {
                        assert_eq!(right(&app, 17), "○ 0%");
                    }
                }
                let figure = if used == 0 { "○ 0%" } else { "● 100%" };
                assert_eq!(right(&app, 20), figure, "{mode} {used}");
            }
        }
    }

    /// A provider that does not work keeps its `!` when its name is given up
    /// for width: the mark follows the model, in `err`.
    #[test]
    fn a_faulty_provider_keeps_its_mark_when_its_name_gives_way() {
        let mut cfg = crate::app::test_config();
        cfg.providers
            .entry(agent::ProviderName::openai())
            .or_default()
            .api_key_env = Some("LULU_STATUS_TEST_NO_SUCH_KEY".into());
        let app = app_with(cfg.clone(), Some("openai:gpt-5-codex"));
        assert!(app.provider_problem().is_some());
        assert_eq!(
            left(&app, 100),
            "ϟ Auto   openai ! │ gpt-5-codex   ✻ Low   ♙ Agents"
        );
        // Compact still has its provider.
        assert!(left(&app, 80).contains("openai ! │"), "{}", left(&app, 80));
        // Minimal gives the provider up: the mark stays after the short name.
        for width in [59, 40, 30] {
            let line = status_content(&app, width).0;
            assert_eq!(text(&line), "ϟ Auto   gpt !", "{width}");
            let mark = line.spans.last().unwrap();
            assert_eq!(mark.content, " !");
            assert_eq!(mark.style.fg, Some(theme().err));
        }
        // A provider that works leaves no mark.
        let app = test_app(Some("openai:gpt-5-codex".parse().unwrap()));
        assert_eq!(left(&app, 59), "ϟ Auto   gpt");

        // A model name too long for the row is cut, and the mark is not.
        let app = app_with(cfg, Some("openai:Qwen3Coder30BA3BInstruct"));
        for (width, shown) in [
            (40, "ϟ Auto   Qwen3Coder30BA3BI… !"),
            (30, "ϟ Auto   Qwen3Co… !"),
            (25, "ϟ Auto   Qw… !"),
        ] {
            let line = status_content(&app, width).0;
            assert_eq!(text(&line), shown, "{width}");
            let mark = line.spans.last().unwrap();
            assert_eq!(mark.content, " !", "{width}");
            assert_eq!(mark.style.fg, Some(theme().err), "{width}");
        }
        // Too narrow for a cut model, the mode stands alone: a `!` straight
        // after it would read as the mode being faulty.
        for width in [22, 19, 16] {
            assert_eq!(text(&status_content(&app, width).0), "ϟ Auto", "{width}");
        }
    }

    /// The slot leaves out the hint row's keys only while the hint row is
    /// drawn: on a screen too short for it, the slot offers `? keys`.
    #[test]
    fn the_slot_offers_what_a_hint_row_without_a_row_cannot_draw() {
        let app = new_session(Some("openai:gpt".parse().unwrap()));
        let right_of = |drawn: bool| text(&super::status_content(&app, 120, drawn).1);
        assert_eq!(right_of(true), "○ 0%", "the hint row says `? keys`");
        assert_eq!(right_of(false), "? keys  ○ 0%", "no row for the hint row");
    }

    /// Each mode is its own glyph and its word, both in its own token:
    /// `‖ Manual` in `mode_manual`, `ϟ Auto` in `mode_auto`, `» Bypass` in
    /// `mode_bypass`, in every width tier.
    #[test]
    fn the_mode_glyph_and_word_take_the_modes_token() {
        let mut app = test_app(Some("openai:gpt".parse().unwrap()));
        app.session_id = Some("s-1".to_string());
        for (mode, glyph, token) in [
            ("manual", "‖", theme().mode_manual),
            ("auto", "ϟ", theme().mode_auto),
            ("bypass", "»", theme().mode_bypass),
        ] {
            app.session_setting_changed("s-1", "mode", mode);
            for width in [120, 80, 50] {
                let (left, _) = status_content(&app, width);
                assert_eq!(left.spans[0].content, glyph, "{mode} at {width}");
                assert_eq!(left.spans[0].style.fg, Some(token), "{mode} at {width}");
                assert_eq!(
                    left.spans[1].content,
                    format!(
                        " {}",
                        capability_permission::Mode::parse(mode).unwrap().title()
                    )
                );
                assert_eq!(left.spans[1].style.fg, Some(token), "{mode} at {width}");
            }
        }
    }

    /// The mode shown is the current session's, from the agent's
    /// `SessionSettingChanged`: no process static, so no lock.
    #[test]
    fn status_permission_label_reads_live_capability_state() {
        let shown_mode = |app: &App| {
            status_content(app, 120).0.spans[1]
                .content
                .trim()
                .to_string()
        };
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
    fn the_reasoning_reads_the_sessions_effort() {
        let mut cfg = working_config();
        cfg.set_effort(&agent::ProviderName::openai(), "medium");
        let mut app = app_with(cfg, Some("openai:gpt-test"));
        assert_eq!(app.reasoning_brief(), "Medium", "the default");
        app.session_id = Some("s-1".to_string());
        app.session_setting_changed("s-1", "effort", "high");
        assert_eq!(app.reasoning_brief(), "High");
        app.session_setting_changed("s-2", "effort", "none");
        assert_eq!(app.reasoning_brief(), "High", "not ours");
        app.settings.model = Some("anthropic:claude-test".parse().unwrap());
        assert_eq!(
            app.reasoning_brief(),
            agent::present::effort_title(agent::config::DEFAULT_EFFORT),
            "another provider keeps its own level"
        );
        app.reset_session_settings();
        app.settings.model = Some("openai:gpt-test".parse().unwrap());
        assert_eq!(app.reasoning_brief(), "Medium");
    }

    #[test]
    fn the_row_keeps_both_sides_visible_across_common_widths() {
        let app = test_app(Some(
            "openai:本地模型-with-a-very-long-name".parse().unwrap(),
        ));

        for width in [40, 50, 80, 120] {
            let (left, right) = status_content(&app, width);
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
                crate::ui_text::line_width(&left)
                    + crate::ui_text::display_width(FACT_GAP)
                    + crate::ui_text::line_width(&right)
                    <= width - 4,
                "status columns do not overlap at {width}"
            );
        }
    }
}
