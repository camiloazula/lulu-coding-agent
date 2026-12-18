//! The Archived view (`app.md` §7): the archived sessions alone, by time
//! across workspaces under the day groups, with a `← Back to sessions` row on
//! top; each row's mark, its actions and its Restore.

use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window,
};

use super::{
    age_heading, more_button, select_click, select_key, state_slot, tooltip, workspace_label,
    ARCHIVED, TITLE_FLOOR,
};
use crate::directory::ArchivedRow;
use crate::icons::Chrome;
use crate::keymap::{row_key, RowKey};
use crate::theme::{space, TextRole, Tokens, Type as _};
use crate::views::shell::{archived_key, Shell, BACK};

/// The Archived view (`app.md` §7): a `← Back to sessions` row, then the
/// archived sessions of the open workspaces by time under the day groups, each
/// row with its workspace's name and the time for its tooltip. Needs you is not
/// drawn here.
pub(super) fn archived_view(
    shell: &Shell,
    window: &Window,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> Vec<AnyElement> {
    let mut out = vec![back_row(shell, window, tokens, cx).into_any_element()];
    let days = shell.lists().archived_view();
    if days.is_empty() {
        out.push(
            div()
                .id("archived-empty")
                .test_support()
                .px(px(12.))
                .py(px(8.))
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.hint)
                .child("Nothing is archived")
                .into_any_element(),
        );
        return out;
    }
    let mut number = 0_usize;
    for (at, (age, rows)) in days.iter().enumerate() {
        out.push(age_heading(at, *age, tokens).into_any_element());
        for row in rows {
            out.push(archived_row(number, row, shell, window, tokens, cx).into_any_element());
            number += 1;
        }
    }
    out
}

/// The way back from the Archived view: `←`, `Back to sessions` and `esc`.
/// `⏎`, space and a click go back; so does `esc`.
fn back_row(
    shell: &Shell,
    window: &Window,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let handle = shell.rows().row_handle(BACK).cloned();
    let (raised, muted, text) = (tokens.raised, tokens.muted, tokens.text);
    h_flex()
        .id("archived-back")
        .test_support()
        .flex_none()
        .aria_label("Back to sessions")
        .h(px(space::row(tokens.size)))
        .px(px(12.))
        .mt(px(8.))
        .gap(px(8.))
        .items_center()
        .rounded(px(4.))
        .cursor_pointer()
        .slot(TextRole::Ui, tokens)
        .text_color(muted)
        .when(
            handle
                .as_ref()
                .is_some_and(|handle| handle.is_focused(window)),
            |row| row.bg(raised).text_color(text),
        )
        .hover(move |row| row.bg(raised).text_color(text))
        .when_some(handle, |row, handle| {
            row.track_focus(&handle)
                .tab_stop(true)
                .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                    let stroke = &event.keystroke;
                    match row_key(stroke) {
                        Some(RowKey::Up) => shell.move_row_focus(BACK, -1, window, cx),
                        Some(RowKey::Down) => shell.move_row_focus(BACK, 1, window, cx),
                        Some(RowKey::Tab { back }) => {
                            shell.move_row_focus(BACK, if back { -1 } else { 1 }, window, cx);
                        }
                        Some(RowKey::Escape) => {
                            if !shell.clear_selection(cx) {
                                shell.leave_archived(cx);
                            }
                        }
                        _ => return,
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }))
        })
        .child(Chrome::Back.icon())
        .child(div().flex_1().child("Back to sessions"))
        .on_click(cx.listener(|shell, _, _, cx| shell.leave_archived(cx)))
}

/// The 3 px mark at a row's left end: the accent on the current session's
/// row, clear on any other, so every title starts at one place.
pub(super) fn current_mark(current: bool, tokens: &Tokens) -> gpui_kit::Div {
    div().w(px(3.)).h(px(16.)).rounded(px(2.)).bg(if current {
        tokens.accent
    } else {
        tokens.clear()
    })
}

