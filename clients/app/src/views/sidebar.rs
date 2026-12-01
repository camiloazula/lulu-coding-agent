//! The sidebar (`app.md` §7): 260 px of `sunk`, or as wide as its right edge
//! was dragged (200 to 420 px, [`edge`]), running to the window's top edge,
//! the window controls in its top row with the sidebar's toggle, Back and
//! Forward after them, a search over every session's title and transcript,
//! then Needs you (what waits on you, across every workspace, drawn only when
//! something does), then each open workspace as a group (a folder, its name,
//! its branch and a new-session button) with its sessions in one list by last
//! activity, open or saved alike: the newest six and a `▸ N more` row that unfolds the
//! rest. A click on the header collapses the group to the header alone, the
//! folder closed (Needs you still mirrors its waiting rows). The list runs to
//! the window's bottom edge: Open workspace, Settings and Help are in the
//! window's corner (`views/strip.rs`). The current session
//! carries the `accent` bar. A view menu at the search row's right swaps the
//! column for the Archived view: the archived sessions alone, by time across
//! workspaces under the day groups, a `← Back to sessions` row on top, or for
//! By time: needs you, then every workspace's rows together under the day
//! groups, each row naming its workspace, with a `+` at the search row
//! for a session in the workspace of the one in front.
//!
//! A row is a title, a workspace's name where the row is away from its
//! workspace's header (Needs you, By time, Archived) and, at the right end, one
//! 22 px slot: the icon of a state that needs you, else the git icon of the
//! folder the session works in, else nothing. A running session shows a light
//! that sweeps its title from time to time instead of a ring. Under the
//! pointer, or with the keyboard on the row, the slot's content gives way to
//! `…` (its menu, which holds Rename; also on a right click). What the row
//! would say in words, its state or when it was used, its whole branch and what
//! is changed or ahead, is its tooltip. Drag a workspace by its header to arrange
//! the workspaces (kept between launches); nothing else is arranged by hand.
//! Under 1180 px the window shows the open sessions as a rail of state icons
//! ([`rail`]), Needs you's first; `⌘B` hides it as well.
//!
//! With the sidebar hidden (`⌘B`) the window controls sit at the left of the
//! strip over the transcript (`views/strip.rs`) with the toggle, Back and
//! Forward beside them and the current session's title and workspace in muted
//! after it, so the folder is never out of sight.

use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::input::{Escape, IndentInline, Input, MoveDown};
use gpui_kit::component::{h_flex, v_flex, Icon, TitleBar, TITLE_BAR_HEIGHT};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, AppContext as _, ClickEvent, Context, HighlightStyle,
    InteractiveElement as _, IntoElement, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, TestSupportExt as _, Window,
};

use agent::worktree::Status;

use super::shell::{
    archived_key, mirror_key, Hit, Mirror, Shell, BACK, NEW_BUTTON, PINNED_HEADER, VIEW_MENU,
};
use crate::directory::{ArchivedRow, Day, Entry, Listing, State, View};
use crate::glint;
use crate::history::Way;
use crate::icons::{self, Chrome, Glyph};
use crate::keymap::{self, Act, Do};
use crate::sessions::Age;
use crate::theme::{mono, space, tokens, Slot, Tokens, Type as _};

/// The sidebar's width until its right edge is dragged, and what a double
/// click on the edge puts it back to.
pub(super) const WIDTH: f32 = 260.;

/// The least and the most the sidebar may be dragged to: under 200 px a row's
/// title keeps too few words, over 420 px the list competes with the
/// transcript.
pub(super) const WIDTH_RANGE: (f32, f32) = (200., 420.);

/// The rail's width under [`super::shell::COMPACT_BELOW`]: the window
/// controls fit in its top row.
pub(super) const RAIL_WIDTH: f32 = 72.;

/// What a drag in the sidebar carries: the workspace at this place.
#[derive(Debug, Clone)]
struct Drag(usize);

/// What follows the pointer while something is dragged: its name.
struct Ghost {
    label: SharedString,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *tokens(cx);
        div()
            .px(px(10.))
            .py(px(space::XS))
            .rounded(px(4.))
            .border_1()
            .border_color(t.line)
            .bg(t.raised)
            .slot(Slot::Ui, &t)
            .text_color(t.text)
            .child(self.label.clone())
    }
}

/// The room `TitleBar` keeps on its left for the window controls.
const CONTROLS_ROOM: f32 = if cfg!(target_os = "macos") { 80. } else { 12. };

/// The sidebar's top row (the rail's too): `TitleBar`, for the window
/// controls, holding a row that takes every press on it, the controls' room
/// included, so `TitleBar`'s own window move never starts; the shell's does,
/// only while the press is held (`Shell::moves_window`).
fn top_row(
    id: &'static str,
    content: Option<AnyElement>,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> TitleBar {
    let row = h_flex()
        .id(id)
        .h_full()
        .items_center()
        .ml(px(-CONTROLS_ROOM));
    // The sidebar's row runs from the window's edge to its own; the rail's,
    // narrower than the controls' room, is the rail's width and no wider.
    let row = match content {
        Some(_) => row.flex_1().pl(px(CONTROLS_ROOM)),
        None => row.flex_none().w(px(RAIL_WIDTH)),
    };
    TitleBar::new().bg(t.sunk).border_b_0().child(
        Shell::moves_window(row, cx)
            .test_support()
            .children(content),
    )
}

/// The sidebar.
pub(super) fn render(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let t = *tokens(cx);
    if shell.compact() {
        return rail(shell, &t, cx).into_any_element();
    }
    let searching = !shell.search.query.trim().is_empty();
    let body = if searching {
        results(shell, &t, cx)
    } else if shell.archived_shown() {
        archived_view(shell, window, &t, cx)
    } else if shell.time_shown() {
        time_view(shell, window, &t, cx)
    } else {
        groups(shell, window, &t, cx)
    };
    v_flex()
        .id("sidebar")
        .test_support()
        // Where `⇧⇥` moves the row focus back, not the permission mode
        // (`keymap::bind`).
        .key_context(keymap::SIDEBAR)
        .w(px(shell.sidebar_width()))
        .h_full()
        .flex_none()
        .bg(t.sunk)
        .border_r_1()
        .border_color(t.line)
        // The window controls sit in the sidebar's top row, the sidebar's
        // toggle, Back and Forward after them; the row moves the window.
        .child(top_row(
            "sidebar-top",
            Some(title_buttons(shell, Some(("sidebar-toggle", false)), &t).into_any_element()),
            &t,
            cx,
        ))
        .child(search_field(shell, window, &t, cx))
        .child(
            v_flex()
                .id("sessions")
                .test_support()
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(8.))
                .gap(px(2.))
                .children(body),
        )
        .into_any_element()
}

/// The search row: a field in the shape of the board's, with its key at the
/// right, and the view menu's button after it.
fn search_field(
    shell: &Shell,
    window: &Window,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    h_flex()
        .id("search-row")
        .test_support()
        .mx(px(12.))
        .mt(px(4.))
        .mb(px(6.))
        .gap(px(4.))
        .items_center()
        .child(
            h_flex()
                .id("search")
                .test_support()
                .flex_1()
                .min_w_0()
                .h(px(space::control(t.size)))
                .px(px(8.))
                .gap(px(6.))
                .items_center()
                .border_1()
                .border_color(t.line)
                .rounded(px(4.))
                .bg(t.bg)
                .slot(Slot::Meta, t)
                // `⇥` and `↓` go on to the rows below: the field's own actions
                // for them (indent, move down) are taken before it does.
                .capture_action(cx.listener(|shell, _: &IndentInline, window, cx| {
                    shell.enter_rows(window, cx);
                    cx.stop_propagation();
                }))
                .capture_action(cx.listener(|shell, _: &MoveDown, window, cx| {
                    shell.enter_rows(window, cx);
                    cx.stop_propagation();
                }))
                .child(Chrome::Search.painted(t.hint))
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(&shell.search.input)
                            .appearance(false)
                            .bordered(false)
                            .aria_label("Search sessions"),
                    ),
                ),
        )
        .children(shell.time_shown().then(|| new_button(shell, window, t, cx)))
        .child(view_button(shell, window, t, cx))
        // Open workspace adds a workspace to this list, so it is the list's,
        // not the window corner's.
        .child(panel_toggle(
            "open-workspace-button",
            Chrome::OpenWorkspace,
            OPEN_WORKSPACE,
            Act::OpenWorkspace,
            t,
        ))
}

