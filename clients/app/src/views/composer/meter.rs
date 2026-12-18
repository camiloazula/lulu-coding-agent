//! The context meter's card (`app.md` §9.19): a press on the meter, or
//! `/context`, opens it over the meter, its right edge on the meter's. A
//! `surface` card with a `line` border and the menus' shadow: `15% of
//! context used` and `~39.1K / 262K` on one row, a thin bar of the next
//! request's parts on the track, and a row for each part, its swatch, its
//! name and its count, then a rule and `Context details…` behind the gear,
//! which closes the card and opens Settings on the Context page. It never
//! takes the keyboard: `esc`, `⌘W`, a press outside it or a second press on
//! the meter closes it. What it says is `meter::Card`. `/compact` is here
//! too: it is the meter's command.

use std::future::Future;

use agent::{AgentOp, CompactError};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    anchored, deferred, div, point, px, relative, AnyElement, App, BoxShadow, Context,
    InteractiveElement as _, IntoElement, MouseDownEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::popover::Side;
use crate::bridge::AskError;
use crate::icons::Chrome;
use crate::nav_sections::NavSection;
use crate::request_parts::Card;
use crate::theme::{space, tokens, TextRole, Tokens, Type as _};
use crate::views::{settings, Link, SessionView};

/// The card's width.
pub(in crate::views) const WIDTH: f32 = 300.;
/// How far above the meter it opens (under it, where the composer is not at
/// the bottom of the window and there is no room above).
const GAP: f32 = 6.;
/// About how tall the card is, to tell which side of the meter has room for it:
/// above, as always, unless that would cut it and there is more room under.
const TALL: f32 = 200.;
/// The room the card keeps from the window's edges.
const MARGIN: f32 = 8.;
/// The card's inset, its parts' and the rule's.
const INSET: f32 = 14.;
/// The footer row's inset from the card's edges, a menu's padding, so its
/// highlight sits as a menu item's does and its gear lines up with the parts.
const FOOT: f32 = 5.;
/// The bar's height.
const BAR: f32 = 4.;
/// What the card's bar and its segments are named by (`{BAR_ID}-0`).
const BAR_ID: &str = "meter-card-bar";

/// The meter's card: whether it is open, and whether the press that closed
/// it landed on the meter.
#[derive(Default)]
pub(in crate::views) struct MeterCard {
    /// The card is open (`views::composer::meter`).
    open: bool,
    /// A press outside the card that closed it landed on the meter: that
    /// press's click does not open it again at once.
    shut_by_press: bool,
}

impl MeterCard {
    /// Whether the card is open.
    pub(in crate::views) const fn is_open(&self) -> bool {
        self.open
    }

    /// The card opens.
    pub(in crate::views) const fn open(&mut self) {
        self.open = true;
    }

    /// The card closes; whether it was open.
    pub(in crate::views) const fn close(&mut self) -> bool {
        std::mem::replace(&mut self.open, false)
    }

    /// The press that closed the card landed on the meter (`on`), or not.
    pub(in crate::views) const fn shut_by(&mut self, on: bool) {
        self.shut_by_press = on;
    }

    /// Whether the press that closed the card landed on the meter; asked
    /// once.
    pub(in crate::views) const fn take_shut_by_press(&mut self) -> bool {
        std::mem::replace(&mut self.shut_by_press, false)
    }
}

/// Why a compaction the window asked for did not happen. Its `Display` is
/// the sentence the caller shows.
#[derive(Debug, thiserror::Error)]
pub enum CompactRefusal {
    /// No agent is behind the window.
    #[error("{}", agent::present::COMPACT_UNAVAILABLE)]
    Unavailable,
    /// The agent refused, in its words made a sentence.
    #[error("{}", agent::present::sentence(&.0.to_string()))]
    Refused(CompactError),
    /// The agent could not be asked, in the words of why, made a sentence.
    #[error("{}", agent::present::sentence(&.0.to_string()))]
    Unasked(AskError),
}

/// Send the op `make` builds with a reply channel, and wait for the reply.
fn ask<T: Send + 'static>(
    link: &Link,
    make: impl FnOnce(tokio::sync::oneshot::Sender<T>) -> AgentOp + Send + 'static,
) -> impl Future<Output = Result<T, AskError>> + Send + 'static {
    let op_tx = link.op_tx.clone();
    let asked = link.bridge.run(async move {
        let (reply, answer) = tokio::sync::oneshot::channel();
        op_tx
            .send(make(reply))
            .await
            .map_err(|_| AskError::Stopped)?;
        answer.await.map_err(|_| AskError::ReplyDropped)
    });
    async move { asked.await.map_err(AskError::Bridge)? }
}

impl SessionView {
    /// Whether the meter's card is open.
    #[must_use]
    pub fn meter_card_open(&self) -> bool {
        self.composer.meter.is_open()
    }

