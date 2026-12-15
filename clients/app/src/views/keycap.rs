//! A key drawn as the design draws one (`app.md` §4): bordered in `line`,
//! 3 px radius, `Meta` and medium. The palette puts it beside a command's name
//! and Help puts it first on a row.

use gpui_kit::{div, px, IntoElement, ParentElement as _, SharedString, Styled as _};

use crate::theme::{TextRole, Tokens, Type as _};

/// `label` as a key. `strong` is the key at the head of a Help row, in
/// `text`; otherwise it is `hint`, a key beside a name.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn keycap(label: impl Into<SharedString>, t: &Tokens, strong: bool) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(5.))
        .py(px(2.))
        .border_1()
        .border_color(t.line)
        .rounded(px(3.))
        .slot(TextRole::Meta, t)
        .strong()
        .text_color(if strong { t.text } else { t.hint })
        .whitespace_nowrap()
        .child(label.into())
}
