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
//! Where the window is too narrow for it beside the session
//! (`shell::docks_in`), the sidebar floats: it is closed, and the toggle (or
//! `⌘B`) draws the same sidebar over the window's left side, with a shadow,
//! the session under it unmoved, until a session is chosen, `esc`, a press
//! outside it, or the toggle again ([`floating`]).
//!
//! With the sidebar hidden (`⌘B`) the window controls sit at the left of the
//! strip over the transcript (`views/strip.rs`) with the toggle, Back and
//! Forward beside them and the current session's title and workspace in muted
//! after it, so the folder is never out of sight.

mod archived;
mod corner;
mod head;
mod headings;
mod results;
mod session_row;
mod time_view;

use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::component::{h_flex, v_flex, TitleBar, TITLE_BAR_HEIGHT};
use gpui_kit::{
    div, px, AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::shell::{Mirror, Shell, TopRow};
use crate::keymap::{self, KeyName};
use crate::theme::{space, tokens, TextRole, Tokens, Type as _};
use archived::{archived_view, current_mark};
pub(super) use corner::{corner_button, corner_choice};
use corner::{corner_control, Corner, CornerButton};
use head::search_field;
pub(super) use head::{panel_toggle, title_buttons};
use headings::{count_pill, fold, header, pinned_section};
use results::results;
use session_row::{more_button, select_click, select_key, session, tooltip, RowPlace, ARCHIVED};
pub(super) use session_row::{slot_icon, state_slot, workspace_label, TITLE_FLOOR};
use time_view::{age_heading, time_view};

/// The sidebar's width until its right edge is dragged, and what a double
/// click on the edge puts it back to.
pub(super) const WIDTH: f32 = 260.;

/// The least and the most the sidebar may be dragged to: under 200 px a row's
/// title keeps too few words, over 420 px the list competes with the
/// transcript.
pub(super) const WIDTH_RANGE: (f32, f32) = (200., 420.);

/// What a drag in the sidebar carries: the workspace at this place.
#[derive(Debug, Clone)]
struct Drag(usize);

/// What follows the pointer while something is dragged: its name.
struct Ghost {
    label: SharedString,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tokens = *tokens(cx);
        div()
            .px(px(10.))
            .py(px(space::XS))
            .rounded(px(4.))
            .border_1()
            .border_color(tokens.line)
            .bg(tokens.raised)
            .slot(TextRole::Ui, &tokens)
            .text_color(tokens.text)
            .child(self.label.clone())
    }
}

/// The room `TitleBar` keeps on its left for the window controls.
const CONTROLS_ROOM: f32 = if cfg!(target_os = "macos") { 80. } else { 12. };

/// The sidebar's top row: `TitleBar`, for the window controls, holding a row
/// that takes every press on it, the controls' room included, so `TitleBar`'s
/// own window move never starts; the shell's does, only while the press is
/// held (`TopRow::moves_window`). The row runs from the window's edge to the
/// sidebar's.
fn top_row(
    id: &'static str,
    content: AnyElement,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> TitleBar {
    let row = h_flex()
        .id(id)
        .h_full()
        .items_center()
        .ml(px(-CONTROLS_ROOM))
        .flex_1()
        .pl(px(CONTROLS_ROOM));
    TitleBar::new()
        .bg(tokens.sunk)
        .border_b_0()
        .child(TopRow::moves_window(row, cx).test_support().child(content))
}

/// The sidebar floating over the window (§7), where the window is too narrow
/// for it beside the session: the same sidebar, as wide as its edge was
/// dragged, over a layer that closes it on a press outside it. `esc` closes
/// it too, unless the search holds words (the field clears them first).
pub(super) fn floating(
    shell: &Shell,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let searching = !shell.search().query().trim().is_empty();
    div()
        .id("sidebar-float")
        .test_support()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        // A press outside the sidebar closes it, and goes no further.
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|shell, _: &MouseDownEvent, _, cx| {
                shell.close_float(cx);
                cx.stop_propagation();
            }),
        )
        .child(
            div()
                .id("sidebar-float-panel")
                .absolute()
                .top_0()
                .left_0()
                .h_full()
                .shadow_lg()
                // Its own presses stay with it.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_key_down(cx.listener(move |shell, event: &KeyDownEvent, _, cx| {
                    if KeyName::Escape.is(&event.keystroke) && !searching {
                        shell.close_float(cx);
                        cx.stop_propagation();
                    }
                }))
                .child(render(shell, window, cx)),
        )
}

/// The sidebar, docked beside the session or floating over the window.
pub(super) fn render(shell: &Shell, window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let tokens = *tokens(cx);
    let width = if shell.dock().floats() {
        shell.dock().float_width()
    } else {
        shell.dock().width()
    };
    let searching = !shell.search().query().trim().is_empty();
    let body = if searching {
        results(shell, &tokens, cx)
    } else if shell.lists().archived_shown() {
        archived_view(shell, window, &tokens, cx)
    } else if shell.lists().time_shown() {
        time_view(shell, window, &tokens, cx)
    } else {
        groups(shell, window, &tokens, cx)
    };
    v_flex()
        .id("sidebar")
        .test_support()
        // Where `⇧⇥` moves the row focus back, not the permission mode
        // (`keymap::bind`).
        .key_context(keymap::SIDEBAR)
        .w(px(width))
        .h_full()
        .flex_none()
        .bg(tokens.sunk)
        .border_r_1()
        .border_color(tokens.line)
        // The window controls sit in the sidebar's top row, the sidebar's
        // toggle, Back and Forward after them; the row moves the window.
        .child(top_row(
            "sidebar-top",
            title_buttons(shell, Some(("sidebar-toggle", false)), &tokens).into_any_element(),
            &tokens,
            cx,
        ))
        .child(search_field(shell, window, &tokens, cx))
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

/// Needs you, then the workspaces and their sessions.
fn groups(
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
        out.push(gap(sidebar.groups.len()).into_any_element());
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
        out.push(gap(sidebar.groups.len() + 1).into_any_element());
    }
    let mut number = 0_usize;
    for (at, listing) in &sidebar.groups {
        let at = *at;
        let group = &shell.lists().groups()[at];
        out.push(header(at, out.is_empty(), shell, window, tokens, cx).into_any_element());
        // A collapsed workspace is its header alone: no rows, no fold row.
        let rows = if group.collapsed {
            &[][..]
        } else {
            listing.shown()
        };
        for entry in rows {
            let place = RowPlace {
                group: at,
                number,
                mirror: None,
                pinned: false,
            };
            out.push(session(place, entry.clone(), shell, window, tokens, cx).into_any_element());
            number += 1;
        }
        if listing.can_fold() && !group.collapsed {
            out.push(fold(at, listing, tokens, cx).into_any_element());
        }
        out.push(gap(at).into_any_element());
    }
    out
}

/// The heading of the Needs you section: `Needs you` in `hint`, as every
/// heading, and how many rows it mirrors in an `accent_soft` pill.
fn needs_heading(count: usize, tokens: &Tokens) -> impl IntoElement {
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
        .pt(px(space::LARGE))
        .pb(px(space::SMALL))
        .child(
            div()
                .slot(TextRole::Meta, tokens)
                .strong()
                .text_color(tokens.hint)
                .child("Needs you"),
        )
        .child(count_pill(count, tokens))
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