/// Open workspace's name: its accessibility label and its tooltip.
const OPEN_WORKSPACE: &str = "Open workspace";

/// The `+` at the search row in the By time view, where no workspace header
/// has one: a session in the workspace of the one in front (`⌘N`). A stop of
/// the keyboard before the view button.
fn new_button(
    shell: &Shell,
    window: &Window,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let (raised, muted, text) = (t.raised, t.hint, t.text);
    let handle = shell.row_handle(NEW_BUTTON).cloned();
    let focused = handle
        .as_ref()
        .is_some_and(|handle| handle.is_focused(window));
    // What `⌘N` will use, the same folder: the one in front's, else the first
    // workspace's; with none open it asks for a folder.
    let label: SharedString = match shell.new_session_folder(cx) {
        Some(folder) => format!(
            "New session in {}",
            folder.file_name().map_or_else(
                || folder.to_string_lossy().into_owned(),
                |name| name.to_string_lossy().into_owned()
            )
        )
        .into(),
        None => "Open a workspace".into(),
    };
    div()
        .id("search-new")
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.))
        .rounded(px(4.))
        .cursor_pointer()
        .text_color(muted)
        .when(focused, |button| button.bg(raised).text_color(text))
        .hover(move |button| button.bg(raised).text_color(text))
        .aria_label(label)
        .when_some(handle, |button, handle| {
            button
                .track_focus(&handle)
                .tab_stop(true)
                .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                    let stroke = &event.keystroke;
                    let plain = !stroke.modifiers.modified();
                    match (stroke.key.as_str(), plain) {
                        ("up", true) => shell.move_row_focus(NEW_BUTTON, -1, window, cx),
                        ("down", true) => shell.move_row_focus(NEW_BUTTON, 1, window, cx),
                        ("escape", true) => shell.escape_rows(cx),
                        _ => return,
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }))
        })
        .tooltip(|window, cx| {
            gpui_kit::component::tooltip::Tooltip::new("New session").build(window, cx)
        })
        .child(Chrome::Add.button_icon())
        .on_click(cx.listener(|shell, _: &ClickEvent, window, cx| {
            shell.run(Act::NewSession, window, cx);
        }))
}

