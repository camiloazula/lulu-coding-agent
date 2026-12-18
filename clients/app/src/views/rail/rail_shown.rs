//! The rail's draw: the dots where [`super::Layout`] puts them, in their
//! ink, the caption card of the dot under the pointer, and what a press, a
//! drag and the pointer do on them.

use std::rc::Rc;

use agent::turn::trace::{TurnStanding, TurnSummary};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    anchored, canvas, deferred, div, point, px, AnchoredPositionMode, AnyElement, Context,
    InteractiveElement as _, IntoElement as _, MouseButton, MouseDownEvent, MouseMoveEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _,
};

use super::{
    caption_at, caption_h, caption_hold, ink, CaptionEdge, DrawnRail, Layout, RailMetrics,
    ReadingSpot, Recheck, Seen, Sight, CAPTION_LINES, LEAST,
};
use crate::theme::{space, tokens, Colour, TextRole, Tokens, Type as _};
use crate::views::trace::geometry::{Rect, Viewport};
use crate::views::SessionView;

/// What one frame of the turn rail shows, read after the frame's writes:
/// the turns' summaries, what the view shows, where the dots are laid out
/// (none before the content area is), the pointer's turn, and what
/// measures the area as it is laid out.
pub(in crate::views) struct RailShown {
    summaries: Rc<Vec<TurnSummary>>,
    count: usize,
    tokens: Tokens,
    metrics: RailMetrics,
    seen: Seen,
    area: Option<Rect>,
    layout: Option<Layout>,
    /// The dot under the pointer, when it is one of those shown.
    under: Option<usize>,
    /// The pointer is on the rail.
    hovered: bool,
    measure: AnyElement,
}

impl RailShown {
    /// The turn rail over a content area of the centre column, the
    /// conversation's or the plane's (its parent, which it fills): `seen` is
    /// what the view shows (`None` before it is laid out), `spot` where the
    /// reader is in it, and `recheck` says both again once the frame is laid
    /// out, so the rail is drawn once more when they changed. The frame's
    /// writes, in the order the draw made them: the pointer forgotten on a
    /// rail not drawn, the summaries refreshed, and the rail as drawn (with
    /// the pointer forgotten on a rail not laid out). `None` for a session of
    /// fewer than [`LEAST`] turns.
    pub(in crate::views) fn of(
        session_view: &mut SessionView,
        seen: Option<Seen>,
        spot: ReadingSpot,
        recheck: Option<Recheck>,
        cx: &mut Context<SessionView>,
    ) -> Option<Self> {
        // Not drawn at the frame before: no pointer is on it, whatever it
        // last heard.
        if session_view.rail.drawn.is_none() {
            session_view.rail.hovered = false;
            session_view.rail.pointer = None;
        }
        let revision = session_view.transcript.revision();
        session_view
            .rail
            .refresh(&session_view.conversation, revision);
        let summaries = session_view.rail.summaries.clone();
        let count = summaries.len();
        if count < LEAST {
            session_view.rail.drawn = None;
            session_view.rail.hovered = false;
            session_view.rail.pointer = None;
            return None;
        }
        let tokens = *tokens(cx);
        let metrics = RailMetrics::at(tokens.size);
        let raw = seen.unwrap_or_else(|| Seen::last_of(count));
        let seen = Seen {
            current: session_view.rail.current(&raw, spot).min(count - 1),
            on_screen: raw.on_screen.start.min(count)..raw.on_screen.end.min(count),
        };
        // The dots hold still under a pointer on the rail.
        let held = session_view.rail.hovered || session_view.rail.scrubbing;
        let keep = session_view
            .rail
            .drawn
            .as_ref()
            .filter(|_| held)
            .map(|drawn| drawn.layout.shown.start);
        let area = session_view.rail.area.get();
        let layout = area.and_then(|area| {
            Layout::of(
                count,
                seen.current,
                keep,
                Viewport {
                    width: area.width,
                    height: area.height,
                },
                &metrics,
            )
        });
        session_view.rail.drawn = layout.clone().map(|layout| DrawnRail {
            layout,
            seen: seen.clone(),
        });
        if layout.is_none() {
            session_view.rail.hovered = false;
            session_view.rail.pointer = None;
        }
        let measure = measure(session_view, raw, spot, recheck);
        let under = layout.as_ref().and_then(|layout| {
            session_view
                .rail
                .pointer
                .filter(|turn| layout.shown.contains(turn))
        });
        Some(Self {
            summaries,
            count,
            tokens,
            metrics,
            seen,
            area,
            layout,
            under,
            hovered: session_view.rail.hovered,
            measure,
        })
    }