    /// What the meter's card says now.
    #[must_use]
    pub fn meter_card(&self) -> Card {
        Card::of(&self.facts)
    }

    /// Open the card over the meter (a press on it, `/context`). It is one
    /// of the overlays: the others close. The text has the keyboard, so `esc`
    /// and `⌘W` reach the ladder that closes it.
    pub fn open_meter_card(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popover_keeping_focus(cx);
        self.composer_takes_keyboard(window, cx);
        self.composer.esc_armed = None;
        self.composer.meter.open();
        cx.notify();
    }

    /// What the Settings sheet and the palette know of the session in front,
    /// for the rows drawn only for one: its model counts only with a session.
    #[must_use]
    pub fn settings_front(&self) -> settings::index::FrontSession {
        let session = self.current.is_some();
        settings::index::FrontSession {
            session,
            model: session && self.facts.model_ref().is_some(),
        }
    }

    /// The config the session in front runs on: the user's file with its own
    /// folder's project config over it (`Saver::config_of`); the tray's
    /// facts' with no agent behind the window.
    #[must_use]
    pub fn session_config(&self) -> agent::Config {
        self.link.as_ref().map_or_else(
            || self.facts.config().clone(),
            |link| link.saver.config_of(&link.op_tx),
        )
    }

    /// A press on `Context details…`: the card goes and Settings opens on the
    /// Context page.
    pub fn open_context_details(&mut self, cx: &mut Context<Self>) {
        self.close_meter_card(cx);
        settings::open(settings::Show::section(NavSection::Context), cx);
    }

    /// Take the card away.
    pub(in crate::views) fn close_meter_card(&mut self, cx: &mut Context<Self>) {
        if self.composer.meter.close() {
            cx.notify();
        }
    }

    /// A press on the meter: open the card, or close it when it is open. A
    /// press that closed it from outside is the same press: it opens nothing.
    pub(in crate::views) fn toggle_meter_card(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composer.meter.take_shut_by_press() {
            return;
        }
        if self.meter_card_open() {
            self.close_meter_card(cx);
        } else {
            self.open_meter_card(window, cx);
        }
    }

    /// Compact now, `/compact`: the conversation saved under the session is
    /// summarised in the store; the transcript gets its `Compacted` notice,
    /// and the meter its new count, from the agent's events. A refusal is a
    /// notice above the conversation.
    pub fn compact_now(&mut self, cx: &mut Context<Self>) {
        let this = cx.weak_entity();
        self.compact_then(cx, move |outcome, app| {
            if let Err(why) = outcome {
                let _ = this.update(app, |session_view, cx| {
                    session_view.notice(why.to_string(), cx);
                });
            }
        });
    }

    /// Compact the conversation, and `done` is told how it ended once it has:
    /// the messages before and after, or the refusal in the SDK's words. It
    /// is the only place the outcome is said: the caller says it, as the
    /// composer's `/compact` does with a notice and the context page of
    /// Settings with its status line. `done` never runs inside this call (the
    /// caller may be inside an update of its own).
    pub fn compact_then(
        &mut self,
        cx: &mut Context<Self>,
        done: impl FnOnce(Result<(usize, usize), CompactRefusal>, &mut App) + 'static,
    ) {
        let Some(link) = self.link.clone() else {
            cx.defer(move |app| done(Err(CompactRefusal::Unavailable), app));
            return;
        };
        let session_id = self.current.clone().unwrap_or_default();
        let asked = ask(&link, move |reply| AgentOp::Compact { session_id, reply });
        cx.spawn(async move |_, cx| {
            let outcome = match asked.await {
                Ok(Ok(sizes)) => Ok(sizes),
                Ok(Err(error)) => Err(CompactRefusal::Refused(error)),
                Err(why) => Err(CompactRefusal::Unasked(why)),
            };
            cx.update(|app| done(outcome, app));
        })
        .detach();
    }
}