/// The view menu's button (a sliders icon) at the search row's right: `raised`
/// while its menu is open, `accent` while the column is not the workspaces'.
fn view_button(
    shell: &Shell,
    window: &Window,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let (raised, muted, text) = (t.raised, t.hint, t.text);
    let focused = shell
        .row_handle(VIEW_MENU)
        .is_some_and(|handle| handle.is_focused(window));
    let open = shell.menu_is_for_view() || focused;
    let away = shell.view() != View::Workspaces;
    let handle = shell.row_handle(VIEW_MENU).cloned();
    div()
        .id("view-menu")
        .test_support()
        .relative()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(28.))
        .rounded(px(4.))
        .cursor_pointer()
        .text_color(if away { t.accent } else { muted })
        .when(open, |button| button.bg(raised).text_color(text))
        .hover(move |button| button.bg(raised).text_color(text))
        .aria_label("View")
        .aria_value(SharedString::from(shell.view().words()))
        // A tab stop among the rows: `⇥` or `↓` from the search field reaches
        // it, `⏎` or space opens its menu, `↓` goes on to the rows.
        .when_some(handle, |button, handle| {
            button
                .track_focus(&handle)
                .tab_stop(true)
                .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                    let stroke = &event.keystroke;
                    let plain = !stroke.modifiers.modified();
                    match (stroke.key.as_str(), stroke.modifiers.platform, plain) {
                        ("up", _, true) => shell.move_row_focus(VIEW_MENU, -1, window, cx),
                        ("down", _, true) => shell.move_row_focus(VIEW_MENU, 1, window, cx),
                        ("escape", _, true) => shell.escape_rows(cx),
                        ("menu" | "f10", _, _) | (".", true, _) => {
                            shell.open_view_menu(None, window, cx);
                        }
                        _ => return,
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                }))
        })
        .tooltip(|window, cx| gpui_kit::component::tooltip::Tooltip::new("View").build(window, cx))
        // Where the button is laid out, for its menu to hang from.
        .child(
            gpui_kit::canvas(
                {
                    let bounds = shell.row_bounds();
                    move |button, _, _| {
                        bounds.borrow_mut().insert(VIEW_MENU.to_string(), button);
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(Chrome::View.button_icon())
        .on_click(cx.listener(|shell, _: &ClickEvent, window, cx| {
            shell.open_view_menu(None, window, cx);
        }))
}

/// Needs you, then the workspaces and their sessions.
fn groups(shell: &Shell, window: &Window, t: &Tokens, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let sidebar = shell.sidebar(cx);
    let mut out = Vec::new();
    if !sidebar.needs.is_empty() {
        out.push(needs_heading(sidebar.needs.len(), t).into_any_element());
        for (number, (at, entry)) in sidebar.needs.iter().enumerate() {
            let place = Place {
                group: *at,
                number,
                mirror: Some(Mirror::NeedsYou),
                pinned: false,
            };
            out.push(session(place, entry.clone(), shell, window, t, cx).into_any_element());
        }
        out.push(gap(sidebar.groups.len()).into_any_element());
    }
    if !sidebar.pinned.is_empty() {
        let first = out.is_empty();
        out.extend(pinned_section(&sidebar.pinned, first, shell, window, t, cx));
        out.push(gap(sidebar.groups.len() + 1).into_any_element());
    }
    let mut number = 0_usize;
    for (at, listing) in &sidebar.groups {
        let at = *at;
        let group = &shell.groups()[at];
        out.push(header(at, group, out.is_empty(), shell, window, t, cx).into_any_element());
        // A collapsed workspace is its header alone: no rows, no fold row.
        let rows = if group.collapsed {
            &[][..]
        } else {
            listing.shown()
        };
        for entry in rows {
            let place = Place {
                group: at,
                number,
                mirror: None,
                pinned: false,
            };
            out.push(session(place, entry.clone(), shell, window, t, cx).into_any_element());
            number += 1;
        }
        if listing.can_fold() && !group.collapsed {
            out.push(fold(at, listing, t, cx).into_any_element());
        }
        out.push(gap(at).into_any_element());
    }
    out
}

/// The heading of the Needs you section: `Needs you` in `hint`, as every
/// heading, and how many rows it mirrors in an `accent_soft` pill.
fn needs_heading(count: usize, t: &Tokens) -> impl IntoElement {
    h_flex()
        .id("needs-you")
        .test_support()
        .flex_none()
        .aria_label("Needs you")
        .aria_value(SharedString::from(count.to_string()))
        .gap(px(8.))
        .items_center()
        .pl(px(12.))
        .pr(px(4.))
        .pt(px(space::L))
        .pb(px(space::S))
        .child(
            div()
                .slot(Slot::Meta, t)
                .strong()
                .text_color(t.hint)
                .child("Needs you"),
        )
        .child(count_pill(count, t))
}

/// The Pinned section (`app.md` §7): its heading, then, unless it is
/// collapsed, each pinned session's row in pin order. A pinned session moves
/// here from its workspace, so this is its own row: it names its workspace,
/// as a row of Needs you does, and carries the `accent` bar when it is in
/// front.
fn pinned_section(
    rows: &[(usize, Entry)],
    first: bool,
    shell: &Shell,
    window: &Window,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> Vec<AnyElement> {
    let collapsed = shell.pinned_collapsed();
    let heading = pinned_heading(rows.len(), collapsed, first, shell, window, t, cx);
    let mut out = vec![heading.into_any_element()];
    if collapsed {
        return out;
    }
    for (number, (at, entry)) in rows.iter().enumerate() {
        let place = Place {
            group: *at,
            number,
            mirror: None,
            pinned: true,
        };
        out.push(session(place, entry.clone(), shell, window, t, cx).into_any_element());
    }
    out
}

/// The heading of the Pinned section: a pin, `PINNED` in `hint` as every
/// heading and, while it is collapsed, how many sessions it holds in `hint`
/// at its right. A click on it, or `⏎`, space, `←` and `→` with the keyboard
/// on it, collapses the section to it or opens it, as a workspace's header
/// does; it has no menu. `first` is the topmost thing in the column.
fn pinned_heading(
    count: usize,
    collapsed: bool,
    first: bool,
    shell: &Shell,
    window: &Window,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let handle = shell.row_handle(PINNED_HEADER).cloned();
    let raised = t.raised;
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
                    let plain = !stroke.modifiers.modified();
                    match (stroke.key.as_str(), plain) {
                        ("up", true) => shell.move_row_focus(PINNED_HEADER, -1, window, cx),
                        ("down", true) => shell.move_row_focus(PINNED_HEADER, 1, window, cx),
                        ("tab", _) => {
                            let by = if stroke.modifiers.shift { -1 } else { 1 };
                            shell.move_row_focus(PINNED_HEADER, by, window, cx);
                        }
                        ("escape", true) => shell.escape_rows(cx),
                        ("left", true) => shell.set_pinned_collapsed(true, cx),
                        ("right", true) => shell.set_pinned_collapsed(false, cx),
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
                .child(Chrome::Pin.painted(t.hint)),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .slot(Slot::Meta, t)
                .strong()
                .text_color(t.hint)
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
                .slot(Slot::Meta, t)
                .text_color(t.hint)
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
fn count_pill(count: usize, t: &Tokens) -> impl IntoElement {
    let words: SharedString = if count > 99 {
        "99+".into()
    } else {
        count.to_string().into()
    };
    div()
        .id("needs-count")
        .test_support()
        .flex_none()
        .h(px(Slot::Meta.line_at(t.size)))
        .min_w(px(Slot::Meta.line_at(t.size)))
        .px(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(Slot::Meta.line_at(t.size) / 2.))
        .bg(t.accent_soft)
        .slot(Slot::Meta, t)
        .strong()
        .text_color(t.accent)
        .aria_label(SharedString::from(format!("{count} need you")))
        .child(words)
}

/// The row that lists the rest of a workspace's sessions (`▸ N more`), or
/// folds them away again (`▾ Show fewer`).
fn fold(at: usize, listing: &Listing, t: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    let (raised, muted, text) = (t.raised, t.muted, t.text);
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
        .h(px(space::control(t.size)))
        .pl(px(11.))
        .pr(px(8.))
        .gap(px(8.))
        .items_center()
        .rounded(px(4.))
        .cursor_pointer()
        .slot(Slot::Ui, t)
        .text_color(muted)
        .hover(move |row| row.bg(raised).text_color(text))
        // Folded while it lists the newest few, unfolded once it lists all
        // (§5: the turn's chevrons).
        .child(Glyph::fold(listing.all).element(t))
        .child(words)
        .on_click(cx.listener(move |shell, _, _, cx| shell.toggle_fold(at, cx)))
}

/// The gap after a group's last row, and after Needs you: the space between
/// the sections.
fn gap(at: usize) -> impl IntoElement {
    div()
        .id(("session-end", at))
        .test_support()
        .flex_none()
        .h(px(10.))
}

/// A workspace's header: a folder (open, or closed while the workspace is
/// collapsed), its name, its branch, and the button that starts a session in
/// it. A click on it, or `⏎`, space, `←` and `→` with the keyboard on it,
/// collapses the workspace or opens it. Under the pointer, or with the
/// keyboard on it, the branch gives way to `…` (its menu: New session, Reveal
/// folder, Close workspace), in the same place, so nothing is drawn over
/// anything. Dragged, it moves the workspace. `first` is the topmost thing in
/// the column.
fn header(
    at: usize,
    group: &crate::directory::Group,
    first: bool,
    shell: &Shell,
    window: &Window,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let path = group.path.clone();
    let name = group.name.clone();
    let label: SharedString = format!("New session in {name}").into();
    let more_label: SharedString = format!("More for {name}").into();
    let (raised, muted, text) = (t.raised, t.muted, t.text);
    let ghost: SharedString = name.clone().into();
    let key = super::shell::group_key(at);
    let handle = shell.row_handle(&key).cloned();
    let menu_here = shell.menu_is_for_group(at);
    let collapsed = group.collapsed;
    // The workspace the session in front belongs to: its folder in `accent`,
    // its name in `text` (§7).
    let front = shell
        .front_group()
        .is_some_and(|in_front| in_front.key == group.key);
    let shown = handle
        .as_ref()
        .is_some_and(|handle| handle.is_focused(window))
        || shell.is_hovered(&key)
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
                .on_key_down(cx.listener({
                    let key = key.clone();
                    move |shell, event: &KeyDownEvent, window, cx| {
                        let stroke = &event.keystroke;
                        let plain = !stroke.modifiers.modified();
                        match (stroke.key.as_str(), stroke.modifiers.platform, plain) {
                            ("up", _, true) => shell.move_row_focus(&key, -1, window, cx),
                            ("down", _, true) => shell.move_row_focus(&key, 1, window, cx),
                            ("tab", _, _) => {
                                let by = if stroke.modifiers.shift { -1 } else { 1 };
                                shell.move_row_focus(&key, by, window, cx);
                            }
                            ("escape", _, true) => shell.escape_rows(cx),
                            ("left", _, true) => shell.set_collapsed(at, true, cx),
                            ("right", _, true) => shell.set_collapsed(at, false, cx),
                            // The context-menu key, `⇧F10` and `⌘.`.
                            ("menu" | "f10", _, _) | (".", true, _) => {
                                shell.open_group_menu(at, None, window, cx);
                            }
                            _ => return,
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }))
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
                    let (bounds, key) = (shell.row_bounds(), key);
                    move |header, _, _| {
                        bounds.borrow_mut().insert(key, header);
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .size_full(),
        )
        // The folder: the open one, the closed one while the
        // workspace is collapsed.
        .child(
            div()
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
                    .painted(if front { t.accent } else { t.muted }),
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .slot(Slot::Meta, t)
                .strong()
                .text_color(if front { t.text } else { t.muted })
                .child(name),
        )
        .children(group.branch.clone().filter(|_| !shown).map(|branch| {
            div()
                .id(("branch", at))
                .test_support()
                .flex_none()
                .max_w(px(90.))
                .truncate()
                .code(Slot::Meta, t, mono(cx))
                .text_color(t.hint)
                .child(branch)
        }))
        // In the branch's place: the workspace's menu.
        .children(shown.then(|| {
            more_button("group-more", at, menu_here, more_label, t).on_click(cx.listener(
                move |shell, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    shell.open_group_menu(at, None, window, cx);
                },
            ))
        }))
        .child(
            div()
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
                })),
        )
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

/// The Archived view (`app.md` §7): a `← Back to sessions` row, then the
/// archived sessions of the open workspaces by time under the day groups, each
/// row with its workspace's name and the time for its tooltip. Needs you is not
/// drawn here.
fn archived_view(
    shell: &Shell,
    window: &Window,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> Vec<AnyElement> {
    let mut out = vec![back_row(shell, window, t, cx).into_any_element()];
    let days = shell.archived_view();
    if days.is_empty() {
        out.push(
            div()
                .id("archived-empty")
                .test_support()
                .px(px(12.))
                .py(px(8.))
                .slot(Slot::Meta, t)
                .text_color(t.hint)
                .child("Nothing is archived")
                .into_any_element(),
        );
        return out;
    }
    let mut number = 0_usize;
    for (at, (age, rows)) in days.iter().enumerate() {
        out.push(age_heading(at, *age, t).into_any_element());
        for row in rows {
            out.push(archived_row(number, row, shell, window, t, cx).into_any_element());
            number += 1;
        }
    }
    out
}

/// The heading of a day group, in `hint` as every heading.
fn age_heading(at: usize, age: Age, t: &Tokens) -> impl IntoElement {
    div()
        .id(("age", at))
        .test_support()
        .flex_none()
        .aria_label(SharedString::from(age.heading()))
        .pl(px(12.))
        .pt(px(space::L))
        .pb(px(space::S))
        .slot(Slot::Meta, t)
        .strong()
        .text_color(t.hint)
        .child(age.heading())
}

/// The By time view (`app.md` §7): Needs you on top as in the workspaces, then
/// every workspace's rows together under the day groups, newest first, the
/// workspace named in each row and no workspace header. Each group folds at six
/// on its own.
fn time_view(
    shell: &Shell,
    window: &Window,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> Vec<AnyElement> {
    let sidebar = shell.sidebar(cx);
    let mut out = Vec::new();
    if !sidebar.needs.is_empty() {
        out.push(needs_heading(sidebar.needs.len(), t).into_any_element());
        for (number, (at, entry)) in sidebar.needs.iter().enumerate() {
            let place = Place {
                group: *at,
                number,
                mirror: Some(Mirror::NeedsYou),
                pinned: false,
            };
            out.push(session(place, entry.clone(), shell, window, t, cx).into_any_element());
        }
    }
    if !sidebar.pinned.is_empty() {
        let first = out.is_empty();
        out.extend(pinned_section(&sidebar.pinned, first, shell, window, t, cx));
    }
    let mut number = 0_usize;
    for (at, day) in sidebar.days.iter().enumerate() {
        out.push(age_heading(at, day.age, t).into_any_element());
        for (group, entry) in day.shown() {
            let place = Place {
                group: *group,
                number,
                mirror: None,
                pinned: false,
            };
            out.push(session(place, entry.clone(), shell, window, t, cx).into_any_element());
            number += 1;
        }
        if day.can_fold() {
            out.push(day_fold(at, day, t, cx).into_any_element());
        }
    }
    out
}

/// The row that lists the rest of a day group (`▸ N more`), or folds it away
/// again (`▾ Show fewer`).
fn day_fold(at: usize, day: &Day, t: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    let (raised, muted, text) = (t.raised, t.muted, t.text);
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
        .h(px(space::control(t.size)))
        .pl(px(11.))
        .pr(px(8.))
        .gap(px(8.))
        .items_center()
        .rounded(px(4.))
        .cursor_pointer()
        .slot(Slot::Ui, t)
        .text_color(muted)
        .hover(move |row| row.bg(raised).text_color(text))
        .child(Glyph::fold(day.all).element(t))
        .child(words)
        .on_click(cx.listener(move |shell, _, _, cx| shell.toggle_day(age, cx)))
}

/// The way back from the Archived view: `←`, `Back to sessions` and `esc`.
/// `⏎`, space and a click go back; so does `esc`.
fn back_row(
    shell: &Shell,
    window: &Window,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let handle = shell.row_handle(BACK).cloned();
    let (raised, muted, text) = (t.raised, t.muted, t.text);
    h_flex()
        .id("archived-back")
        .test_support()
        .flex_none()
        .aria_label("Back to sessions")
        .h(px(space::row(t.size)))
        .px(px(12.))
        .mt(px(8.))
        .gap(px(8.))
        .items_center()
        .rounded(px(4.))
        .cursor_pointer()
        .slot(Slot::Ui, t)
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
                    let plain = !stroke.modifiers.modified();
                    match (stroke.key.as_str(), plain) {
                        ("up", true) => shell.move_row_focus(BACK, -1, window, cx),
                        ("down", true) => shell.move_row_focus(BACK, 1, window, cx),
                        ("escape", true) => {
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
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let key = archived_key(row);
    let click_key = key.clone();
    let handle = shell.row_handle(&key).cloned();
    let shown = handle
        .as_ref()
        .is_some_and(|handle| handle.is_focused(window))
        || shell.is_hovered(&key)
        || shell.menu_is_for(&key);
    let menu_here = shell.menu_is_for(&key);
    let raised = t.raised;
    let accent_soft = t.accent_soft;
    let selected = shell.is_selected(Some(&row.id));
    let (opened, menu_row, keyed) = (row.clone(), row.clone(), row.clone());
    h_flex()
        .id(("archived-session", number))
        .test_support()
        .flex_none()
        .relative()
        .aria_label(SharedString::from(row.title.clone()))
        .aria_value(SharedString::from(row.meta.clone()))
        .h(px(space::row(t.size)))
        .pr(px(8.))
        .gap(px(8.))
        .rounded(px(4.))
        .cursor_pointer()
        .when(!menu_here && !row.meta.is_empty(), |el| {
            el.tooltip(tooltip(&row.meta))
        })
        .when(selected, |el| el.bg(accent_soft))
        .when(!selected && menu_here, |el| el.bg(raised))
        .hover(move |row| row.bg(if selected { accent_soft } else { raised }))
        .on_hover(cx.listener({
            let key = key.clone();
            move |shell, on: &bool, _, cx| shell.hover_row(&key, *on, cx)
        }))
        .when_some(handle, |el, handle| {
            el.track_focus(&handle)
                .tab_stop(true)
                .on_key_down(cx.listener({
                    let key = key.clone();
                    move |shell, event: &KeyDownEvent, window, cx| {
                        let stroke = &event.keystroke;
                        let plain = !stroke.modifiers.modified();
                        if select_key(shell, stroke, &key, window, cx) {
                            window.prevent_default();
                            cx.stop_propagation();
                            return;
                        }
                        match (stroke.key.as_str(), stroke.modifiers.platform, plain) {
                            ("up", _, true) => shell.move_row_focus(&key, -1, window, cx),
                            ("down", _, true) => shell.move_row_focus(&key, 1, window, cx),
                            // `esc` clears a selection first.
                            ("escape", _, true) => {
                                if !shell.clear_selection(cx) {
                                    shell.leave_archived(cx);
                                }
                            }
                            ("backspace" | "delete", true, _) => {
                                shell.delete_row(&keyed.id, window, cx);
                            }
                            // The context-menu key, `⇧F10` and `⌘.`.
                            ("menu" | "f10", _, _) | (".", true, _) => {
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
                    let (bounds, key) = (shell.row_bounds(), key);
                    move |bounds_of_row, _, _| {
                        bounds.borrow_mut().insert(key, bounds_of_row);
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(div().w(px(3.)).h(px(16.)).rounded(px(2.)).bg(t.clear()))
        .child(
            div()
                .id(("archived-title", number))
                .test_support()
                .flex_1()
                .min_w(px(TITLE_FLOOR))
                .truncate()
                .slot(Slot::Ui, t)
                .text_color(t.muted)
                .child(SharedString::from(row.title.clone())),
        )
        .child(workspace_label(
            ARCHIVED.workspace,
            number,
            &row.workspace,
            t,
        ))
        // The empty slot, or in its place, in the same box, the `…`.
        .children((!shown).then(|| state_slot(None).id((ARCHIVED.state, number)).test_support()))
        .children(shown.then(|| archived_actions(number, row, menu_here, t, cx)))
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
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let menu_row = row.clone();
    h_flex()
        .id((ARCHIVED.actions, number))
        .test_support()
        .flex_none()
        .child(
            more_button(ARCHIVED.more, number, menu_here, "More", t).on_click(cx.listener(
                move |shell, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    shell.open_archived_menu(&menu_row, None, window, cx);
                },
            )),
        )
}

/// The icon of a session's state, painted in its token (§5); none for a
/// session with nothing to say. The rail draws it for every state, a running
/// session's ring standing still (`Glyph::Running`) there because the rail has
/// no title to light; a row's slot draws only the states that need you
/// ([`slot_icon`]).
fn state_icon(state: State, t: &Tokens) -> Option<AnyElement> {
    match state {
        State::Idle => None,
        State::Running => Some(Glyph::Running.element(t)),
        State::Waiting => Some(Glyph::Waiting.element(t)),
        State::Stopped => Some(Glyph::StoppedEarly.element(t)),
        State::Done => Some(Glyph::Done.element(t)),
    }
}

/// What a row's slot holds: the icon of a state that needs you (waiting,
/// stopped early, done), else the git icon of the folder the session works in
/// (`hint`, `warn` or `ahead`), else nothing. A running or idle session has no
/// state icon here: a running one is told by the light on its title.
pub(super) fn slot_icon(state: State, git: Option<&Status>, t: &Tokens) -> Option<AnyElement> {
    if state.needs_you() {
        return state_icon(state, t);
    }
    git.map(|git| icons::git(git.standing(), t))
}

/// Whether [`slot_icon`] gives the git icon: no state needs you, and the folder
/// is a repository.
pub(super) fn slot_holds_git(state: State, git: Option<&Status>) -> bool {
    !state.needs_you() && git.is_some()
}

/// The slot at a row's right end: 22 px square, the same box as the `…` that
/// takes its place, holding `content` in the middle of it.
pub(super) fn state_slot(content: Option<AnyElement>) -> gpui_kit::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(22.))
        .children(content)
}

/// A row's workspace, in `hint`, between its title and its slot. The title
/// keeps [`TITLE_FLOOR`], so the label takes what is left and no more than
/// [`WORKSPACE_LABEL`], cut to `…` (a name that fits in that room shows whole).
pub(super) fn workspace_label(
    id: &'static str,
    number: usize,
    name: &str,
    t: &Tokens,
) -> impl IntoElement {
    div()
        .id((id, number))
        .test_support()
        .flex_shrink_1()
        .min_w_0()
        .max_w(px(WORKSPACE_LABEL))
        .truncate()
        .slot(Slot::Meta, t)
        .text_color(t.hint)
        .aria_label(SharedString::from(name.to_string()))
        .child(SharedString::from(name.to_string()))
}

/// The widest a row's workspace label gets.
const WORKSPACE_LABEL: f32 = 90.;

/// The least a row's title keeps, whatever its workspace's name needs: the
/// title says which session the row is, so the label gives way to it.
pub(super) const TITLE_FLOOR: f32 = 120.;

/// A tooltip that says `words`: what a row says in words, its state or when it
/// was used and its whole branch.
fn tooltip(words: &str) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView + 'static {
    let words = SharedString::from(words.to_string());
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(words.clone()).build(window, cx)
}

/// Where a row is drawn: its workspace, its number (a workspace row's is its
/// place in the sidebar, which ids and `⌘1…9` count by; a mirror's is its
/// place in its section) and the section whose mirror of the row it is, if
/// any (Needs you, Pinned).
#[derive(Clone, Copy)]
struct Place {
    group: usize,
    number: usize,
    mirror: Option<Mirror>,
    /// The row is in Pinned: a pinned session's own row.
    pinned: bool,
}

/// The ids a row's parts are drawn under, by number: a mirrored row has names
/// of its own, so the row in its workspace keeps the plain ones.
struct Ids {
    row: &'static str,
    title: &'static str,
    /// The slot at the right end when it holds a state's icon or nothing
    /// ([`Place::git_id`] when it holds the git icon).
    state: &'static str,
    /// The workspace's name, on a row away from its workspace's header.
    workspace: &'static str,
    actions: &'static str,
    more: &'static str,
}

const PLAIN: Ids = Ids {
    row: "session",
    title: "session-title",
    state: "session-state",
    workspace: "session-workspace",
    actions: "session-actions",
    more: "session-more",
};

const MIRROR: Ids = Ids {
    row: "needs-session",
    title: "needs-title",
    state: "needs-state",
    workspace: "needs-workspace",
    actions: "needs-actions",
    more: "needs-more",
};

const PINNED: Ids = Ids {
    row: "pinned-session",
    title: "pinned-title",
    state: "pinned-state",
    workspace: "pinned-workspace",
    actions: "pinned-actions",
    more: "pinned-more",
};

const ARCHIVED: Ids = Ids {
    row: "archived-session",
    title: "archived-title",
    state: "archived-state",
    workspace: "archived-workspace",
    actions: "archived-actions",
    more: "archived-more",
};

impl Place {
    const fn ids(self) -> &'static Ids {
        match (self.mirror, self.pinned) {
            (Some(Mirror::NeedsYou), _) => &MIRROR,
            (None, true) => &PINNED,
            (None, false) => &PLAIN,
        }
    }

    /// The id of the row's slot while it holds the git icon: the state's id
    /// says a state's icon, or nothing.
    const fn git_id(self) -> &'static str {
        match (self.mirror, self.pinned) {
            (Some(Mirror::NeedsYou), _) => "needs-git",
            (None, true) => "pinned-git",
            (None, false) => "session-git",
        }
    }

    /// The key the row's handle, bounds and hover are kept under.
    fn key(self, entry: &Entry) -> String {
        mirror_key(self.mirror, entry)
    }
}

/// A click that selects instead of opening (`app.md` §7): `⌘`-click takes the
/// row in or out of the selection, `⇧`-click selects from the row last clicked.
/// Whether it was one; on a row with no id (a session not saved yet) it does
/// nothing, and is still the selection's.
fn select_click(
    shell: &mut Shell,
    event: &ClickEvent,
    key: &str,
    id: Option<&str>,
    cx: &mut Context<Shell>,
) -> bool {
    let keys = event.modifiers();
    if !keys.platform && !keys.shift {
        return false;
    }
    if let Some(id) = id {
        if keys.platform {
            shell.toggle_selected(key, id, cx);
        } else {
            shell.select_to(key, cx);
        }
    }
    true
}

/// A key of the row `key` that selects: `⇧↓` and `⇧↑` extend the selection
/// from the row, `⌘A` selects every row drawn. Whether it was one.
fn select_key(
    shell: &mut Shell,
    stroke: &Keystroke,
    key: &str,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> bool {
    let keys = stroke.modifiers;
    match stroke.key.as_str() {
        which @ ("up" | "down") if keys.shift && !keys.platform && !keys.control && !keys.alt => {
            shell.extend_selection(key, if which == "up" { -1 } else { 1 }, window, cx);
            true
        }
        "a" if keys.platform && !keys.shift && !keys.control && !keys.alt => {
            shell.select_all(cx);
            true
        }
        _ => false,
    }
}

/// One session's row, in the workspace at `place.group`: its title, its
/// workspace's name where the row is away from the workspace's header, and at
/// the right end the slot (the icon of a state that needs you, else the git icon
/// of its folder); under the pointer or with the keyboard on it the slot gives
/// way to `…` (the row keeps its height). A running session's title carries the
/// light where the shell last put it. The row's tooltip is its meta, and while
/// it is renamed the title is a field. A mirrored row (in Needs you) is not renamed: the title is
/// edited in the row of its workspace.
fn session(
    place: Place,
    entry: Entry,
    shell: &Shell,
    window: &Window,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let Place {
        group,
        number,
        mirror,
        ..
    } = place;
    let ids = place.ids();
    let (slot, id) = (entry.slot, entry.id.clone());
    let raised = t.raised;
    let accent_soft = t.accent_soft;
    let key = place.key(&entry);
    let click_key = key.clone();
    let renaming = mirror.is_none()
        && shell
            .renaming()
            .is_some_and(|renaming| id.as_deref() == Some(renaming.id()) && !renaming.in_strip());
    let handle = shell.row_handle(&key).cloned();
    let acts_shown = handle
        .as_ref()
        .is_some_and(|handle| handle.is_focused(window))
        || shell.is_hovered(&key)
        || shell.menu_is_for(&key);
    let menu_here = shell.menu_is_for(&key);
    let selected = shell.is_selected(id.as_deref());
    let title = if renaming {
        shell
            .renaming()
            .map(|renaming| rename_field(number, renaming, t, cx).into_any_element())
    } else {
        None
    }
    .unwrap_or_else(|| {
        let name = div()
            .id((ids.title, number))
            .test_support()
            .flex_1()
            .min_w(px(TITLE_FLOOR))
            .truncate()
            .slot(Slot::Ui, t)
            .text_color(if entry.current { t.text } else { t.muted });
        // The light on a running session's title, where the shell last put it.
        match slot.and_then(|slot| shell.glow(slot)) {
            Some(head) if entry.state == State::Running => name
                .child(
                    StyledText::new(SharedString::from(entry.title.clone()))
                        .with_highlights(glint::marks(&entry.title, head, t)),
                )
                .into_any_element(),
            _ => name
                .child(SharedString::from(entry.title.clone()))
                .into_any_element(),
        }
    });
    let menu_entry = entry.clone();
    h_flex()
        .id((ids.row, number))
        .test_support()
        .flex_none()
        .relative()
        .aria_label(SharedString::from(entry.title.clone()))
        .aria_value(SharedString::from(entry.meta.clone()))
        .aria_selected(entry.current)
        .h(px(space::row(t.size)))
        .pr(px(8.))
        .gap(px(8.))
        .rounded(px(4.))
        .cursor_pointer()
        .when(!renaming && !menu_here && !entry.meta.is_empty(), |el| {
            el.tooltip(tooltip(&entry.meta))
        })
        // The current row is `raised` alone (§5: no glyph for focus); a
        // selected row is `accent_soft`, current or not.
        .when(selected, |el| el.bg(accent_soft))
        .when(!selected && (entry.current || menu_here), |el| {
            el.bg(t.raised)
        })
        .hover(move |row| row.bg(if selected { accent_soft } else { raised }))
        .on_hover(cx.listener({
            let key = key.clone();
            move |shell, on: &bool, _, cx| shell.hover_row(&key, *on, cx)
        }))
        .when_some(handle, |row, handle| {
            row.track_focus(&handle)
                .tab_stop(true)
                .on_key_down(cx.listener({
                    let (key, entry) = (key.clone(), entry.clone());
                    move |shell, event: &KeyDownEvent, window, cx| {
                        // The field has its own keys.
                        if shell.renaming().is_some() {
                            return;
                        }
                        let stroke = &event.keystroke;
                        let id = entry.id.as_deref();
                        let plain = !stroke.modifiers.modified();
                        if select_key(shell, stroke, &key, window, cx) {
                            window.prevent_default();
                            cx.stop_propagation();
                            return;
                        }
                        match (stroke.key.as_str(), stroke.modifiers.platform, plain) {
                            ("up", _, true) => shell.move_row_focus(&key, -1, window, cx),
                            ("down", _, true) => shell.move_row_focus(&key, 1, window, cx),
                            // `esc` clears a selection first.
                            ("escape", _, true) => shell.escape_rows(cx),
                            // `⏎` and space open it: the click GPUI makes of them.
                            ("f2", _, true) if mirror.is_none() => {
                                if let Some(id) = id {
                                    shell.rename_session(id, window, cx);
                                }
                            }
                            ("backspace" | "delete", true, _) => {
                                if let Some(id) = id {
                                    shell.delete_row(id, window, cx);
                                }
                            }
                            // The context-menu key, `⇧F10` and `⌘.`.
                            ("menu" | "f10", _, _) | (".", true, _) => {
                                shell.open_menu(group, &entry, mirror, None, window, cx);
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
                shell.open_menu(group, &menu_entry, mirror, Some(event.position), window, cx);
            }),
        )
        // Where the row is laid out, for its menu to hang from.
        .child(
            gpui_kit::canvas(
                {
                    let (bounds, key) = (shell.row_bounds(), key);
                    move |row, _, _| {
                        bounds.borrow_mut().insert(key, row);
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(
            div()
                .w(px(3.))
                .h(px(16.))
                .rounded(px(2.))
                .bg(if entry.current { t.accent } else { t.clear() }),
        )
        .child(title)
        .children(
            entry
                .workspace
                .as_deref()
                .filter(|_| !renaming)
                .map(|name| workspace_label(ids.workspace, number, name, t)),
        )
        // The slot, or in its place, in the same box, the `…`.
        .children((!renaming && !acts_shown).then(|| {
            let git = entry.git.as_ref();
            let id = if slot_holds_git(entry.state, git) {
                place.git_id()
            } else {
                ids.state
            };
            state_slot(slot_icon(entry.state, git, t))
                .id((id, number))
                .test_support()
        }))
        .children((acts_shown && !renaming).then(|| actions(place, &entry, menu_here, t, cx)))
        .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
            if event.is_right_click()
                || shell
                    .renaming()
                    .is_some_and(|r| id.as_deref() == Some(r.id()))
            {
                return;
            }
            // `⌘`-click and `⇧`-click select; only a saved session can be.
            if select_click(shell, event, &click_key, id.as_deref(), cx) {
                return;
            }
            shell.click_row(&click_key, cx);
            match (slot, id.clone()) {
                (Some(at), _) => shell.switch_to(at, window, cx),
                (None, Some(id)) => shell.open_session(&id, None, window, cx),
                (None, None) => {}
            }
        }))
}

/// The title as a field in its row, with an `accent` border: `⏎` saves it,
/// `esc` leaves it as it was.
fn rename_field(
    number: usize,
    renaming: &super::shell::Renaming,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    div()
        .id(("session-rename", number))
        .test_support()
        .flex_1()
        .min_w_0()
        .h(px(space::compact(t.size)))
        .px(px(6.))
        .flex()
        .items_center()
        .border_1()
        .border_color(t.accent)
        .rounded(px(4.))
        .bg(t.bg)
        .slot(Slot::Ui, t)
        .text_color(t.text)
        .aria_label("Session title")
        .on_action(cx.listener(|shell, _: &Escape, window, cx| {
            shell.finish_rename(false, window, cx);
        }))
        .child(
            div().w_full().child(
                Input::new(&renaming.input)
                    .appearance(false)
                    .bordered(false)
                    .aria_label("Session title"),
            ),
        )
}

/// The `…` that takes a row's slot's place under the pointer or with the
/// keyboard on it, or while its menu is open: the same 22 px box, one button,
/// the row's menu (Rename among its items, and on `F2`).
fn actions(
    place: Place,
    entry: &Entry,
    menu_here: bool,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let Place {
        group,
        number,
        mirror,
        ..
    } = place;
    let ids = place.ids();
    let menu_entry = entry.clone();
    h_flex()
        .id((ids.actions, number))
        .test_support()
        .flex_none()
        .child(
            more_button(ids.more, number, menu_here, "More", t).on_click(cx.listener(
                move |shell, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    shell.open_menu(group, &menu_entry, mirror, None, window, cx);
                },
            )),
        )
}

/// A `…`: 22 px, in `muted` (`text` on `raised` while its menu is open or under
/// the pointer), named `label` to a screen reader. A row's and a workspace
/// header's are this one.
fn more_button(
    id: &'static str,
    number: usize,
    on: bool,
    label: impl Into<SharedString>,
    t: &Tokens,
) -> impl gpui_kit::StatefulInteractiveElement + IntoElement {
    let (raised, muted, text) = (t.raised, t.muted, t.text);
    div()
        .id((id, number))
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(22.))
        .rounded(px(4.))
        .cursor_pointer()
        .text_color(if on { text } else { muted })
        .when(on, |button| button.bg(raised))
        .hover(move |button| button.bg(raised).text_color(text))
        .aria_label(label)
        .child(Chrome::More.icon())
}

/// What the search found: each session with its title, when it was used and
/// the words around the match in its transcript.
fn results(shell: &Shell, t: &Tokens, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let hits = shell.results(cx);
    if hits.is_empty() {
        return vec![div()
            .id("no-results")
            .test_support()
            .px(px(12.))
            .py(px(8.))
            .slot(Slot::Meta, t)
            .text_color(t.hint)
            .child("No session says that")
            .into_any_element()];
    }
    hits.into_iter()
        .enumerate()
        .map(|(at, hit)| result(at, hit, t, cx).into_any_element())
        .collect()
}

/// One match of the search; the words the memory capability matched in its
/// quote (`TranscriptHit::matched`) carry `accent_soft`.
fn result(at: usize, hit: Hit, t: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    let raised = t.raised;
    let folder = hit
        .cwd
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let opened = hit.clone();
    let archived = hit.archived;
    v_flex()
        .id(("result", at))
        .test_support()
        .px(px(12.))
        .py(px(6.))
        .gap(px(2.))
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |row| row.bg(raised))
        .child(
            h_flex()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .slot(Slot::Ui, t)
                        .text_color(t.text)
                        .child(hit.title),
                )
                .child({
                    let meta = SharedString::from(if archived {
                        format!("{folder} · {} · archived", hit.when)
                    } else {
                        format!("{folder} · {}", hit.when)
                    });
                    div()
                        .id(("result-meta", at))
                        .test_support()
                        .flex_none()
                        .slot(Slot::Meta, t)
                        .text_color(t.hint)
                        .aria_label(meta.clone())
                        .child(meta)
                }),
        )
        .children(hit.quote.map(|quote| {
            // The capability's own range, kept only where it is a piece of the
            // quote on character boundaries.
            let matched = hit.matched;
            let marked: Vec<_> = quote
                .get(matched.clone())
                .filter(|words| !words.is_empty())
                .map(|_| matched)
                .into_iter()
                .collect();
            let words = marked
                .iter()
                .map(|range| quote[range.clone()].to_string())
                .collect::<Vec<_>>()
                .join(", ");
            let mark = HighlightStyle {
                background_color: Some(t.accent_soft),
                color: Some(t.text),
                ..HighlightStyle::default()
            };
            div()
                .id(("quote", at))
                .test_support()
                .slot(Slot::Meta, t)
                .text_color(t.muted)
                .line_clamp(2)
                .aria_label(SharedString::from(quote.clone()))
                .aria_value(SharedString::from(words))
                .child(
                    StyledText::new(SharedString::from(quote))
                        .with_highlights(marked.into_iter().map(|range| (range, mark))),
                )
        }))
        .on_click(cx.listener(move |shell, _, window, cx| {
            shell.open_hit(&opened, window, cx);
        }))
}

/// The sidebar under [`super::shell::COMPACT_BELOW`] (§7): a rail of state
/// icons. The window controls in its top row, a search that opens the
/// palette, then each workspace as its initial (with what finished unseen in
/// it) over its sessions, one icon each, and at the foot the toggle that
/// hides it. A session with nothing to say is a dot; the current one carries
/// the `accent` bar and `raised`, as in the full sidebar.
fn rail(shell: &Shell, t: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    let sidebar = shell.sidebar(cx);
    let mut body: Vec<AnyElement> = Vec::new();
    // Needs you's rows first, then a rule, as the full sidebar has its section.
    for (number, (_, entry)) in sidebar.needs.iter().enumerate() {
        body.push(rail_session(number, &MIRROR, entry.clone(), t, cx).into_any_element());
    }
    if !sidebar.needs.is_empty() {
        body.push(
            div()
                .id("needs-rule")
                .test_support()
                .flex_none()
                .mx_auto()
                .mt(px(6.))
                .w(px(24.))
                .h(px(1.))
                .bg(t.line)
                .into_any_element(),
        );
    }
    let mut number = 0_usize;
    // The open sessions alone: the saved ones are the sidebar's, and the
    // palette's Sessions group searches them.
    for (at, listing) in sidebar.groups {
        let group = &shell.groups()[at];
        body.push(rail_group(at, group, t).into_any_element());
        // A pinned session is listed with its workspace here: the rail has no
        // Pinned section.
        for entry in listing
            .by_activity()
            .into_iter()
            .filter(|entry| entry.slot.is_some())
        {
            body.push(rail_session(number, &PLAIN, entry, t, cx).into_any_element());
            number += 1;
        }
    }
    let top = top_row("rail-top", None, t, cx);
    let (raised, muted, text) = (t.raised, t.muted, t.text);
    let tool = |id: &'static str, label: &'static str, chrome: Chrome, act: Act| {
        div()
            .id(id)
            .test_support()
            .flex()
            .items_center()
            .justify_center()
            .size(px(28.))
            .rounded(px(4.))
            .cursor_pointer()
            .text_color(muted)
            .hover(move |button| button.bg(raised).text_color(text))
            .aria_label(label)
            .child(chrome.button_icon())
            .on_click(cx.listener(move |_, _, window, cx| {
                window.dispatch_action(Box::new(Do(act)), cx);
            }))
    };
    v_flex()
        .id("sidebar")
        .test_support()
        .w(px(RAIL_WIDTH))
        .h_full()
        .flex_none()
        .items_center()
        .bg(t.sunk)
        .border_r_1()
        .border_color(t.line)
        .child(top)
        .child(
            v_flex()
                .mt(px(4.))
                .mb(px(6.))
                .gap(px(4.))
                .child(tool(
                    "rail-search",
                    "Search sessions",
                    Chrome::Search,
                    Act::SearchSessions,
                ))
                .child(tool(
                    "rail-open-workspace",
                    OPEN_WORKSPACE,
                    Chrome::OpenWorkspace,
                    Act::OpenWorkspace,
                )),
        )
        .child(
            v_flex()
                .id("sessions")
                .flex_1()
                .min_h_0()
                .w_full()
                .overflow_y_scroll()
                .px(px(6.))
                .gap(px(2.))
                .children(body),
        )
        .child(
            div()
                .flex_none()
                .w_full()
                .py(px(8.))
                .flex()
                .justify_center()
                .border_t_1()
                .border_color(t.line)
                .child(tool(
                    "rail-hide",
                    "Hide the sidebar",
                    Chrome::Sidebar,
                    Act::ToggleSidebar,
                )),
        )
}

/// A workspace in the rail: its initial.
fn rail_group(at: usize, group: &crate::directory::Group, t: &Tokens) -> impl IntoElement {
    let name = group.name.clone();
    let initial: SharedString = name
        .chars()
        .next()
        .map(|first| first.to_uppercase().collect::<String>())
        .unwrap_or_default()
        .into();
    div()
        .id(("group", at))
        .test_support()
        .relative()
        .flex_none()
        .mt(px(10.))
        .mb(px(2.))
        .mx_auto()
        .size(px(26.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .bg(t.raised)
        .slot(Slot::Meta, t)
        .strong()
        .text_color(t.muted)
        .aria_label(SharedString::from(name))
        .aria_value(SharedString::from(group.branch.clone().unwrap_or_default()))
        .child(initial)
}

/// What the rail's row says for a screen reader: the row's meta, and the
/// workspace after it for a row of Needs you, which the rail draws without the
/// label the sidebar gives it.
fn rail_words(entry: &Entry) -> String {
    match &entry.workspace {
        Some(name) => format!("{} · {name}", entry.meta),
        None => entry.meta.clone(),
    }
}

/// A session in the rail: its state's icon, or a dot. `ids` are the names of
/// the row in its place: a workspace's (`PLAIN`) or Needs you's (`MIRROR`).
fn rail_session(
    number: usize,
    ids: &Ids,
    entry: Entry,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let (slot, id) = (entry.slot, entry.id.clone());
    let raised = t.raised;
    h_flex()
        .id((ids.row, number))
        .test_support()
        .relative()
        .aria_label(SharedString::from(entry.title.clone()))
        .aria_value(SharedString::from(rail_words(&entry)))
        .aria_selected(entry.current)
        .h(px(space::row(t.size)))
        .w_full()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .cursor_pointer()
        .when(entry.current, |el| el.bg(t.raised))
        .hover(move |row| row.bg(raised))
        .child(
            div()
                .absolute()
                .left_0()
                .w(px(3.))
                .h(px(16.))
                .rounded(px(2.))
                .bg(if entry.current { t.accent } else { t.clear() }),
        )
        .child(
            div()
                .id((ids.state, number))
                .test_support()
                .w(px(14.))
                .h(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .child(state_icon(entry.state, t).unwrap_or_else(|| {
                    div()
                        .size(px(6.))
                        .rounded(px(3.))
                        .bg(t.hint)
                        .into_any_element()
                })),
        )
        .on_click(
            cx.listener(move |shell, _, window, cx| match (slot, id.clone()) {
                (Some(at), _) => shell.switch_to(at, window, cx),
                (None, Some(id)) => shell.open_session(&id, None, window, cx),
                (None, None) => {}
            }),
        )
}

/// The sidebar's right edge (§7): a 6 px zone over the rule between it and the
/// centre column, under the title row so it never takes a press that moves the
/// window. Held and dragged it sets the sidebar's width; a double click puts
/// it back to [`WIDTH`]. The shell draws it over both columns, so the half
/// over the centre column is pressed too; `width` is the sidebar's.
pub(super) fn edge(width: f32, cx: &mut Context<Shell>) -> impl IntoElement {
    div()
        .id("sidebar-edge")
        .absolute()
        .top(TITLE_BAR_HEIGHT)
        .bottom_0()
        .left(px(width - 3.))
        .w(px(6.))
        .cursor_col_resize()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|shell, _: &MouseDownEvent, _, cx| {
                shell.hold_sidebar_edge();
                cx.stop_propagation();
            }),
        )
        .on_double_click(cx.listener(|shell, _: &ClickEvent, window, cx| {
            shell.reset_sidebar_width(window, cx);
        }))
        // After `on_double_click`, which is implemented for `Stateful` only.
        .test_support()
}

/// A 24 px toggle of a panel in the window's corner: a `hint` icon, `raised`
/// under the pointer, a tooltip that says what it does (never its key); a
/// press asks for what the key asks for.
pub(super) fn panel_toggle(
    id: &'static str,
    chrome: Chrome,
    label: &'static str,
    act: Act,
    t: &Tokens,
) -> impl IntoElement {
    corner_button(
        id,
        chrome.icon(),
        label,
        label.to_string(),
        t,
        move |_, window, cx| {
            window.dispatch_action(Box::new(Do(act)), cx);
        },
    )
}

/// A corner button and the icon in it: the size of every icon-only button
/// of the window (the review pane's toolbar too), a step over the 14 px of
/// the icons beside text, and inside the 34 px strip. It holds no text, so it
/// stays this size at every text size.
const CORNER: f32 = 28.;
const CORNER_ICON: f32 = 16.;

/// The button of [`panel_toggle`] with a press of its own: the sheet's close
/// `×` is one.
pub(super) fn corner_button(
    id: &'static str,
    icon: Icon,
    label: &'static str,
    tip: String,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    corner_control(id, icon, label, tip, Corner::Button, t, on_click)
}

/// One of a set of corner buttons, of which one is on (the strip's view
/// switch): the same button, and the one in use is on `raised` with its icon
/// painted by the caller in `accent`.
pub(super) fn corner_choice(
    id: &'static str,
    icon: Icon,
    label: &'static str,
    on: bool,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    corner_control(
        id,
        icon,
        label,
        label.to_string(),
        Corner::Choice(on),
        t,
        on_click,
    )
}

/// What a corner button is: a press, one of a set of which one is on, or dead.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Corner {
    Button,
    Choice(bool),
    Dead,
}

/// A corner button that may have nowhere to go: then it is `line`, with no
/// pointer cursor, no hover and no click, and keeps its tooltip and its label.
/// Its press still never starts a drag of the window.
fn corner_control(
    id: &'static str,
    icon: Icon,
    label: &'static str,
    tip: String,
    kind: Corner,
    t: &Tokens,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (raised, text) = (t.raised, t.text);
    let enabled = kind != Corner::Dead;
    div()
        .id(id)
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(CORNER))
        .rounded(px(5.))
        .text_color(if enabled { t.hint } else { t.line })
        .when(kind == Corner::Choice(true), |button| button.bg(raised))
        .when_some(
            match kind {
                Corner::Choice(on) => Some(on),
                _ => None,
            },
            gpui_kit::StatefulInteractiveElement::aria_selected,
        )
        .when(enabled, |button| {
            button
                .cursor_pointer()
                .hover(move |button| button.bg(raised).text_color(text))
                .on_click(on_click)
        })
        .aria_label(label)
        // A press on it is no press on the strip it sits in: it never starts
        // a drag of the window.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
        })
        .child(gpui_kit::component::Sizable::with_size(
            icon,
            px(CORNER_ICON),
        ))
}

/// The sidebar's toggle (`⌘B`): in the sidebar's top row, beside the window
/// controls, and, once it is hidden, in the gutter where they stay.
pub(super) fn toggle_sidebar(id: &'static str, hidden: bool, t: &Tokens) -> impl IntoElement {
    let words = if hidden {
        "Show sidebar"
    } else {
        "Hide sidebar"
    };
    panel_toggle(id, Chrome::Sidebar, words, Act::ToggleSidebar, t)
}

/// The top row's buttons after the window controls: the sidebar's toggle where
/// this row holds it (`toggle` is its id and whether it shows the sidebar
/// hidden), then Back and Forward.
pub(super) fn title_buttons(
    shell: &Shell,
    toggle: Option<(&'static str, bool)>,
    t: &Tokens,
) -> impl IntoElement {
    h_flex()
        .id("title-buttons")
        .test_support()
        .gap(px(4.))
        .items_center()
        .flex_none()
        .children(toggle.map(|(id, hidden)| toggle_sidebar(id, hidden, t).into_any_element()))
        .child(history_button(shell, Way::Back, t))
        .child(history_button(shell, Way::Forward, t))
}

/// Back or Forward (`⌘[`, `⌘]`): a `hint` chevron that asks for what the key
/// asks for, `line` and dead while there is nowhere to go.
fn history_button(shell: &Shell, way: Way, t: &Tokens) -> impl IntoElement {
    let (id, chrome) = match way {
        Way::Back => ("history-back", Chrome::HistoryBack),
        Way::Forward => ("history-forward", Chrome::HistoryForward),
    };
    corner_control(
        id,
        chrome.icon(),
        way.words(),
        way.words().to_string(),
        if shell.can_go(way) {
            Corner::Button
        } else {
            Corner::Dead
        },
        t,
        move |_, window, cx| {
            window.dispatch_action(Box::new(Do(Act::Go(way))), cx);
        },
    )
}
