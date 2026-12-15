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

use super::input_box::BOX_SIDE;
use super::WidthTier;
use crate::app::App;
use crate::glyph::Glyph;
use crate::keymap::{Armed, StatusHint};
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
/// from each side, as the input's text sits.
pub(crate) fn render_status_bar(
    app: &App,
    frame: &mut crate::runtime::terminal::Frame,
    status_area: Rect,
) {
    let inner = Rect::new(
        status_area.x + BOX_SIDE,
        status_area.y,
        status_area.width.saturating_sub(2 * BOX_SIDE),
        1,
    );
    let (left, right) = status_content(app, status_area.width as usize);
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
struct KeptStatus {
    /// The hint slot.
    slot: bool,
    profile: bool,
    provider: bool,
    reasoning: bool,
    /// The model by its short name instead of its id.
    short_model: bool,
}

impl KeptStatus {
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
///
/// The facts give up in the order of [`KeptStatus::steps`]; while one of those fits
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
fn status_content(app: &App, width: usize) -> (Line<'static>, Line<'static>) {
    let inner = width.saturating_sub(2 * usize::from(BOX_SIDE));
    let armed = armed_notice(app);
    let keymap = crate::events::key_events::keymap(app);
    let slot = keymap.slot(armed, app.turn.is_streaming);
    let meter = context_usage_spans(app);
    let right_of = |kept: KeptStatus| {
        let mut spans = Vec::new();
        if let Some(slot) = slot.filter(|_| kept.slot) {
            spans.extend(slot.spans());
            spans.push(Span::raw(SLOT_GAP));
        }
        spans.extend(meter.clone());
        Line::from(spans)
    };
    let steps = KeptStatus::steps(
        WidthTier::of(width),
        matches!(slot, Some(StatusHint::Armed(_))),
    );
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
fn fit_facts(app: &App, kept: KeptStatus, room: usize, mode: &[Span<'static>; 2]) -> Line<'static> {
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
fn faulty_mark(app: &App, kept: KeptStatus) -> Vec<Span<'static>> {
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
fn facts_line(app: &App, kept: KeptStatus) -> Line<'static> {
    Line::from(facts_spans(app, kept, true))
}

/// [`facts_line`]'s spans, with or without the `!` after the model that
/// [`faulty_mark`] draws.
fn facts_spans(app: &App, kept: KeptStatus, with_mark: bool) -> Vec<Span<'static>> {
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
mod tests;
