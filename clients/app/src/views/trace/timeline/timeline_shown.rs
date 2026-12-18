//! The strip's draw: the names of the turns over a track of three lanes,
//! the window, the chosen node's rings, the span marked and its totals.

use std::collections::HashSet;
use std::rc::Rc;

use agent::turn::trace::{BarTone, Caption, NodeId, TraceTurn, Track, TurnStatus};
use chrono::FixedOffset;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    canvas, div, px, AnyElement, Context, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, MouseMoveEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};

use super::{
    lay, summary, totals, x_of, Block, Laid, Range, LANE_GAP, LANE_H, LEAST_TURNS, NAME_LEAST,
    RING_OUT, TRACKS,
};
use crate::theme::{space, TextRole, Tokens, Type as _};
use crate::views::trace::geometry::{self, TraceMetrics, Zoom};
use crate::views::trace::lanes::{self, tone, BAR_FLOOR};
use crate::views::trace::LaidOutTrace;
use crate::views::SessionView;
/// The turn's name on the strip: `Turn 3 · 48s`, `Turn 4 · running`, its
/// number alone where its block is narrow.
fn name(turn: &TraceTurn, width: f32) -> String {
    if width < NAME_LEAST {
        return turn.n.to_string();
    }
    match (turn.saved, turn.outcome) {
        (true, _) => format!("Turn {}", turn.n),
        (false, TurnStatus::Running) => format!("Turn {} · running", turn.n),
        (false, _) => format!(
            "Turn {} · {}",
            turn.n,
            agent::present::duration(turn.elapsed_ms)
        ),
    }
}

/// The strip at a frame: what it is drawn from, once [`Self::of`] has done
/// its writes. Its draw: the names of the turns over a track of three lanes,
/// each lane named at its left. Under [`LEAST_TURNS`] turns it is a ghost
/// ([`crate::theme::ghost`]) with no window (the session is in view), whole again under
/// the pointer, so the reader learns it is there before it is needed.
pub(in crate::views::trace) struct TimelineShown {
    tokens: Tokens,
    ghost: bool,
    turns: Vec<Rc<TraceTurn>>,
    label_w: f32,
    track_w: f32,
    laid: Laid,
    current: Option<usize>,
    chosen: Option<NodeId>,
    stop: Option<NodeId>,
    range: Option<Range>,
    hover: Option<f32>,
    hits: HashSet<NodeId>,
    offset: FixedOffset,
}

impl TimelineShown {
    /// The strip's writes, in their order: its lanes read again for the
    /// track (`lay`), then the span marked cleared when a node chosen since
    /// is outside it; then what the draw reads. `None` when there is no
    /// strip to draw.
    pub(in crate::views::trace) fn of(
        session_view: &mut SessionView,
        cx: &mut Context<SessionView>,
    ) -> Option<Self> {
        let tokens = *crate::theme::tokens(cx);
        let drawn: &LaidOutTrace = session_view.trace.placing.drawn()?;
        let ghost = drawn.turns.len() < LEAST_TURNS;
        let turns = drawn.turns.clone();
        let plane = drawn.plane.clone();
        let far = TraceMetrics::at(Zoom::Far, tokens.size);
        let label_w = far.far.lane_label_w;
        // The track's width as last drawn; before that, the plane's less the
        // labels and the strip's sides.
        let track_w = session_view.trace.strip.track.get().map_or_else(
            || {
                session_view
                    .trace
                    .placing
                    .seen()
                    .map_or(0., |view| view.width - label_w - 3. * space::MEDIUM)
            },
            |(_, width)| width,
        );
        let laid = lay(session_view, track_w)?;
        let current = session_view
            .trace
            .pan
            .zip(session_view.trace.placing.seen())
            .and_then(|(pan, view)| {
                let shown = geometry::visible(pan, view);
                plane.frame_at(shown.y + shown.height / 2.)
            })
            .map(|at| plane.frames[at].turn);
        let chosen = session_view.trace.chosen();
        let stop = session_view.trace.stop();
        // A node chosen since the span was marked, and outside it, clears it.
        if let (Some(range), Some(id), Some(turn)) = (
            session_view.trace.strip.range,
            chosen,
            session_view.trace.choice.chosen_in(),
        ) {
            if range.chosen != Some(id) && !range.holds(&laid.lanes, turn, id) {
                session_view.trace.strip.range = None;
            }
        }
        let range = session_view.trace.strip.range;
        let hover = session_view.trace.strip.hover;
        let hits: HashSet<NodeId> = session_view
            .trace
            .find
            .as_ref()
            .and_then(|find| find.hits.as_ref())
            .map(|(_, hits)| hits.iter().copied().collect())
            .unwrap_or_default();
        let offset = session_view.conversation.clock().offset();
        Some(Self {
            tokens,
            ghost,
            turns,
            label_w,
            track_w,
            laid,
            current,
            chosen,
            stop,
            range,
            hover,
            hits,
            offset,
        })
    }

