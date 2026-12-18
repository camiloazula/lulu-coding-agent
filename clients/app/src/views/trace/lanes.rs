//! A turn from far away (`app.md` §16, Far): its frame one block on
//! `surface` with the turn's title and four lanes, You, Model, Tools and
//! Waiting, every node a bar against the turn's own clock. The bars are the
//! SDK's (`TraceTurn::lanes`); this places them in their tracks and colours
//! them.

use agent::turn::trace::{Bar, BarTone, Lanes, TraceTurn, Track};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, ClickEvent, InteractiveElement as _, IntoElement as _, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _,
};

use super::geometry::FramePlace;
use super::node::{PlaneLook, FRAME_RADIUS};
use crate::theme::{space, Colour, TextRole, Tokens, Type as _};

/// A bar is never thinner than this, however short its node.
pub const BAR_FLOOR: f32 = 2.;

/// Where a bar lies in a track `track_w` wide, from its share of the
/// turn's clock: its left and its width, never thinner than [`BAR_FLOOR`]
/// and never out of the track.
#[must_use]
pub fn bar_span(track_w: f32, (from, to): (f32, f32)) -> (f32, f32) {
    let width = ((to - from) * track_w).max(BAR_FLOOR).min(track_w);
    let x = (from * track_w).clamp(0., (track_w - width).max(0.));
    (x.round(), width.round().max(BAR_FLOOR.min(track_w)))
}

/// A bar's colour: your message `muted`; a request `ahead`, lighter while
/// it thinks; a call `tag_path`, `accent` while it runs, `err` once it
/// failed or was denied, `muted` when lulu held it back (a guard, not a
/// failure), `hint` when it was stopped; a wait `warn`; lulu's
/// own message to the model (a nudge) a mark in `accent`, a change to the
/// session or a shed a mark in `chip_paste`, the machinery's colour.
#[must_use]
pub fn tone(tone: BarTone, tokens: &Tokens) -> Colour {
    match tone {
        BarTone::Nudge => tokens.accent,
        BarTone::Machinery => tokens.chip_paste,
        BarTone::Mark => tokens.muted,
        BarTone::Thinking => tokens.trace_thinking(),
        BarTone::Writing => tokens.ahead,
        BarTone::Call => tokens.tag_path,
        BarTone::Running => tokens.accent,
        BarTone::Failed => tokens.err,
        BarTone::Stopped => tokens.hint,
        BarTone::Held => tokens.muted,
        BarTone::Wait => tokens.warn,
    }
}

/// The bars of `track` in the order they are painted: the longer first, so a
/// shorter one that overlaps it (the calls of one reply start together) is
/// over it and shows; of two as long, a failed or running one last.
#[must_use]
pub fn painting_order(bars: &[Bar], track: Track) -> Vec<&Bar> {
    let loud = |bar: &Bar| matches!(bar.tone, BarTone::Failed | BarTone::Running);
    let mut order: Vec<&Bar> = bars.iter().filter(|bar| bar.track == track).collect();
    order.sort_by(|first, second| {
        second
            .took_ms
            .cmp(&first.took_ms)
            .then(loud(first).cmp(&loud(second)))
    });
    order
}

/// One lane: its name, then its track with its bars.
fn lane(track: Track, lanes: &Lanes, look: &PlaneLook) -> AnyElement {
    let (tokens, metrics) = (&look.tokens, &look.metrics);
    let track_w = metrics.track_w();
    let bars = painting_order(&lanes.bars, track).into_iter().map(|bar| {
        let (x, width) = bar_span(track_w, lanes.share(bar));
        div()
            .absolute()
            .top_0()
            .left(px(x))
            .w(px(width))
            .h_full()
            .rounded(px(BAR_FLOOR))
            .bg(tone(bar.tone, tokens))
    });
    h_flex()
        .h(px(metrics.far.lane_h))
        .gap(px(space::SMALL))
        .items_center()
        .child(
            div()
                .flex_none()
                .w(px(metrics.far.lane_label_w))
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.hint)
                .truncate()
                .child(track.words()),
        )
        .child(
            div()
                .relative()
                .flex_none()
                .w(px(track_w))
                .h(px(metrics.far.track_h))
                .rounded(px(BAR_FLOOR))
                .bg(tokens.raised)
                .children(bars),
        )
        .into_any_element()
}

