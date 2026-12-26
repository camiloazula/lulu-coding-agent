//! The transcript's virtual list: GPUI's `list` over a
//! `ListState` the transcript owns, which follows its tail while the reader
//! is at the end, fades at its foot and offers a way back to the end once
//! they scrolled up.
//!
//! It is gpui-kit's `MessageScroller` drawn here so that the transcript can
//! hold the reader's place ([`ScrollerState::hold`]): a click that unfolds a
//! row at the end of the conversation leaves that row where it was, and the
//! rows it adds grow below it, where the library's list would take the view
//! to the new end.

use std::ops::Range;
use std::time::Duration;

use gpui_kit::base::motion::{transition, Transition};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::scroll::{ScrollableElement as _, ScrollableMask};
use gpui_kit::component::Disableable as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, list, px, rems, AnyElement, App, Axis, Context, ElementId, Entity, FollowMode,
    InteractiveElement as _, IntoElement, ListAlignment, ListOffset, ListState, ParentElement as _,
    RenderOnce, Role, StatefulInteractiveElement as _, Styled as _, Window,
};

use crate::icons::Chrome;
use crate::theme::Tokens;

/// How far past the view rows are measured, so a scroll finds them ready.
const OVERDRAW: f32 = 400.;
/// How long the way back and the foot's fade take to come and go.
const SHOW: Duration = Duration::from_millis(200);

/// The list's place: which rows it knows, where the reader is, and whether
/// it follows the end.
pub struct ScrollerState {
    list: ListState,
}

impl ScrollerState {
    /// A list of `count` rows that follows its end.
    pub fn new(count: usize, cx: &mut Context<Self>) -> Self {
        let list = ListState::new(count, ListAlignment::Top, px(OVERDRAW));
        list.set_follow_mode(FollowMode::Tail);
        let weak = cx.weak_entity();
        // A scroll draws again, so the way back comes and goes; deferred, as
        // the list holds its own state while it reports the scroll.
        list.set_scroll_handler(move |_, _, cx| {
            let weak = weak.clone();
            cx.defer(move |cx| {
                let _ = weak.update(cx, |_, cx| cx.notify());
            });
        });
        Self { list }
    }

    /// How many rows the list knows.
    pub fn item_count(&self) -> usize {
        self.list.item_count()
    }

    /// Whether the reader scrolled away from the end.
    pub fn is_scrolled_up(&self) -> bool {
        self.list.max_offset_for_scrollbar().y > px(0.)
            && !self.list.is_following_tail()
            && !self.list.is_scrolled_to_end().unwrap_or(false)
    }

    /// Whether the list follows its end.
    pub fn is_following_tail(&self) -> bool {
        self.list.is_following_tail()
    }

    /// Keep the reader where they are: what changes next leaves the rows in
    /// view in place instead of taking the view to the end. The list follows
    /// the end again once the reader is back at it.
    pub fn hold(&mut self) {
        // While it follows the end the list never uses up the offset a
        // remeasure kept for the top row: anchored where the reader is now,
        // the next layout cannot throw them back to it.
        if self.list.is_following_tail() {
            self.list.scroll_to(self.list.logical_scroll_top());
        }
        self.list.pause_following_tail();
    }

    /// The rows `old` are now `count` new rows.
    pub fn splice(&mut self, old: Range<usize>, count: usize, cx: &mut Context<Self>) {
        if old.start <= old.end && old.end <= self.list.item_count() {
            self.list.splice(old, count);
            cx.notify();
        }
    }

    /// Measure every row again, keeping the reader's place in the row at
    /// the top in proportion.
    pub fn remeasure(&mut self, cx: &mut Context<Self>) {
        self.list.remeasure();
        cx.notify();
    }

    /// Measure the rows `range` again, keeping the reader's place.
    pub fn remeasure_items(&mut self, range: Range<usize>, cx: &mut Context<Self>) {
        if range.start <= range.end && range.end <= self.list.item_count() {
            self.list.remeasure_items(range);
            cx.notify();
        }
    }

    /// Put row `index` at the top of the view.
    pub fn scroll_to_item(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.list.item_count() {
            self.list.scroll_to(ListOffset {
                item_ix: index,
                offset_in_item: px(0.),
            });
            cx.notify();
        }
    }

    /// Where the reader is: the row at the top of the view and how far into
    /// it.
    pub fn spot(&self) -> (usize, f32) {
        let top = self.list.logical_scroll_top();
        (top.item_ix, top.offset_in_item.as_f32())
    }