    /// The strip drawn from what [`Self::of`] read.
    pub(in crate::views::trace) fn draw(
        &self,
        session_view: &SessionView,
        cx: &mut Context<SessionView>,
    ) -> AnyElement {
        let (tokens, ghost, label_w) = (self.tokens, self.ghost, self.label_w);
        let names = self.names(cx);

        // Each lane a row as tall as its label's line, its bar in the middle.
        let row_h = TextRole::Meta.line_at(tokens.size).max(LANE_H);
        let mut lanes = self.lanes(row_h, cx);
        let rings = rings(std::mem::take(&mut lanes.picked_at), row_h, &tokens);
        // The span marked: a band in `accent` over the lanes, edged at its two
        // ends, and its totals over it in the row of names.
        let marked = self.range.map(|range| {
            let (from, to) = (
                x_of(&self.laid.blocks, range.from),
                x_of(&self.laid.blocks, range.to),
            );
            (range, from, (to - from).max(2.))
        });
        let track = self.track(lanes, rings, marked, session_view, cx);
        let totals_label = self.totals_label(marked, cx);
        let labels = v_flex()
            .flex_none()
            .w(px(label_w))
            .children(TRACKS.map(|track| {
                div()
                    .h(px(row_h))
                    .flex()
                    .items_center()
                    .justify_end()
                    .text_color(tokens.muted)
                    .child(track.words())
            }));

        let names_h = TextRole::Meta.line_at(tokens.size);
        v_flex()
            .id("timeline")
            .test_support()
            .aria_label("Timeline")
            .when(ghost, |strip| {
                crate::theme::ghost(strip.aria_value("ghost"))
            })
            .flex_none()
            .w_full()
            .px(px(space::MEDIUM))
            .pt(px(space::SMALL))
            .pb(px(space::MEDIUM))
            .gap(px(space::XS))
            .bg(tokens.bg)
            .border_b_1()
            .border_color(tokens.line)
            .slot(TextRole::Meta, &tokens)
            .child(
                h_flex()
                    .gap(px(space::MEDIUM))
                    .child(div().flex_none().w(px(label_w)))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h(px(names_h))
                            .children(names)
                            .children(totals_label),
                    ),
            )
            .child(
                h_flex()
                    .gap(px(space::MEDIUM))
                    .items_start()
                    .child(labels)
                    .child(track),
            )
            .into_any_element()
    }

    /// The row of names: each turn's over its block, the one in view
    /// brighter, the one running in `accent`; a press brings it into view.
    fn names<'a>(
        &'a self,
        cx: &'a Context<SessionView>,
    ) -> impl Iterator<Item = impl IntoElement> + 'a {
        let (tokens, current) = (self.tokens, self.current);
        self.turns
            .iter()
            .zip(&self.laid.blocks)
            .enumerate()
            .map(move |(at, (turn, block))| {
                let colour = if turn.outcome == TurnStatus::Running {
                    tokens.accent
                } else if current == Some(at) {
                    tokens.text
                } else {
                    tokens.muted
                };
                div()
                    .id(("timeline-turn", at))
                    .test_support()
                    .aria_label(SharedString::from(turn.title()))
                    .aria_selected(current == Some(at))
                    .absolute()
                    .top_0()
                    .left(px(block.x))
                    .max_w(px(block.width.max(1.)))
                    .truncate()
                    .cursor_pointer()
                    .text_color(colour)
                    .hover(|name| name.text_color(tokens.text))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |session_view, _: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            session_view.trace.reveal(at);
                            session_view.trace.following = false;
                            cx.notify();
                        }),
                    )
                    .child(SharedString::from(name(turn, block.width)))
            })
    }

    /// The lanes: the ground under each, every turn's bars on them and the
    /// search's ticks over them, and the node chosen's extent on each lane.
    fn lanes(&self, row_h: f32, cx: &Context<SessionView>) -> LaneMarks {
        let tokens = self.tokens;
        let laid = &self.laid;
        let track_h = TRACKS.len() as f32 * row_h;

        let mut out = LaneMarks {
            track_h,
            ..LaneMarks::default()
        };
        // No turn yet: the lanes alone, across the track.
        if laid.blocks.is_empty() {
            for track in TRACKS {
                out.grounds.push(
                    div()
                        .absolute()
                        .top(px(lane_top(track, row_h)))
                        .left_0()
                        .w_full()
                        .h(px(LANE_H))
                        .rounded(px(BAR_FLOOR))
                        .bg(tokens.raised)
                        .into_any_element(),
                );
            }
        }
        for (at, (lanes, block)) in laid.lanes.iter().zip(&laid.blocks).enumerate() {
            if lanes.saved {
                out.grounds.push(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(block.x))
                        .w(px(block.width))
                        .h(px(track_h))
                        .border_1()
                        .border_dashed()
                        .border_color(tokens.hint)
                        .rounded(px(BAR_FLOOR))
                        .into_any_element(),
                );
                continue;
            }
            for track in TRACKS {
                out.grounds.push(
                    div()
                        .absolute()
                        .top(px(lane_top(track, row_h)))
                        .left(px(block.x))
                        .w(px(block.width))
                        .h(px(LANE_H))
                        .rounded(px(BAR_FLOOR))
                        .bg(tokens.raised)
                        .into_any_element(),
                );
            }
            self.turn_bars(at, *block, row_h, cx, &mut out);
        }
        out
    }

    /// Turn `at`'s bars on its lanes, its block `block`, in painting order: a bar on the pixels
    /// of one already drawn in its tone is that one.
    fn turn_bars(
        &self,
        at: usize,
        block: Block,
        row_h: f32,
        cx: &Context<SessionView>,
        out: &mut LaneMarks,
    ) {
        let lanes = &self.laid.lanes[at];
        let (tokens, chosen, stop, offset) = (self.tokens, self.chosen, self.stop, self.offset);
        let (turns, hits) = (&self.turns, &self.hits);
        let turn = turns[at].clone();
        // Bars that would land on the same pixels as one already drawn, in
        // the same tone, are that one: a long session stays as many
        // elements as the strip has pixels.
        let mut seen: HashSet<(Track, i32, i32, u8)> = HashSet::new();
        for track in TRACKS {
            for bar in lanes::painting_order(&lanes.bars, track) {
                let (from, to) = lanes.share(bar);
                let x = block.at(from);
                let width = (block.at(to) - x).max(BAR_FLOOR);
                let picked = chosen == Some(bar.node) || stop == Some(bar.node);
                let key = (
                    track,
                    x.round() as i32,
                    width.round() as i32,
                    bar.tone as u8,
                );
                if !picked && !seen.insert(key) {
                    continue;
                }
                let id = bar.node;
                let caption_turn = turn.clone();
                let mark = matches!(bar.tone, BarTone::Nudge | BarTone::Machinery);
                if picked {
                    let drawn_w = if mark { BAR_FLOOR } else { width };
                    match out.picked_at.iter_mut().find(|(on, ..)| *on == track) {
                        Some(extent) => {
                            extent.1 = extent.1.min(x);
                            extent.2 = extent.2.max(x + drawn_w);
                        }
                        None => out.picked_at.push((track, x, x + drawn_w)),
                    }
                }
                out.bars.push(
                    div()
                        .id(SharedString::from(format!(
                            "timeline-bar-{}-{}",
                            id.0, bar.began_ms
                        )))
                        .test_support()
                        .absolute()
                        .top(px(lane_top(track, row_h)))
                        .left(px(x))
                        .w(px(if mark { BAR_FLOOR } else { width }))
                        .h(px(LANE_H))
                        .rounded(px(BAR_FLOOR))
                        .bg(tone(bar.tone, &tokens))
                        .cursor_pointer()
                        .tooltip(move |window, cx| {
                            let words = caption_turn
                                .node(id)
                                .map(|node| {
                                    let caption = Caption::of(&caption_turn, node, offset);
                                    let facts = caption
                                        .facts
                                        .iter()
                                        .map(|fact| format!("{} {}", fact.name, fact.value))
                                        .collect::<Vec<_>>()
                                        .join(agent::present::FACT_SEPARATOR);
                                    if facts.is_empty() {
                                        format!("{} · {}", caption.word, caption.title)
                                    } else {
                                        format!("{} · {}\n{facts}", caption.word, caption.title)
                                    }
                                })
                                .unwrap_or_default();
                            Tooltip::new(words).build(window, cx)
                        })
                        // Chosen when let go where it was pressed; dragged,
                        // it marks a span like the ground does.
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |session_view, event: &MouseDownEvent, window, cx| {
                                cx.stop_propagation();
                                session_view.trace_takes_keys(window, cx);
                                session_view.press_strip(event.position.x.as_f32(), Some(id));
                            }),
                        )
                        .into_any_element(),
                );
                if hits.contains(&id) {
                    out.marks.push(
                        div()
                            .absolute()
                            .top(px(lane_top(TRACKS[0], row_h) - LANE_GAP))
                            .left(px(x))
                            .w(px(BAR_FLOOR))
                            .h(px(LANE_GAP - 1.))
                            .bg(tokens.warn)
                            .into_any_element(),
                    );
                }
            }
        }
    }

    /// The track: its ground, the window on it, the span marked, the bars,
    /// the search's ticks, the node chosen's rings and the pointer's line,
    /// with what a press, a move and a release on it do.
    fn track(
        &self,
        lanes: LaneMarks,
        rings: impl Iterator<Item = impl IntoElement>,
        marked: Option<(Range, f32, f32)>,
        session_view: &SessionView,
        cx: &Context<SessionView>,
    ) -> impl IntoElement {
        let (tokens, ghost, hover, laid) = (self.tokens, self.ghost, self.hover, &self.laid);
        let LaneMarks {
            track_h,
            grounds,
            bars,
            marks,
            ..
        } = lanes;
        let band = marked.map(|(_, from, width)| {
            div()
                .id("timeline-range")
                .test_support()
                .aria_label("Span marked")
                .absolute()
                .top(px(-3.))
                .h(px(track_h + 6.))
                .left(px(from))
                .w(px(width))
                .bg(tokens.accent_soft)
                .border_l_2()
                .border_r_2()
                .border_color(tokens.accent)
        });
        let line = hover.filter(|_| !ghost).map(|x| {
            div()
                .id("timeline-hover")
                .test_support()
                .absolute()
                .top(px(-3.))
                .h(px(track_h + 6.))
                .left(px(x.round()))
                .w(px(1.))
                .bg(tokens.muted)
        });
        let window = laid.window;
        let measured = session_view.trace.strip.track.clone();
        div()
            .id("timeline-track")
            .test_support()
            .relative()
            .flex_1()
            .min_w_0()
            .h(px(track_h))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|session_view, event: &MouseDownEvent, window, cx| {
                    session_view.trace_takes_keys(window, cx);
                    session_view.press_strip(event.position.x.as_f32(), None);
                }),
            )
            // A line across the lanes where the pointer is, so a call lines up
            // with the request above it.
            .on_mouse_move(cx.listener(|session_view, event: &MouseMoveEvent, _, cx| {
                let Some((left, _)) = session_view.trace.strip.track.get() else {
                    return;
                };
                let x = event.position.x.as_f32() - left;
                if session_view
                    .trace
                    .strip
                    .hover
                    .is_none_or(|at| (at - x).abs() >= 1.)
                {
                    session_view.trace.strip.hover = Some(x);
                    cx.notify();
                }
            }))
            .on_hover(cx.listener(|session_view, over: &bool, _, cx| {
                if !*over && session_view.trace.strip.hover.take().is_some() {
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    move |bounds, window, _| {
                        let at = (bounds.origin.x.as_f32(), bounds.size.width.as_f32());
                        if measured.get() != Some(at) {
                            measured.set(Some(at));
                            window.request_animation_frame();
                        }
                    },
                    |_, (), _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .children(grounds)
            .when(!ghost, |track| {
                track.child(
                    div()
                        .id("timeline-window")
                        .test_support()
                        .aria_label("In view")
                        .absolute()
                        .top(px(-3.))
                        .h(px(track_h + 6.))
                        .left(px(window.x))
                        .w(px(window.width))
                        .border_1()
                        .border_color(tokens.text)
                        .rounded(px(4.))
                        .bg(tokens.raised)
                        .cursor_grab(),
                )
            })
            .children(band)
            .children(bars)
            .children(marks)
            .children(rings)
            .children(line)
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|session_view, _, window, cx| session_view.release_strip(window, cx)),
            )
    }

    /// The span's totals over it, in the row of names: from its left, or to
    /// its right when it lies in the right half, so they stay on the strip;
    /// `×` clears it.
    fn totals_label(
        &self,
        marked: Option<(Range, f32, f32)>,
        cx: &Context<SessionView>,
    ) -> Option<impl IntoElement> {
        let (tokens, track_w, laid) = (self.tokens, self.track_w, &self.laid);
        marked.map(|(range, from, width)| {
            let words = summary(totals(&laid.lanes, range.from, range.to));
            let right_half = from + width / 2. > track_w / 2.;
            h_flex()
                .id("timeline-range-totals")
                .test_support()
                .aria_label(SharedString::from(words.clone()))
                .absolute()
                .top_0()
                .when(right_half, |label| {
                    label.right(px((track_w - from - width).max(0.)))
                })
                .when(!right_half, |label| label.left(px(from)))
                .gap(px(space::XS))
                .px(px(space::XS))
                .bg(tokens.bg)
                .text_color(tokens.text)
                .whitespace_nowrap()
                .child(SharedString::from(words))
                .child(
                    div()
                        .id("timeline-range-clear")
                        .test_support()
                        .aria_label("Clear span")
                        .cursor_pointer()
                        .text_color(tokens.muted)
                        .hover(|clear| clear.text_color(tokens.text))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|session_view, _: &MouseDownEvent, _, cx| {
                                cx.stop_propagation();
                                session_view.trace.strip.unmark();
                                cx.notify();
                            }),
                        )
                        .child("×"),
                )
        })
    }
}

