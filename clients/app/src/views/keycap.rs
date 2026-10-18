//! A key drawn as the design draws one (`app.md` §4): bordered in `line`,
//! 3 px radius, 11 px semibold. The palette puts it beside a command's name
//! and Help puts it first on a row.

use gpui_kit::{div, px, FontWeight, IntoElement, ParentElement as _, SharedString, Styled as _};

use crate::theme::Tokens;

/// `label` as a key. `strong` is the key at the head of a Help row, in
/// `text`; otherwise it is `hint`, a key beside a name.
pub(super) fn keycap(label: impl Into<SharedString>, t: &Tokens, strong: bool) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(5.))
        .py(px(2.))
        .border_1()
        .border_color(t.line)
        .rounded(px(3.))
        .text_size(px(11.))
        .line_height(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if strong { t.text } else { t.hint })
        .whitespace_nowrap()
        .child(label.into())
}