    /// The rail as the frame shows it: what measures the area, the dots'
    /// zone and the caption of the dot under the pointer; it only reads.
    pub(in crate::views) fn draw(self, cx: &mut Context<SessionView>) -> AnyElement {
        let rail = self.layout.as_ref().map(|layout| {
            let caption = self.under.zip(self.area).and_then(|(turn, area)| {
                let summary = self.summaries.get(turn)?;
                let y = layout.y_of(turn)?;
                self.caption(summary, y, layout, area)
            });
            (self.dots(layout, cx), caption)
        });
        let (zone, caption) = match rail {
            Some((zone, caption)) => (Some(zone), caption),
            None => (None, None),
        };
        div()
            .absolute()
            .inset_0()
            .child(self.measure)
            .children(zone)
            .children(caption)
            .into_any_element()
    }

    /// The dots on their zone, which is never painted: the wider ground's while
    /// the pointer is on the rail, else the rest zone. A dot a turn shown, all
    /// one size, each its turn's ink, faded near an open end; the one under the
    /// pointer (`under`) in `text` unless its turn has a colour of its own.
    fn dots(&self, layout: &Layout, cx: &mut Context<SessionView>) -> AnyElement {
        let (summaries, seen, under) = (&self.summaries, &self.seen, self.under);
        let (metrics, tokens) = (&self.metrics, &self.tokens);
        let zone = if self.hovered {
            layout.ground
        } else {
            layout.zone
        };
        let dots = layout.shown.clone().filter_map(|turn| {
            let summary = summaries.get(turn)?;
            let y = layout.y_of(turn)?;
            let current = turn == seen.current;
            let sight = Sight {
                current,
                on_screen: seen.on_screen.contains(&turn),
            };
            let ink = ink(summary.standing, sight);
            let colour = match layout.fade(turn) {
                Some(step) => tokens.rail_fade(ink.colour(tokens), step),
                None => ink.colour(tokens),
            };
            let colour = if under == Some(turn) && ink.is_grey() {
                tokens.text
            } else {
                colour
            };
            // Centred on its row.
            Some(
                div()
                    .id(("rail-tick", turn))
                    .test_support()
                    .aria_label(SharedString::from(summary.title.clone()))
                    .aria_value(SharedString::from(summary.standing.words()))
                    .aria_selected(current)
                    .absolute()
                    .left(px(layout.column - metrics.dot / 2. - zone.x))
                    .top(px(y + layout.thick / 2. - metrics.dot / 2. - zone.y))
                    .size(px(metrics.dot))
                    .rounded_full()
                    .bg(colour),
            )
        });
        div()
            .id("turn-rail")
            .test_support()
            .aria_label("Turns")
            .absolute()
            .left(px(zone.x))
            .top(px(zone.y))
            .w(px(zone.width))
            .h(px(zone.height))
            .cursor_pointer()
            // What is under it neither hovers nor takes a press; the wheel still
            // reaches the plane or the list.
            .block_mouse_except_scroll()
            .on_hover(
                cx.listener(|session_view, on: &bool, _, cx| session_view.rail_hover(*on, cx)),
            )
            .on_mouse_move(
                cx.listener(|session_view, event: &MouseMoveEvent, window, cx| {
                    session_view.rail_pointer(event, window, cx);
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|session_view, event: &MouseDownEvent, window, cx| {
                    // Not the plane's or the list's: no pan, no choice, and
                    // nothing under it takes the keyboard.
                    cx.stop_propagation();
                    window.prevent_default();
                    session_view.rail_press(event, cx);
                }),
            )
            // A release over it ends whatever was held: the scrub, the pane's
            // edge, a pan of the plane (none of their own listeners hear it
            // here); a release anywhere else ends the scrub.
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|session_view, _, _, cx| {
                    session_view.rail.release();
                    session_view.drop_pane_edge(cx);
                    session_view.trace_mouse_up(cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|session_view, _, _, _| session_view.rail.release()),
            )
            .children(dots)
            .into_any_element()
    }

    /// The caption of `summary`'s turn (the `count`th is the last) beside its
    /// dot at `y`: a short card, to the dot's left and level with it, with your
    /// message in `text` (the first line, two lines at most, cut with `…`; a
    /// turn nobody asked for says `Turn N` in `muted`) over a footer in `muted`:
    /// `N of M` at the left and, at the right, the SDK's word for a turn that
    /// failed or waits on you in its colour, else the facts of its title after
    /// `Turn N` (`1.2s · 19k → 140`). It takes no press and no hover; a column
    /// too narrow for it shows none.
    fn caption(
        &self,
        summary: &TurnSummary,
        y: f32,
        layout: &Layout,
        area: Rect,
    ) -> Option<AnyElement> {
        let (count, metrics, tokens) = (self.count, &self.metrics, &self.tokens);
        let message = !summary.message.is_empty();
        let height = caption_h(message, tokens.size);
        let (at, across) = caption_at(
            y,
            layout.ground,
            height,
            Viewport {
                width: area.width,
                height: area.height,
            },
            metrics,
        )?;
        let said = said_of(summary.standing);
        let label = match said {
            Some(words) => format!("{}{}{words}", summary.title, agent::present::FACT_SEPARATOR),
            None => summary.title.clone(),
        };
        let words = if message {
            message_words(&summary.message, tokens)
        } else {
            div()
                .slot(TextRole::Ui, tokens)
                .text_color(tokens.muted)
                .truncate()
                .child(SharedString::from(format!("Turn {}", summary.n)))
        };
        let right: Option<(&str, Colour)> = match said {
            Some(words) => Some((
                words,
                ink(summary.standing, Sight::default()).colour(tokens),
            )),
            None => facts_of(&summary.title).map(|facts| (facts, tokens.muted)),
        };
        let foot = h_flex()
            .min_w_0()
            .justify_between()
            .gap(px(space::MEDIUM))
            .slot(TextRole::Meta, tokens)
            .text_color(tokens.muted)
            .child(
                div()
                    .flex_none()
                    .whitespace_nowrap()
                    .child(SharedString::from(format!("{} of {count}", summary.n))),
            )
            .when_some(right, |foot, (words, colour)| {
                foot.child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(colour)
                        .child(SharedString::from(words.to_string())),
                )
            });
        let card = crate::views::trace::card_look(v_flex(), tokens)
            .id("rail-caption")
            .test_support()
            .aria_label(SharedString::from(label))
            .aria_value(SharedString::from(summary.message.clone()))
            .w(px(across))
            .gap(px(space::XS))
            .child(words)
            .child(foot);
        // The card is as tall as its words, in a box the tallest it can be: level
        // with the dot whether its message takes one line or two, and at the
        // edge the box was held to when it was held (so never below its dot).
        let held = v_flex().w(px(across)).h(px(height));
        let held = match caption_hold(
            y,
            height,
            Viewport {
                width: area.width,
                height: area.height,
            },
            metrics,
        ) {
            CaptionEdge::Top => held,
            CaptionEdge::Middle => held.justify_center(),
            CaptionEdge::Foot => held.justify_end(),
        }
        .child(card);
        Some(
            deferred(
                anchored()
                    .position_mode(AnchoredPositionMode::Local)
                    .position(point(px(at.x), px(at.y)))
                    .child(held),
            )
            .into_any_element(),
        )
    }
}