/// The card, while it is open.
pub(in crate::views) fn render(
    session_view: &SessionView,
    window: &Window,
    cx: &mut Context<SessionView>,
) -> Option<AnyElement> {
    if !session_view.meter_card_open() {
        return None;
    }
    let meter = session_view
        .composer
        .fact_bounds
        .borrow()
        .get("meter")
        .copied()?;
    let tokens = *tokens(cx);
    let card = session_view.meter_card();
    let panel = v_flex()
        .id("meter-card")
        .test_support()
        .w(px(WIDTH))
        .pb(px(FOOT))
        .rounded(px(10.))
        .border_1()
        .border_color(tokens.line)
        .bg(tokens.surface)
        .shadow(vec![BoxShadow {
            color: tokens.shadow,
            offset: point(px(0.), px(10.)),
            blur_radius: px(30.),
            spread_radius: px(0.),
            inset: false,
        }])
        .occlude()
        .slot(TextRole::Ui, &tokens)
        .child(
            v_flex()
                .p(px(INSET))
                .gap(px(12.))
                .child(head(&card, &tokens))
                .child(bar(&card, &tokens, BAR_ID))
                .child(rows(&card, &tokens)),
        )
        .child(details(&card, &tokens, cx))
        // A press outside closes it; when that press is on the meter, the
        // meter's click does not open it again.
        .on_mouse_down_out(
            cx.listener(move |session_view, event: &MouseDownEvent, _, cx| {
                session_view
                    .composer
                    .meter
                    .shut_by(meter.contains(&event.position));
                session_view.close_meter_card(cx);
            }),
        );
    let above = meter.top().as_f32() - GAP - MARGIN;
    let below = window.viewport_size().height.as_f32() - meter.bottom().as_f32() - GAP - MARGIN;
    let side = Side::of(above, below, TALL);
    let y = match side {
        Side::Above => meter.top() - px(GAP),
        Side::Below => meter.bottom() + px(GAP),
    };
    Some(
        deferred(
            anchored()
                .position(point(meter.right(), y))
                .anchor(side.anchor(gpui_kit::Anchor::BottomRight))
                .child(panel),
        )
        .with_priority(1)
        .into_any_element(),
    )
}

/// `15% of context used`, the percent strong and the words muted, and the
/// used count of the window on the right. An unknown window has no percent:
/// the count takes its place.
fn head(card: &Card, tokens: &Tokens) -> impl IntoElement {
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
                        .text_color(if card.warn { tokens.warn } else { tokens.text })
                        .child(figure),
                )
                .child(
                    div()
                        .text_color(tokens.muted)
                        .child(agent::present::OF_CONTEXT_USED),
                ),
        )
        .child(
            div()
                .id("meter-card-used")
                .test_support()
                .flex_none()
                .text_color(tokens.text)
                .child(right),
        )
}

/// The thin bar: each part its share of the window in its colour, from the
/// left, on the `raised` track. The Context page draws the same bar under
/// ids of its own (`id`).
pub(in crate::views) fn bar(card: &Card, tokens: &Tokens, id: &'static str) -> impl IntoElement {
    h_flex()
        .id(id)
        .test_support()
        .flex_none()
        .w_full()
        .h(px(BAR))
        .gap(px(2.))
        .rounded(px(BAR / 2.))
        .overflow_hidden()
        .bg(tokens.raised)
        .children(
            card.parts
                .iter()
                .enumerate()
                .filter(|(_, part)| part.share > 0.)
                .map(|(index, part)| {
                    div()
                        .id(SharedString::from(format!("{id}-{index}")))
                        .test_support()
                        .flex_none()
                        .h_full()
                        .w(relative(part.share))
                        .rounded(px(BAR / 2.))
                        .bg(tokens.of(part.role))
                }),
        )
}

/// The footer: a rule, and `Context details…` behind the gear in `hint`,
/// `raised` under the pointer, as the provider menu's `Providers…` is (§9.12),
/// inset `FOOT` from the card's sides and foot as a menu item is.
fn details(card: &Card, tokens: &Tokens, cx: &mut Context<SessionView>) -> impl IntoElement {
    let raised = tokens.raised;
    v_flex()
        .id("meter-card-footer")
        .test_support()
        .px(px(FOOT))
        .gap(px(FOOT))
        .child(
            div()
                .flex_none()
                .h(px(1.))
                .mx(px(INSET - FOOT))
                .bg(tokens.line),
        )
        .child(
            h_flex()
                .id("meter-card-details")
                .test_support()
                .aria_label(card.details)
                .min_h(px(space::row(tokens.size)))
                .px(px(INSET - FOOT))
                .gap(px(8.))
                .items_center()
                .rounded(px(5.))
                .text_color(tokens.hint)
                .cursor_pointer()
                .hover(move |row| row.bg(raised))
                .child(
                    div()
                        .id("meter-card-details-gear")
                        .test_support()
                        .flex()
                        .child(Chrome::Settings.painted(tokens.hint)),
                )
                .child(div().min_w_0().truncate().child(card.details))
                .on_click(
                    cx.listener(|session_view, _, _, cx| session_view.open_context_details(cx)),
                ),
        )
}

/// A row for each part: its swatch, its name, and its count on the right.
fn rows(card: &Card, tokens: &Tokens) -> impl IntoElement {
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
                        .bg(tokens.of(part.role)),
                )
                .child(div().flex_1().text_color(tokens.text).child(part.label))
                .child(
                    div()
                        .id(SharedString::from(format!("meter-card-tokens-{index}")))
                        .test_support()
                        .flex_none()
                        .text_color(tokens.text)
                        .child(part.tokens.clone()),
                )
        }))
}
