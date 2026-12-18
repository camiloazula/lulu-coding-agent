//! An image of the conversation, opened in the pane (`app.md` §14): what a
//! click on a thumbnail in the transcript shows. A rule with its words and
//! the image under it, whole, as large as the pane allows; it is decoded off
//! the window's thread, at the size the pane shows, and a box says so until
//! it is.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, img, px, AnyElement, Context, InteractiveElement as _, IntoElement as _, ObjectFit,
    ParentElement as _, StatefulInteractiveElement as _, Styled as _, StyledImage as _,
    TestSupportExt as _,
};

use crate::pictures::{CachedPicture, Picture, PictureSize};
use crate::theme::{self, Tokens, Type as _};
use crate::views::SessionView;

/// The image, asked of the conversation's pictures at the size the pane
/// shows it: decoded, decoding (asking starts it) or failed. The frame's
/// write; the tab draws what it gave.
pub(super) fn show(
    session_view: &SessionView,
    picture: &Picture,
    cx: &mut Context<SessionView>,
) -> CachedPicture {
    session_view
        .transcript
        .pictures()
        .clone()
        .update(cx, |pictures, cx| {
            pictures.show(picture, PictureSize::Full, cx)
        })
}

/// The tab's body while an image is open.
pub(super) fn tab(picture: &Picture, slot: CachedPicture, tokens: &Tokens) -> AnyElement {
    let tokens = *tokens;
    let (state, shown): (String, AnyElement) = match slot {
        CachedPicture::Ready(decoded) => (
            format!("{}×{}", decoded.width, decoded.height),
            img(decoded.image)
                .max_w_full()
                .max_h_full()
                .object_fit(ObjectFit::ScaleDown)
                .into_any_element(),
        ),
        CachedPicture::Decoding => (
            "decoding".to_string(),
            div()
                .text_color(tokens.muted)
                .child("Decoding…")
                .into_any_element(),
        ),
        CachedPicture::Failed(why) => (
            why.clone(),
            div()
                .text_color(tokens.err)
                .child(format!("This image can't be shown: {why}"))
                .into_any_element(),
        ),
    };
    let meta = match &state[..] {
        words if words.contains('×') => {
            format!("{} · {words} · {}", picture.format(), picture.size_words())
        }
        _ => format!("{} · {}", picture.format(), picture.size_words()),
    };
    v_flex()
        .flex_1()
        .min_h_0()
        .child(
            h_flex()
                .id("pane-head")
                .test_support()
                .aria_label("Image")
                .aria_value(meta.clone())
                .flex_none()
                .items_center()
                .gap(px(10.))
                .px(px(16.))
                .py(px(12.))
                .border_b_1()
                .border_color(tokens.line)
                .slot(theme::TextRole::Ui, &tokens)
                .child(
                    div()
                        .flex_none()
                        .strong()
                        .text_color(tokens.text)
                        .child("Image"),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_color(tokens.hint)
                        .child(meta),
                ),
        )
        .child(
            div().flex_1().min_h_0().px(px(16.)).py(px(14.)).child(
                div()
                    .id("pane-picture")
                    .test_support()
                    .aria_value(state)
                    .size_full()
                    .overflow_y_scroll()
                    .bg(tokens.bg)
                    .border_1()
                    .border_color(tokens.line)
                    .rounded(px(4.))
                    .p(px(8.))
                    .child(shown),
            ),
        )
        .into_any_element()
}