/// What learns where the content area is, once it is laid out, and checks
/// what the view shows against what the rail was drawn from: a change of
/// either draws the rail once more. A turn the rail just went to takes the
/// place the view came to as its own (`spot`, or what `recheck` says).
fn measure(
    session_view: &SessionView,
    drawn: Seen,
    spot: ReadingSpot,
    recheck: Option<Recheck>,
) -> AnyElement {
    let (area, aim) = (
        session_view.rail.area.clone(),
        session_view.rail.aim.clone(),
    );
    canvas(
        move |bounds, window, cx| {
            let now = Rect {
                x: bounds.origin.x.as_f32(),
                y: bounds.origin.y.as_f32(),
                width: bounds.size.width.as_f32(),
                height: bounds.size.height.as_f32(),
            };
            let mut again = area.get() != Some(now);
            area.set(Some(now));
            let (seen, spot) = match recheck {
                Some(recheck) => recheck(cx),
                None => (None, spot),
            };
            if let Some(mut gone) = aim.get().filter(|aim| aim.at.is_none()) {
                gone.at = Some(spot);
                aim.set(Some(gone));
            }
            again |= seen.is_some_and(|seen| seen != drawn);
            if again {
                window.request_animation_frame();
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

/// A turn's message in a caption: `text`, at most [`CAPTION_LINES`] lines,
/// the last cut with `…` (`line_clamp` alone cuts with none).
pub(super) fn message_words(message: &str, tokens: &Tokens) -> gpui_kit::Div {
    div()
        .slot(TextRole::Ui, tokens)
        .text_color(tokens.text)
        .line_clamp(CAPTION_LINES)
        .text_ellipsis()
        .child(SharedString::from(message.to_string()))
}

/// The facts of a turn's title after its `Turn N`: `1.2s · 19k → 140`; none
/// for a title that is only that.
pub(super) fn facts_of(title: &str) -> Option<&str> {
    title
        .split_once(agent::present::FACT_SEPARATOR)
        .map(|(_, facts)| facts)
        .filter(|facts| !facts.is_empty())
}

/// What a caption's footer says of a turn standing as `standing`, in place
/// of its facts: the SDK's words for a turn that waits on you or failed;
/// nothing for a quiet turn, or one that runs (its title says `running`).
#[must_use]
pub const fn said_of(standing: TurnStanding) -> Option<&'static str> {
    match standing {
        TurnStanding::Waiting | TurnStanding::Failed => Some(standing.words()),
        TurnStanding::Running | TurnStanding::Quiet => None,
    }
}