    /// The rows in view, at most `most` of them, each with its top and its
    /// bottom in the window, and the view's own top and bottom: read from
    /// where the reader is and the heights the list has measured, never by
    /// measuring a row.
    pub fn in_view(&self, most: usize) -> (Vec<(usize, f32, f32)>, f32, f32) {
        let view = self.list.viewport_bounds();
        let (top, bottom) = (view.top().as_f32(), view.bottom().as_f32());
        let first = self.list.logical_scroll_top().item_ix;
        let mut rows = Vec::new();
        for at in first..self.list.item_count().min(first + most) {
            let Some(row) = self.list.bounds_for_item(at) else {
                break;
            };
            if row.top().as_f32() >= bottom {
                break;
            }
            rows.push((at, row.top().as_f32(), row.bottom().as_f32()));
        }
        (rows, top, bottom)
    }

    /// Show the end and follow it again.
    pub fn scroll_to_end(&mut self, cx: &mut Context<Self>) {
        self.list.set_follow_mode(FollowMode::Tail);
        self.list.scroll_to_end();
        cx.notify();
    }
}

/// What draws row `index` of the list.
type DrawRow = Box<dyn FnMut(usize, &mut Window, &mut App) -> AnyElement>;

/// The list drawn: each row from `row`, `side` px in from its left edge and
/// `gutter` px from its right, the list `top` and `foot` px in from its
/// ends.
#[derive(IntoElement)]
pub(super) struct Scroller {
    id: ElementId,
    state: Entity<ScrollerState>,
    row: DrawRow,
    tokens: Tokens,
    side: f32,
    gutter: f32,
    top: f32,
    foot: f32,
}

impl Scroller {
    pub(super) fn new(
        id: impl Into<ElementId>,
        state: Entity<ScrollerState>,
        tokens: &Tokens,
        row: impl FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            state,
            row: Box::new(row),
            tokens: *tokens,
            side: 0.,
            gutter: 0.,
            top: 0.,
            foot: 0.,
        }
    }

    /// The space at the left of every row, and at its right.
    pub(super) fn sides(mut self, side: f32, gutter: f32) -> Self {
        self.side = side;
        self.gutter = gutter;
        self
    }

    /// The space above the first row and below the last.
    pub(super) fn ends(mut self, top: f32, foot: f32) -> Self {
        self.top = top;
        self.foot = foot;
        self
    }
}

impl RenderOnce for Scroller {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let tokens = self.tokens;
        let (state, scrolled_up) = {
            let scroller = self.state.read(cx);
            (scroller.list.clone(), scroller.is_scrolled_up())
        };
        let shown = transition(
            (id.clone(), "scrolled-up"),
            if scrolled_up { 1. } else { 0. },
            Transition::new(SHOW),
            window,
            cx,
        );
        let (side, gutter) = (self.side, self.gutter);
        let mut row = self.row;
        let rows = list(state.clone(), move |index, window, cx| {
            div()
                .w_full()
                .min_w_0()
                .pl(px(side))
                .pr(px(gutter))
                .child(row(index, window, cx))
                .into_any_element()
        })
        .size_full()
        .min_h_0()
        .pt(px(self.top))
        .pb(px(self.foot));
        let viewport = div()
            .id((id.clone(), "viewport"))
            .role(Role::Log)
            .size_full()
            .min_h_0()
            .min_w_0()
            .child(rows)
            // At the end nothing is cut off below, so the fade shows only
            // while the reader is above it.
            .when(shown > 0., |viewport| {
                viewport.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom_0()
                        .h(rems(3.))
                        .bg(tokens.fade_down(shown)),
                )
            })
            .vertical_scrollbar(&state);
        let back = self.state.clone();
        div()
            .id(id.clone())
            .relative()
            .size_full()
            .min_h_0()
            .overflow_hidden()
            .child(viewport)
            // A wheel turned over the list scrolls the list, never what holds
            // it, except at its ends.
            .child(ScrollableMask::new(Axis::Vertical, &state).id(id.clone()))
            .when(shown > 0., |list| {
                list.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(rems(0.5 + shown * 0.5))
                        .flex()
                        .justify_center()
                        .child(
                            Button::new((id, "jump-to-latest"))
                                .secondary()
                                .icon(Chrome::Latest.icon())
                                .tooltip("Jump to latest")
                                .rounded_full()
                                .border_1()
                                .border_color(tokens.line)
                                .bg(tokens.bg)
                                .text_color(tokens.text)
                                .on_click(move |_, _, cx| {
                                    back.update(cx, ScrollerState::scroll_to_end);
                                })
                                .when(!scrolled_up, |button| button.disabled(true)),
                        ),
                )
            })
    }
}
