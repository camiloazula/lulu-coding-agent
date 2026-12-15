//! The images a message carried (`app.md` §9.4): a thumbnail each, in a row
//! under the words, and a click opens the image whole in the pane.
//!
//! Every box is the same size whatever the image or its state, so the row the
//! list measured stays as it was when the decode ends.

use gpui_kit::component::h_flex;
use gpui_kit::{
    div, img, px, AnyElement, App, InteractiveElement as _, IntoElement as _, ObjectFit,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledImage as _, TestSupportExt as _,
};

use super::RowPaint;
use crate::pictures::{CachedPicture, Picture, PictureSize};
use crate::theme::{self, Type as _};

/// The box a thumbnail is drawn in.
pub(super) const BOX: (f32, f32) = (144., 96.);

/// The thumbnails of turn `turn`'s message, drawn in row `row_index`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn row(
    p: &RowPaint,
    row_index: usize,
    turn: usize,
    pictures: &[Picture],
    cx: &mut App,
) -> AnyElement {
    let t = p.t;
    h_flex()
        .id(("pictures", row_index))
        .test_support()
        .flex_wrap()
        .gap(px(8.))
        .mt(px(8.))
        .children(pictures.iter().enumerate().map(|(n, picture)| {
            let slot = p.pictures.update(cx, |pictures, cx| {
                pictures.show(picture, PictureSize::Thumb, cx)
            });
            let state = match &slot {
                CachedPicture::Decoding => "decoding".to_string(),
                CachedPicture::Ready(decoded) => format!("{}×{}", decoded.width, decoded.height),
                CachedPicture::Failed(why) => why.clone(),
            };
            let inside: AnyElement = match slot {
                CachedPicture::Ready(decoded) => img(decoded.image)
                    .w_full()
                    .h_full()
                    .object_fit(ObjectFit::Contain)
                    .into_any_element(),
                CachedPicture::Decoding => div().into_any_element(),
                CachedPicture::Failed(_) => div()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .slot(theme::TextRole::Meta, &t)
                    .text_color(t.hint)
                    .child("can't show this image")
                    .into_any_element(),
            };
            div()
                .id(SharedString::from(format!("image-{turn}-{n}")))
                .test_support()
                .aria_label(format!("Open image {} of {}", n + 1, pictures.len()))
                .aria_value(state)
                .w(px(BOX.0))
                .h(px(BOX.1))
                .flex_none()
                .overflow_hidden()
                .rounded(px(6.))
                .border_1()
                .border_color(t.line)
                .bg(t.surface)
                .cursor_pointer()
                .hover(move |style| style.border_color(t.hint))
                .on_click(p.open_picture(picture.clone()))
                .child(inside)
                .into_any_element()
        }))
        .into_any_element()
}
