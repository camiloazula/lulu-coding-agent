//! The By time view (`app.md` §7): every workspace's rows together under the
//! day groups, each with its heading and fold.

use gpui_kit::component::h_flex;
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::{needs_heading, pinned_section, session, RowPlace};
use crate::directory::Day;
use crate::icons::Glyph;
use crate::sessions::Age;
use crate::theme::{space, TextRole, Tokens, Type as _};
use crate::views::shell::{Mirror, Shell};

/// The heading of a day group, in `hint` as every heading.
pub(super) fn age_heading(at: usize, age: Age, tokens: &Tokens) -> impl IntoElement {
    div()
        .id(("age", at))
        .test_support()
        .flex_none()
        .aria_label(SharedString::from(age.heading()))
        .pl(px(12.))
        .pt(px(space::LARGE))
        .pb(px(space::SMALL))
        .slot(TextRole::Meta, tokens)
        .strong()
        .text_color(tokens.hint)
        .child(age.heading())
}

/// The By time view (`app.md` §7): Needs you on top as in the workspaces, then
/// every workspace's rows together under the day groups, newest first, the
/// workspace named in each row and no workspace header. Each group folds at six
/// on its own.
pub(super) fn time_view(
    shell: &Shell,
    window: &Window,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> Vec<AnyElement> {
    let sidebar = shell.sidebar(cx);
    let mut out = Vec::new();
    if !sidebar.needs.is_empty() {
        out.push(needs_heading(sidebar.needs.len(), tokens).into_any_element());
        for (number, (at, entry)) in sidebar.needs.iter().enumerate() {
            let place = RowPlace {
                group: *at,
                number,
                mirror: Some(Mirror::NeedsYou),
                pinned: false,
            };
            out.push(session(place, entry.clone(), shell, window, tokens, cx).into_any_element());
        }
    }
    if !sidebar.pinned.is_empty() {
        let first = out.is_empty();
        out.extend(pinned_section(
            &sidebar.pinned,
            first,
            shell,
            window,
            tokens,
            cx,
        ));
    }
    let mut number = 0_usize;
    for (at, day) in sidebar.days.iter().enumerate() {
        out.push(age_heading(at, day.age, tokens).into_any_element());
        for (group, entry) in day.shown() {
            let place = RowPlace {
                group: *group,
                number,
                mirror: None,
                pinned: false,
            };
            out.push(session(place, entry.clone(), shell, window, tokens, cx).into_any_element());
            number += 1;
        }
        if day.can_fold() {
            out.push(day_fold(at, day, tokens, cx).into_any_element());
        }
    }
    out
}

/// The row that lists the rest of a day group (`▸ N more`), or folds it away
/// again (`▾ Show fewer`).
fn day_fold(at: usize, day: &Day, tokens: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    let (raised, muted, text) = (tokens.raised, tokens.muted, tokens.text);
    let words: SharedString = if day.all {
        "Show fewer".into()
    } else {
        format!("{} more", day.hidden()).into()
    };
    let age = day.age;
    h_flex()
        .id(("day-fold", at))
        .test_support()
        .flex_none()
        .aria_label(words.clone())
        .h(px(space::control(tokens.size)))
        .pl(px(11.))
        .pr(px(8.))
        .gap(px(8.))
        .items_center()
        .rounded(px(4.))
        .cursor_pointer()
        .slot(TextRole::Ui, tokens)
        .text_color(muted)
        .hover(move |row| row.bg(raised).text_color(text))
        .child(Glyph::fold(day.all).element(tokens))
        .child(words)
        .on_click(cx.listener(move |shell, _, _, cx| shell.toggle_day(age, cx)))
}
