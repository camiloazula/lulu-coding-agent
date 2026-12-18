//! The close ask's card: centred in the window on the scrim every overlay
//! has, its title, its words and its two buttons.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, point, px, AnyElement, BoxShadow, Context, InteractiveElement as _, IntoElement,
    MouseDownEvent, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window,
};

use super::Ask;
use crate::icons::Glyph;
use crate::theme::{tokens, TextRole, Tokens, Type as _};
use crate::views::composer::popover::{overlay, PanelAnchor};
use crate::views::shell::Shell;
use crate::views::transcript::pill;

/// The card's width.
const WIDTH: f32 = 440.;

/// The card, centred in the window on the scrim every overlay has; a press
/// on the scrim keeps, as `esc` does.
pub(in crate::views::shell) fn render(
    shell: &Shell,
    window: &Window,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let ask = shell.closing.ask().cloned()?;
    let tokens = *tokens(cx);
    let entity = cx.entity();
    let (yes, no) = (entity.clone(), entity);
    Some(overlay(
        "close-ask",
        PanelAnchor::Centre,
        card(&ask, &tokens, yes, no),
        &tokens,
        window,
        cx.listener(|shell, _: &MouseDownEvent, window, cx| shell.answer_close(false, window, cx)),
    ))
}

fn card(
    ask: &Ask,
    tokens: &Tokens,
    yes: gpui_kit::Entity<Shell>,
    no: gpui_kit::Entity<Shell>,
) -> impl IntoElement {
    let paint = Glyph::Waiting.paint(tokens);
    v_flex()
        .id("close-ask")
        .test_support()
        .occlude()
        .w(px(WIDTH))
        .gap(px(8.))
        .px(px(14.))
        .py(px(12.))
        .rounded(px(10.))
        .border_1()
        .border_color(tokens.warn)
        .bg(tokens.surface)
        .shadow(vec![BoxShadow {
            color: tokens.shadow,
            offset: point(px(0.), px(16.)),
            blur_radius: px(40.),
            spread_radius: px(0.),
            inset: false,
        }])
        .child(
            h_flex()
                .gap(px(8.))
                .items_center()
                .slot(TextRole::Ui, tokens)
                .strong()
                .text_color(paint)
                .child(Glyph::Waiting.icon(tokens))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(ask.title.clone())),
                ),
        )
        .child(
            div()
                .slot(TextRole::Ui, tokens)
                .text_color(tokens.muted)
                .child(SharedString::from(ask.body.clone())),
        )
        .child(
            h_flex()
                .gap(px(8.))
                .items_center()
                .child(pill("close-ask-yes", ask.yes, true, tokens, {
                    move |_, window, app| {
                        yes.update(app, |shell, cx| shell.answer_close(true, window, cx));
                    }
                }))
                .child(pill("close-ask-no", ask.no, false, tokens, {
                    move |_, window, app| {
                        no.update(app, |shell, cx| shell.answer_close(false, window, cx));
                    }
                })),
        )
}