/// One archived session's row: 30 px as every row, its title, its workspace's
/// name and an empty slot at the right end (every row of the view is archived,
/// so no icon says it), which under the pointer or with the keyboard on the row
/// gives way to `…` (its menu holds Restore). Its tooltip is the time. A click
/// opens it, which restores it.
fn archived_row(
    number: usize,
    row: &ArchivedRow,
    shell: &Shell,
    window: &Window,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let key = archived_key(row);
    let click_key = key.clone();
    let handle = shell.rows().row_handle(&key).cloned();
    let shown = handle
        .as_ref()
        .is_some_and(|handle| handle.is_focused(window))
        || shell.rows().is_hovered(&key)
        || shell.menus().is_for(&key);
    let menu_here = shell.menus().is_for(&key);
    let raised = tokens.raised;
    let accent_soft = tokens.accent_soft;
    let selected = shell.rows().selection().holds(Some(&row.id));
    let (opened, menu_row, keyed) = (row.clone(), row.clone(), row.clone());
    h_flex()
        .id(("archived-session", number))
        .test_support()
        .flex_none()
        .relative()
        .aria_label(SharedString::from(row.title.clone()))
        .aria_value(SharedString::from(row.meta.clone()))
        .h(px(space::row(tokens.size)))
        .pr(px(8.))
        .gap(px(8.))
        .rounded(px(4.))
        .cursor_pointer()
        .when(!menu_here && !row.meta.is_empty(), |element| {
            element.tooltip(tooltip(&row.meta))
        })
        .when(selected, |element| element.bg(accent_soft))
        .when(!selected && menu_here, |element| element.bg(raised))
        .hover(move |row| row.bg(if selected { accent_soft } else { raised }))
        .on_hover(cx.listener({
            let key = key.clone();
            move |shell, on: &bool, _, cx| shell.hover_row(&key, *on, cx)
        }))
        .when_some(handle, |element, handle| {
            element
                .track_focus(&handle)
                .tab_stop(true)
                .on_key_down(cx.listener({
                    let key = key.clone();
                    move |shell, event: &KeyDownEvent, window, cx| {
                        let stroke = &event.keystroke;
                        if select_key(shell, stroke, &key, window, cx) {
                            window.prevent_default();
                            cx.stop_propagation();
                            return;
                        }
                        match row_key(stroke) {
                            Some(RowKey::Up) => shell.move_row_focus(&key, -1, window, cx),
                            Some(RowKey::Down) => shell.move_row_focus(&key, 1, window, cx),
                            Some(RowKey::Tab { back }) => {
                                shell.move_row_focus(&key, if back { -1 } else { 1 }, window, cx);
                            }
                            // `esc` clears a selection first.
                            Some(RowKey::Escape) => {
                                if !shell.clear_selection(cx) {
                                    shell.leave_archived(cx);
                                }
                            }
                            Some(RowKey::Delete) => {
                                shell.delete_row(&keyed.id, window, cx);
                            }
                            // The context-menu key, `⇧F10` and `⌘.`.
                            Some(RowKey::Menu) => {
                                shell.open_archived_menu(&keyed, None, window, cx);
                            }
                            _ => return,
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }))
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                shell.open_archived_menu(&menu_row, Some(event.position), window, cx);
            }),
        )
        // Where the row is laid out, for its menu to hang from.
        .child(
            gpui_kit::canvas(
                {
                    let (bounds, key) = (shell.rows().bounds(), key);
                    move |bounds_of_row, _, _| {
                        bounds.borrow_mut().insert(key, bounds_of_row);
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(current_mark(false, tokens))
        .child(
            div()
                .id(("archived-title", number))
                .test_support()
                .flex_1()
                .min_w(px(TITLE_FLOOR))
                .truncate()
                .slot(TextRole::Ui, tokens)
                .text_color(tokens.muted)
                .child(SharedString::from(row.title.clone())),
        )
        .child(workspace_label(
            ARCHIVED.workspace,
            number,
            &row.workspace,
            tokens,
        ))
        // The empty slot, or in its place, in the same box, the `…`.
        .children((!shown).then(|| state_slot(None).id((ARCHIVED.state, number)).test_support()))
        .children(shown.then(|| archived_actions(number, row, menu_here, tokens, cx)))
        .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
            if event.is_right_click()
                || select_click(shell, event, &click_key, Some(&opened.id), cx)
            {
                return;
            }
            shell.click_row(&click_key, cx);
            shell.open_archived(&opened.id, window, cx);
        }))
}

/// The `…` that replaces an archived row's empty slot under the pointer or with
/// the keyboard on it, in the same place: its menu holds Restore.
fn archived_actions(
    number: usize,
    row: &ArchivedRow,
    menu_here: bool,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let menu_row = row.clone();
    h_flex()
        .id((ARCHIVED.actions, number))
        .test_support()
        .flex_none()
        .child(
            more_button(ARCHIVED.more, number, menu_here, "More", tokens).on_click(cx.listener(
                move |shell, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    shell.open_archived_menu(&menu_row, None, window, cx);
                },
            )),
        )
}