/// A turn's block at Far: on `surface` in a solid `line` border, `accent`
/// when its turn is the one marked, its title at its top left and its four
/// lanes under it. A click chooses the turn; a double click fits it.
pub(super) fn frame(
    look: &PlaneLook,
    turn: &TraceTurn,
    placed: &FramePlace,
    marked: bool,
) -> AnyElement {
    let (tokens, metrics) = (&look.tokens, &look.metrics);
    let title = turn.title();
    let lanes = turn.lanes();
    let hint = tokens.hint;
    let at = placed.turn;
    let view = look.view.clone();
    look.placed(div(), placed.rect)
        .id(("trace-frame", at))
        .test_support()
        .aria_label(SharedString::from(title.clone()))
        .aria_selected(marked)
        .bg(tokens.surface)
        .border_1()
        .border_color(if marked { tokens.accent } else { tokens.line })
        .rounded(px(FRAME_RADIUS))
        .when(!marked, |frame| {
            frame.hover(move |frame| frame.border_color(hint))
        })
        .cursor_pointer()
        .on_hover(look.hover(super::CaptionTarget::Turn(at)))
        .on_mouse_down(MouseButton::Left, look.hold())
        .on_click(move |event: &ClickEvent, _, cx| {
            let clicks = event.click_count();
            let _ = view.update(cx, |session_view, cx| {
                session_view.press_frame(at, clicks, cx);
            });
        })
        .child(
            div()
                .absolute()
                .top(px(space::SMALL))
                .left(px(space::MEDIUM))
                .max_w(px((placed.rect.width - 2. * space::MEDIUM).max(0.)))
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.muted)
                .truncate()
                .child(SharedString::from(title)),
        )
        .child(
            v_flex()
                .absolute()
                .top(px(metrics.frame.top))
                .left(px(space::MEDIUM))
                .gap(px(metrics.far.lane_gap))
                .children(Track::ALL.map(|track| lane(track, &lanes, look))),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::theme::TextSize;
    use crate::views::trace::geometry::{TraceMetrics, Zoom};

    /// A bar lies at its share of the track; one too short to see is the
    /// floor's width; one at the clock's end stays inside the track.
    #[test]
    fn a_bar_is_at_its_share_never_thinner_than_the_floor_and_inside() {
        assert_eq!(bar_span(200., (0.25, 0.5)), (50., 50.));
        assert_eq!(bar_span(200., (0.5, 0.5)), (100., BAR_FLOOR), "the floor");
        assert_eq!(bar_span(200., (0., 0.)), (0., BAR_FLOOR), "a mark");
        assert_eq!(
            bar_span(200., (1., 1.)),
            (200. - BAR_FLOOR, BAR_FLOOR),
            "inside at the end"
        );
        assert_eq!(bar_span(200., (0., 1.)), (0., 200.), "the whole track");
    }

    /// A call lulu held back is a notice, not a failure: its bar is `muted`,
    /// never the failure's `err`, in either theme.
    #[test]
    fn a_held_calls_bar_is_muted_and_never_the_failures() {
        for tokens in [Tokens::dark(), Tokens::light()] {
            assert_eq!(tone(BarTone::Held, &tokens), tokens.muted);
            assert_ne!(tone(BarTone::Held, &tokens), tone(BarTone::Failed, &tokens));
        }
    }

    /// A short bar over a long one that starts with it, so both show; of two
    /// as long, the failed one last.
    #[test]
    fn every_bar_shows() {
        use agent::turn::trace::NodeId;
        let bar = |node, took_ms, tone| Bar {
            track: Track::Tools,
            node: NodeId(node),
            began_ms: 0,
            took_ms,
            tone,
        };
        let bars = [
            bar(1, 40, BarTone::Call),
            bar(2, 4_200, BarTone::Failed),
            bar(3, 4_200, BarTone::Call),
            bar(4, 900, BarTone::Running),
        ];
        let order: Vec<u64> = painting_order(&bars, Track::Tools)
            .iter()
            .map(|bar| bar.node.0)
            .collect();
        assert_eq!(order, [3, 2, 4, 1]);
        assert!(painting_order(&bars, Track::Model).is_empty());
    }

    /// The lanes fit their block at every text size: four rows under the
    /// title, the track inside the sides.
    #[test]
    fn the_lanes_fit_their_block() {
        for size in [TextSize::MIN, TextSize::DEFAULT, TextSize::MAX] {
            let metrics = TraceMetrics::at(Zoom::Far, size);
            let rows = metrics.frame.top + 4. * metrics.far.lane_h + 3. * metrics.far.lane_gap;
            assert!(
                rows < metrics.far.height,
                "{size:?}: {rows} in {}",
                metrics.far.height
            );
            let across = space::MEDIUM
                + metrics.far.lane_label_w
                + space::SMALL
                + metrics.track_w()
                + space::MEDIUM;
            assert!((across - metrics.far.width).abs() < 0.5, "{size:?}");
            assert!(metrics.far.track_h <= metrics.far.lane_h);
        }
    }
}
