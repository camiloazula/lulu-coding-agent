//! The sidebar's headings (`app.md` §7): Pinned's section and its heading, a
//! workspace's header (its folder, name, branch and buttons), the row under a
//! workspace's sessions that shows the rest or fewer (`fold`), and Needs
//! you's count pill.

use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, AppContext as _, ClickEvent, Context, InteractiveElement as _,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::{more_button, session, Drag, Ghost, RowPlace};
use crate::directory::{DirectoryEntry, WorkspaceGroup, WorkspaceListing};
use crate::icons::{Chrome, Glyph};
use crate::keymap::{row_key, RowKey};
use crate::theme::{mono, space, TextRole, Tokens, Type as _};
use crate::views::shell::{Shell, PINNED_HEADER};

/// The Pinned section (`app.md` §7): its heading, then, unless it is
/// collapsed, each pinned session's row in pin order. A pinned session moves
/// here from its workspace, so this is its own row: it names its workspace,
/// as a row of Needs you does, and carries the `accent` bar when it is in
/// front.
pub(super) fn pinned_section(
    rows: &[(usize, DirectoryEntry)],
    first: bool,
    shell: &Shell,
    window: &Window,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> Vec<AnyElement> {
    let collapsed = shell.lists().pinned_collapsed();
    let heading = pinned_heading(rows.len(), collapsed, first, shell, window, tokens, cx);
    let mut out = vec![heading.into_any_element()];
    if collapsed {
        return out;
    }
    for (number, (at, entry)) in rows.iter().enumerate() {
        let place = RowPlace {
            group: *at,
            number,
            mirror: None,
            pinned: true,
        };
        out.push(session(place, entry.clone(), shell, window, tokens, cx).into_any_element());
    }
    out
}

/// The heading of the Pinned section: a pin, `PINNED` in `hint` as every
/// heading and, while it is collapsed, how many sessions it holds in `hint`
/// at its right. A click on it, or `⏎`, space, `←` and `→` with the keyboard
/// on it, collapses the section to it or opens it, as a workspace's header
/// does; it has no menu. `first` is the topmost thing in the column.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
fn pinned_heading(
    count: usize,
    collapsed: bool,
    first: bool,
    shell: &Shell,
    window: &Window,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let handle = shell.rows().row_handle(PINNED_HEADER).cloned();
    let raised = tokens.raised;
    let focused = handle
        .as_ref()
        .is_some_and(|handle| handle.is_focused(window));
    h_flex()
        .id("pinned")
        .test_support()
        .flex_none()
        .aria_label("Pinned")
        .aria_value(if collapsed { "collapsed" } else { "open" })
        .cursor_pointer()
        .rounded(px(4.))
        .when(focused, |heading| heading.bg(raised))
        .hover(move |heading| heading.bg(raised))
        .when_some(handle, |heading, handle| {
            heading
                .track_focus(&handle)
                .tab_stop(true)
                .on_key_down(cx.listener(move |shell, event: &KeyDownEvent, window, cx| {
                    let stroke = &event.keystroke;
                    match row_key(stroke) {
                        Some(RowKey::Up) => shell.move_row_focus(PINNED_HEADER, -1, window, cx),
                        Some(RowKey::Down) => shell.move_row_focus(PINNED_HEADER, 1, window, cx),
                        Some(RowKey::Tab { back }) => {
                            let by = if back { -1 } else { 1 };
                            shell.move_row_focus(PINNED_HEADER, by, window, cx);
                        }
                        Some(RowKey::Escape) => shell.escape_rows(cx),
                        Some(RowKey::Fold) => shell.set_pinned_collapsed(true, cx),
                        Some(RowKey::Unfold) => shell.set_pinned_collapsed(false, cx),
                        _ => return,
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }))
        })
        .gap(px(8.))
        .items_center()
        .pl(px(11.))
        .pr(px(8.))
        // As a workspace's header: the gap after the section above is the
        // space between.
        .pt(px(if first { 12. } else { 0. }))
        .pb(px(4.))
        .child(
            div()
                .id("pinned-icon")
                .test_support()
                .flex_none()
                .child(Chrome::Pin.painted(tokens.hint)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .slot(TextRole::Meta, tokens)
                .strong()
                .text_color(tokens.hint)
                .child("Pinned"),
        )
        // The heading is a workspace header's height: 24 px, the `+`'s.
        .child(
            div()
                .id("pinned-count")
                .test_support()
                .flex_none()
                .h(px(24.))
                .flex()
                .items_center()
                .slot(TextRole::Meta, tokens)
                .text_color(tokens.hint)
                .when(collapsed, |count_box| {
                    count_box
                        .aria_label(SharedString::from(format!("{count} pinned")))
                        .child(SharedString::from(count.to_string()))
                }),
        )
        .on_click(cx.listener(move |shell, event: &ClickEvent, _, cx| {
            let keys = event.modifiers();
            if !event.is_right_click() && !keys.platform && !keys.shift {
                shell.toggle_pinned_collapse(cx);
            }
        }))
}

/// How many rows Needs you has, in a small `accent_soft` pill.
pub(super) fn count_pill(count: usize, tokens: &Tokens) -> impl IntoElement {
    let words: SharedString = if count > 99 {
        "99+".into()
    } else {
        count.to_string().into()
    };
    div()
        .id("needs-count")
        .test_support()
        .flex_none()
        .h(px(TextRole::Meta.line_at(tokens.size)))
        .min_w(px(TextRole::Meta.line_at(tokens.size)))
        .px(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(TextRole::Meta.line_at(tokens.size) / 2.))
        .bg(tokens.accent_soft)
        .slot(TextRole::Meta, tokens)
        .strong()
        .text_color(tokens.accent)
        .aria_label(SharedString::from(format!("{count} need you")))
        .child(words)
}

/// The row that lists the rest of a workspace's sessions (`▸ N more`), or
/// folds them away again (`▾ Show fewer`).
pub(super) fn fold(
    at: usize,
    listing: &WorkspaceListing,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let (raised, muted, text) = (tokens.raised, tokens.muted, tokens.text);
    let words: SharedString = if listing.all {
        "Show fewer".into()
    } else {
        format!("{} more", listing.hidden()).into()
    };
    h_flex()
        .id(("fold", at))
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
        // Folded while it lists the newest few, unfolded once it lists all
        // (§5: the turn's chevrons).
        .child(Glyph::fold(listing.all).element(tokens))
        .child(words)
        .on_click(cx.listener(move |shell, _, _, cx| shell.toggle_fold(at, cx)))
}

/// A workspace's header: a folder (open, or closed while the workspace is
/// collapsed), its name, its branch, and the button that starts a session in
/// it. A click on it, or `⏎`, space, `←` and `→` with the keyboard on it,
/// collapses the workspace or opens it. Under the pointer, or with the
/// keyboard on it, the branch gives way to `…` (its menu: New session, Reveal
/// folder, Close workspace), in the same place, so nothing is drawn over
/// anything. Dragged, it moves the workspace. `first` is the topmost thing in
/// the column.
pub(super) fn header(
    at: usize,
    first: bool,
    shell: &Shell,
    window: &Window,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let group = &shell.lists().groups()[at];
    let raised = tokens.raised;
    let ghost: SharedString = group.name.clone().into();
    let key = crate::views::shell::group_key(at);
    let handle = shell.rows().row_handle(&key).cloned();
    let menu_here = shell.menus().is_for_workspace(&group.key);
    let shown = handle
        .as_ref()
        .is_some_and(|handle| handle.is_focused(window))
        || shell.rows().is_hovered(&key)
        || menu_here;
    h_flex()
        .id(("group", at))
        .test_support()
        .flex_none()
        .relative()
        .cursor_pointer()
        .on_drag(Drag(at), move |_, _, _, cx| {
            cx.new(|_| Ghost {
                label: ghost.clone(),
            })
        })
        .drag_over::<Drag>(move |header, _, _, _| header.bg(raised))
        .on_drop(cx.listener(move |shell, drag: &Drag, _, cx| {
            shell.move_workspace(drag.0, at, cx);
        }))
        .on_hover(cx.listener({
            let key = key.clone();
            move |shell, on: &bool, _, cx| shell.hover_row(&key, *on, cx)
        }))
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                shell.open_group_menu(at, Some(event.position), window, cx);
            }),
        )
        .when_some(handle, |header, handle| {
            header
                .track_focus(&handle)
                .tab_stop(true)
                .on_key_down(cx.listener(header_keys(at, key.clone())))
        })
        .gap(px(8.))
        .items_center()
        .pl(px(11.))
        .pr(px(4.))
        // The gap after the section above ([`gap`], with the two gaps between
        // rows) is the space between.
        .pt(px(if first { 12. } else { 0. }))
        .pb(px(4.))
        // Where the header is laid out, for its menu to hang from.
        .child(
            gpui_kit::canvas(
                {
                    let (bounds, key) = (shell.rows().bounds(), key);
                    move |header, _, _| {
                        bounds.borrow_mut().insert(key, header);
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .children(header_label(at, group, shown, shell, tokens, cx))
        .children(header_buttons(at, group, shown, menu_here, tokens, cx))
        // The header's own click, which `⏎` and space make too when the
        // keyboard is on it; the buttons above stop theirs.
        .on_click(cx.listener(move |shell, event: &ClickEvent, _, cx| {
            // A `⌘`- or `⇧`-click is the selection's gesture, not the header's.
            let keys = event.modifiers();
            if !event.is_right_click() && !keys.platform && !keys.shift {
                shell.toggle_collapse(at, cx);
            }
        }))
}

/// What a key does with the keyboard on the header of the workspace at `at`,
/// drawn under `key`: `↑` `↓` and `⇥` move along the rows, `←` and `→` fold
/// and unfold it, `esc` leaves the rows, and the context-menu key opens its
/// menu.
fn header_keys(
    at: usize,
    key: String,
) -> impl Fn(&mut Shell, &KeyDownEvent, &mut Window, &mut Context<Shell>) + 'static {
    move |shell, event, window, cx| {
        let stroke = &event.keystroke;
        match row_key(stroke) {
            Some(RowKey::Up) => shell.move_row_focus(&key, -1, window, cx),
            Some(RowKey::Down) => shell.move_row_focus(&key, 1, window, cx),
            Some(RowKey::Tab { back }) => {
                let by = if back { -1 } else { 1 };
                shell.move_row_focus(&key, by, window, cx);
            }
            Some(RowKey::Escape) => shell.escape_rows(cx),
            Some(RowKey::Fold) => shell.set_collapsed(at, true, cx),
            Some(RowKey::Unfold) => shell.set_collapsed(at, false, cx),
            // The context-menu key, `⇧F10` and `⌘.`.
            Some(RowKey::Menu) => {
                shell.open_group_menu(at, None, window, cx);
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }
}

/// The header's folder (the open one, the closed one while the workspace is
/// collapsed), its name and, unless the menu's `…` is `shown` in its place,
/// its branch.
fn header_label(
    at: usize,
    group: &WorkspaceGroup,
    shown: bool,
    shell: &Shell,
    tokens: &Tokens,
    cx: &App,
) -> Vec<AnyElement> {
    let collapsed = group.collapsed;
    // The workspace the session in front belongs to: its folder in `accent`,
    // its name in `text` (§7).
    let front = shell
        .front_group()
        .is_some_and(|in_front| in_front.key == group.key);
    let folder = div()
        .id(("group-folder", at))
        .test_support()
        .flex_none()
        .aria_label("Folder")
        .aria_value(if collapsed { "collapsed" } else { "open" })
        .child(
            if collapsed {
                Chrome::Folder
            } else {
                Chrome::FolderOpen
            }
            .painted(if front { tokens.accent } else { tokens.muted }),
        );
    let name = div()
        .flex_1()
        .min_w_0()
        .truncate()
        .slot(TextRole::Meta, tokens)
        .strong()
        .text_color(if front { tokens.text } else { tokens.muted })
        .child(group.name.clone());
    let branch = group.branch.clone().filter(|_| !shown).map(|branch| {
        div()
            .id(("branch", at))
            .test_support()
            .flex_none()
            .max_w(px(90.))
            .truncate()
            .code(TextRole::Meta, tokens, mono(cx))
            .text_color(tokens.hint)
            .child(branch)
            .into_any_element()
    });
    let mut label = vec![folder.into_any_element(), name.into_any_element()];
    label.extend(branch);
    label
}

/// The header's buttons: in the branch's place while it is `shown`, the
/// workspace's menu (`…`, its sheet open when `menu_here`), then New session.
fn header_buttons(
    at: usize,
    group: &WorkspaceGroup,
    shown: bool,
    menu_here: bool,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> Vec<AnyElement> {
    let path = group.path.clone();
    let name = &group.name;
    let label: SharedString = format!("New session in {name}").into();
    let more_label: SharedString = format!("More for {name}").into();
    let (raised, muted, text) = (tokens.raised, tokens.muted, tokens.text);
    let more = shown.then(|| {
        more_button("group-more", at, menu_here, more_label, tokens)
            .on_click(cx.listener(move |shell, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                shell.open_group_menu(at, None, window, cx);
            }))
            .into_any_element()
    });
    let new_session = div()
        .id(("new-session", at))
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded(px(4.))
        .cursor_pointer()
        .text_color(muted)
        .hover(move |button| button.bg(raised).text_color(text))
        .aria_label(label)
        .child(Chrome::Add.icon())
        .on_click(cx.listener(move |shell, _, window, cx| {
            cx.stop_propagation();
            shell.new_session(path.clone(), window, cx);
        }));
    let mut buttons: Vec<AnyElement> = more.into_iter().collect();
    buttons.push(new_session.into_any_element());
    buttons
}
