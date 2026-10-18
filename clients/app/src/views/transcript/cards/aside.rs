//! The aside card (`app.md` §9.17): `Aside` and `not saved`, the question as
//! you typed it, then `Thinking`, the answer as prose or why there is none,
//! and Keep in the conversation / Dismiss.

use agent::aside::{Card, Status};
use agent::present;
use gpui_kit::assets::IconName;
use gpui_kit::component::text::TextView;
use gpui_kit::component::{h_flex, v_flex, Icon, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, relative, AnyElement, Context, FontWeight, InteractiveElement as _, IntoElement as _,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _,
};

use super::button::pill;
use crate::theme::{text_view_style, Tokens};
use crate::views::Workspace;

/// `Aside` and, on the right, what it is not.
const NOT_SAVED: &str = "not saved";

pub(super) fn card(
    card: &Card,
    t: &Tokens,
    mono: &SharedString,
    sans: &SharedString,
    still: bool,
    cx: &mut Context<Workspace>,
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
        .font_family(sans.clone())
        .text_size(px(13.))
        .line_height(px(20.))
        .text_color(t.text)
        .child(
            h_flex()
                .items_baseline()
                .justify_between()
                .gap(px(12.))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(present::ASIDE),
                )
                .child(div().text_size(px(12.)).text_color(t.hint).child(NOT_SAVED)),
        )
        .child(
            div()
                .id("aside-question")
                .test_support()
                .font_family(mono.clone())
                .text_size(px(12.5))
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
                        cx.listener(|ws, _, _, cx| ws.keep_aside(cx)),
                    ))
                })
                .child(pill(
                    "dismiss-aside",
                    "Dismiss",
                    false,
                    &t,
                    cx.listener(|ws, _, _, cx| ws.dismiss_aside(cx)),
                )),
        )
        .into_any_element()
}

/// The answer, or `Thinking`, or why there is none.
fn body(card: &Card, t: &Tokens, still: bool, cx: &mut Context<Workspace>) -> AnyElement {
    let t = *t;
    match &card.status {
        Status::Waiting => h_flex()
            .id("aside-thinking")
            .test_support()
            .gap(px(8.))
            .text_color(t.muted)
            .child(
                Icon::new(IconName::LoaderCircle)
                    .small()
                    .text_color(t.accent),
            )
            .child(if still { "Thinking" } else { "Thinking…" })
            .into_any_element(),
        Status::Answered(answer) => div()
            .id("aside-answer")
            .test_support()
            .text_size(px(14.))
            .line_height(relative(1.6))
            .child(
                TextView::markdown(
                    SharedString::from(format!("aside-{}", card.id)),
                    SharedString::from(answer.clone()),
                )
                .style(text_view_style(cx))
                .selectable(true),
            )
            .into_any_element(),
        Status::Failed(reason) => h_flex()
            .id("aside-failed")
            .test_support()
            .gap(px(8.))
            .text_color(t.muted)
            .child(Icon::new(IconName::CircleX).small().text_color(t.err))
            .child(reason.clone())
            .into_any_element(),
    }
}
