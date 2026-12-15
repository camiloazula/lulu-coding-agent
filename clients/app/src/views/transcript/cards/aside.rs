//! The aside card (`app.md` §9.17): `Aside` and `not saved`, the question as
//! you typed it, then `Thinking`, the answer as prose or why there is none,
//! and Keep in the conversation / Dismiss.

use agent::aside::{AsideStatus, Card};
use agent::present;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _,
};

use super::card_button::pill;
use crate::icons::Glyph;
use crate::theme::{text_view_style, TextRole, Tokens, Type as _};
use crate::views::SessionView;

/// `Aside` and, on the right, what it is not.
const NOT_SAVED: &str = "not saved";

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn card(
    card: &Card,
    t: &Tokens,
    still: bool,
    cx: &mut Context<SessionView>,
) -> AnyElement {
    let t = *t;
    let answered = card.answer().is_some();
    v_flex()
        .id("aside-card")
        .test_support()
        .gap(px(10.))
        .aria_label(present::ASIDE)
        .px(px(14.))
        .py(px(12.))
        .bg(t.surface)
        .border_1()
        .border_color(t.line)
        .rounded(px(10.))
        .slot(TextRole::Ui, &t)
        .text_color(t.text)
        .child(
            h_flex()
                .items_baseline()
                .justify_between()
                .gap(px(12.))
                .child(div().strong().child(present::ASIDE))
                .child(
                    div()
                        .slot(TextRole::Meta, &t)
                        .text_color(t.hint)
                        .child(NOT_SAVED),
                ),
        )
        .child(
            div()
                .id("aside-question")
                .test_support()
                .slot(TextRole::Body, &t)
                .text_color(t.muted)
                .child(card.question.replace('\n', " ")),
        )
        .child(body(card, &t, still, cx))
        .child(
            h_flex()
                .gap(px(8.))
                .when(answered, |row| {
                    row.child(pill(
                        "keep-aside",
                        "Keep in the conversation",
                        false,
                        &t,
                        cx.listener(|session_view, _, _, cx| session_view.keep_aside(cx)),
                    ))
                })
                .child(pill(
                    "dismiss-aside",
                    "Dismiss",
                    false,
                    &t,
                    cx.listener(|session_view, _, _, cx| session_view.dismiss_aside(cx)),
                )),
        )
        .into_any_element()
}

/// The answer, or `Thinking`, or why there is none.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn body(card: &Card, t: &Tokens, still: bool, cx: &mut Context<SessionView>) -> AnyElement {
    let t = *t;
    match &card.status {
        AsideStatus::Waiting => h_flex()
            .id("aside-thinking")
            .test_support()
            .gap(px(8.))
            .text_color(t.muted)
            .child(Glyph::Running.icon(&t))
            .child(if still { "Thinking" } else { "Thinking…" })
            .into_any_element(),
        AsideStatus::Answered(answer) => div()
            .id("aside-answer")
            .test_support()
            .slot(TextRole::Body, &t)
            .child(
                TextView::markdown(
                    SharedString::from(format!("aside-{}", card.id)),
                    SharedString::from(answer.clone()),
                )
                .style(text_view_style(cx))
                .selectable(true),
            )
            .into_any_element(),
        AsideStatus::Failed(reason) => h_flex()
            .id("aside-failed")
            .test_support()
            .gap(px(8.))
            .text_color(t.muted)
            .child(Glyph::Failed.icon(&t))
            .child(reason.clone())
            .into_any_element(),
    }
}