/// What the lanes are drawn as at a frame: the track's height, the ground
/// under each lane, the bars, the search's ticks over them, and the node
/// chosen's extent on each lane it has bars on (one ring each).
#[derive(Default)]
struct LaneMarks {
    track_h: f32,
    grounds: Vec<AnyElement>,
    bars: Vec<AnyElement>,
    marks: Vec<AnyElement>,
    picked_at: Vec<(Track, f32, f32)>,
}

/// The top of `track`'s bar, its lane a row `row_h` tall.
fn lane_top(track: Track, row_h: f32) -> f32 {
    TRACKS.iter().position(|each| *each == track).unwrap_or(0) as f32 * row_h
        + (row_h - LANE_H) / 2.
}

/// The node chosen: a ring around its bars on each lane, 1 px clear of
/// them, so it is found at a glance on a long session.
fn rings(
    picked_at: Vec<(Track, f32, f32)>,
    row_h: f32,
    tokens: &Tokens,
) -> impl Iterator<Item = impl IntoElement> + '_ {
    picked_at.into_iter().map(move |(track, from, to)| {
        div()
            .id((
                "timeline-chosen",
                TRACKS.iter().position(|each| *each == track).unwrap_or(0),
            ))
            .test_support()
            .absolute()
            .top(px(lane_top(track, row_h) - RING_OUT))
            .left(px(from - RING_OUT))
            .w(px(to - from + 2. * RING_OUT))
            .h(px(LANE_H + 2. * RING_OUT))
            .border_2()
            .border_color(tokens.text)
            .rounded(px(BAR_FLOOR + RING_OUT))
    })
}
