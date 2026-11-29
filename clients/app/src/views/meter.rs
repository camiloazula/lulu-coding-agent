//! The context meter's card (`app.md` §9.21): over the meter while the
//! pointer is on it, its right edge on the meter's. A `surface` card with a
//! `line` border and the menus' shadow: `15% of context used` and `~39.1K /
//! 262K` on one row, a thin bar of the next request's parts on the track,
//! and a row for each part, its swatch, its name and its count. It only
//! reads; a press on the meter opens the inspector (§9.19). What it says is
//! `meter::Card`.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    anchored, deferred, div, point, px, relative, AnyElement, BoxShadow, Context,
    InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _,
    TestSupportExt as _,
};

use super::Workspace;
use crate::meter::Card;
use crate::theme::{tokens, Slot, Tokens, Type as _};

/// The card's width.
pub(super) const WIDTH: f32 = 300.;
/// How far above the meter it opens.
const GAP: f32 = 6.;
/// The bar's height.
const BAR: f32 = 4.;

impl Workspace {
    /// Whether the meter's card is up: the pointer is on the meter, and no
    /// popover or the inspector is open over it.
    #[must_use]
    pub fn meter_card_open(&self) -> bool {
        self.composer.meter_hovered && self.composer.open.is_none() && !self.inspector_open()
    }

    /// What the meter's card says now.
    #[must_use]
    pub fn meter_card(&self) -> Card {
        Card::of(&self.facts)
    }
}

/// The card, while it is up.
pub(super) fn render(ws: &Workspace, cx: &mut Context<Workspace>) -> Option<AnyElement> {
    if !ws.meter_card_open() {
        return None;
    }
    let meter = ws.composer.fact_bounds.borrow().get("meter").copied()?;
    let t = *tokens(cx);
    let card = ws.meter_card();
    let panel = v_flex()
        .id("meter-card")
        .test_support()
        .w(px(WIDTH))
        .p(px(14.))
        .gap(px(12.))
        .rounded(px(10.))
        .border_1()
        .border_color(t.line)
        .bg(t.surface)
        .shadow(vec![BoxShadow {
            color: t.shadow,
            offset: point(px(0.), px(10.)),
            blur_radius: px(30.),
            spread_radius: px(0.),
            inset: false,
        }])
        .slot(Slot::Ui, &t)
        .child(head(&card, &t))
        .child(bar(&card, &t))
        .child(rows(&card, &t));
    Some(
        deferred(
            anchored()
                .position(point(meter.right(), meter.top() - px(GAP)))
                .anchor(gpui_kit::Anchor::BottomRight)
                .child(panel),
        )
        .with_priority(1)
        .into_any_element(),
    )
}

/// `15% of context used`, the percent strong and the words muted, and the
/// used count of the window on the right. An unknown window has no percent:
/// the count takes its place.
fn head(card: &Card, t: &Tokens) -> impl IntoElement {
    let (figure, right) = match card.percent {
        Some(percent) => (format!("{percent}%"), card.used.clone()),
        None => (card.used.clone(), String::new()),
    };
    h_flex()
        .id("meter-card-head")
        .test_support()
        .gap(px(8.))
        .child(
            h_flex()
                .flex_1()
                .min_w_0()
                .gap(px(6.))
                .child(
                    div()
                        .id("meter-card-percent")
                        .test_support()
                        .strong()
                        .text_color(if card.warn { t.warn } else { t.text })
                        .child(figure),
                )
                .child(
                    div()
                        .text_color(t.muted)
                        .child(agent::present::OF_CONTEXT_USED),
                ),
        )
        .child(
            div()
                .id("meter-card-used")
                .test_support()
                .flex_none()
                .text_color(t.text)
                .child(right),
        )
}

/// The thin bar: each part its share of the window in its colour, from the
/// left, on the `raised` track.
fn bar(card: &Card, t: &Tokens) -> impl IntoElement {
    h_flex()
        .id("meter-card-bar")
        .test_support()
        .w_full()
        .h(px(BAR))
        .gap(px(2.))
        .rounded(px(BAR / 2.))
        .overflow_hidden()
        .bg(t.raised)
        .children(
            card.parts
                .iter()
                .enumerate()
                .filter(|(_, part)| part.share > 0.)
                .map(|(index, part)| {
                    div()
                        .id(SharedString::from(format!("meter-card-bar-{index}")))
                        .test_support()
                        .flex_none()
                        .h_full()
                        .w(relative(part.share))
                        .rounded(px(BAR / 2.))
                        .bg(t.of(part.role))
                }),
        )
}

/// A row for each part: its swatch, its name, and its count on the right.
fn rows(card: &Card, t: &Tokens) -> impl IntoElement {
    v_flex()
        .id("meter-card-rows")
        .test_support()
        .gap(px(8.))
        .children(card.parts.iter().enumerate().map(|(index, part)| {
            h_flex()
                .id(SharedString::from(format!("meter-card-row-{index}")))
                .test_support()
                .gap(px(8.))
                .items_center()
                .child(
                    div()
                        .flex_none()
                        .size(px(10.))
                        .rounded(px(2.))
                        .bg(t.of(part.role)),
                )
                .child(div().flex_1().text_color(t.text).child(part.label))
                .child(
                    div()
                        .id(SharedString::from(format!("meter-card-tokens-{index}")))
                        .test_support()
                        .flex_none()
                        .text_color(t.text)
                        .child(part.tokens.clone()),
                )
        }))
}
