//! The sidebar (`app.md` §7): 260 px of `sunk` running to the window's top
//! edge, the window controls in its top row with the sidebar's toggle at its
//! right, a search over every session's title and transcript, then each open
//! workspace as a group (its name, its branch and a new-session button): its
//! open sessions first, each with the state its agent is in, then its saved
//! sessions under TODAY, YESTERDAY, LAST 7 DAYS and OLDER, the newest eight
//! and a `Show all (N)` row. At the foot Open workspace…, Settings, Skills and
//! Help. The current session carries the `accent` bar.
//!
//! A row is a glyph, a title and, at the right, its meta (when it was used,
//! or what it is doing); under the pointer, or with the keyboard on it, the
//! meta gives way to a pencil (Rename) and `…` (its menu, also on a right
//! click). Drag a workspace by its header, or a session by its row, to arrange
//! them within their group (kept between launches); a workspace's header
//! counts the turns that finished since you last looked at it. Under 1180 px
//! the window shows the open sessions as a rail of state icons ([`rail`]);
//! `⌘B` hides it as well.
//!
//! With the sidebar hidden (`⌘B`) the window controls sit at the left of the
//! strip over the transcript (`views/strip.rs`) with the toggle beside them and
//! the current session's title and workspace in muted after it, so the folder
//! is never out of sight.

use gpui_kit::component::input::{Escape, IndentInline, Input, MoveDown};
use gpui_kit::component::{h_flex, v_flex, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, AppContext as _, ClickEvent, Context, FontWeight, HighlightStyle,
    InteractiveElement as _, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    StyledText, TestSupportExt as _, Window,
};

use agent::commands::Builtin;

use super::keycap::keycap;
use super::shell::{Hit, Shell};
use crate::directory::{Entry, Listing, Span, State};
use crate::icons::{self, Chrome, Glyph};
use crate::keymap::{self, Act, Do};
use crate::theme::{mono, tokens, Tokens};

/// The sidebar's width.
pub(super) const WIDTH: f32 = 260.;

/// The rail's width under [`super::shell::COMPACT_BELOW`]: the window
/// controls fit in its top row.
pub(super) const RAIL_WIDTH: f32 = 72.;

/// What a drag in the sidebar carries.
#[derive(Debug, Clone)]
enum Drag {
    /// The workspace at this place.
    Workspace(usize),
    /// A saved session, of the workspace at `group`, in the group of days
    /// `span` (none for an open one): it moves within its own.
    Session {
        group: usize,
        id: String,
        span: Option<crate::sessions::Age>,
    },
}

/// What follows the pointer while something is dragged: its name.
struct Ghost {
    label: SharedString,
}

impl Render for Ghost {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = *tokens(cx);
        div()
            .px(px(10.))
            .py(px(5.))
            .rounded(px(4.))
            .border_1()
            .border_color(t.line)
            .bg(t.raised)
            .text_size(px(13.))
            .text_color(t.text)
            .child(self.label.clone())
    }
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
    } else {
        groups(shell, window, &t, cx)
    };
    v_flex()
        .id("sidebar")
        .test_support()
        .w(px(WIDTH))
        .h_full()
        .flex_none()
        .bg(t.sunk)
        .border_r_1()
        .border_color(t.line)
        // The window controls sit in the sidebar's top row, the sidebar's
        // toggle at its right; the row moves the window.
        .child(
            TitleBar::new().bg(t.sunk).border_b_0().child(
                h_flex()
                    .w_full()
                    .justify_end()
                    .pr(px(10.))
                    .child(toggle_sidebar("sidebar-toggle", false, &t)),
            ),
        )
        .child(search_field(shell, &t, cx))
        .child(
            v_flex()
                .id("sessions")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .px(px(8.))
                .gap(px(2.))
                .children(body),
        )
        .child(nav(&t, cx))
        .into_any_element()
}

/// The search: a field in the shape of the board's, with its key at the
/// right.
fn search_field(shell: &Shell, t: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    h_flex()
        .id("search")
        .test_support()
        .mx(px(12.))
        .mt(px(4.))
        .mb(px(6.))
        .h(px(28.))
        .px(px(8.))
        .gap(px(6.))
        .items_center()
        .border_1()
        .border_color(t.line)
        .rounded(px(4.))
        .bg(t.bg)
        .text_size(px(12.))
        // `⇥` and `↓` go on to the rows below: the field's own actions for
        // them (indent, move down) are taken before it does.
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
        )
        .children(
            shell
                .search
                .query
                .is_empty()
                .then(|| keymap::for_act(Act::SearchSessions))
                .flatten()
                .map(|binding| keycap(binding.label(), t, false)),
        )
}

/// The workspaces and their sessions.
fn groups(shell: &Shell, window: &Window, t: &Tokens, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let mut out = Vec::new();
    let mut number = 0_usize;
    for (at, listing) in shell.listings(cx) {
        let group = &shell.groups()[at];
        let unread = shell.unread_in(at, cx);
        out.push(header(at, group, unread, shell, window, t, cx).into_any_element());
        for entry in &listing.open {
            let place = Place {
                group: at,
                number,
                span: None,
            };
            out.push(session(place, entry.clone(), shell, window, t, cx).into_any_element());
            number += 1;
        }
        for span in &listing.saved {
            out.push(heading(at, span, t).into_any_element());
            for entry in &span.entries {
                let place = Place {
                    group: at,
                    number,
                    span: Some(span.age),
                };
                out.push(session(place, entry.clone(), shell, window, t, cx).into_any_element());
                number += 1;
            }
        }
        if listing.can_widen() {
            out.push(show_all(at, &listing, t, cx).into_any_element());
        }
        out.push(end_of(at, t, cx).into_any_element());
    }
    out
}

/// The heading above a group of days: `TODAY`, `YESTERDAY`, `LAST 7 DAYS`,
/// `OLDER`, in `hint` as the palette's groups are.
fn heading(at: usize, span: &Span, t: &Tokens) -> impl IntoElement {
    div()
        .id(("span", at * 4 + span.age as usize))
        .test_support()
        .aria_label(span.age.heading())
        .px(px(12.))
        .pt(px(10.))
        .pb(px(2.))
        .text_size(px(11.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.hint)
        .child(span.age.heading())
}

/// The row that lists the rest of a workspace's saved sessions, or fewer
/// again.
fn show_all(at: usize, listing: &Listing, t: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    let (raised, muted, text) = (t.raised, t.muted, t.text);
    let words: SharedString = if listing.all {
        "Show fewer".into()
    } else {
        format!("Show all ({})", listing.total).into()
    };
    h_flex()
        .id(("show-all", at))
        .test_support()
        .aria_label(words.clone())
        .h(px(28.))
        .pl(px(37.))
        .pr(px(8.))
        .gap(px(8.))
        .items_center()
        .rounded(px(4.))
        .cursor_pointer()
        .text_size(px(12.5))
        .text_color(muted)
        .hover(move |row| row.bg(raised).text_color(text))
        // Folded while it lists the newest few, unfolded once it lists all
        // (§5: the turn's chevrons).
        .child(Glyph::fold(listing.all).element(t))
        .child(words)
        .on_click(cx.listener(move |shell, _, _, cx| shell.toggle_show_all(at, cx)))
}

/// The gap after a workspace's last row: a session dropped here goes last in
/// the workspace.
fn end_of(group: usize, t: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    let raised = t.raised;
    div()
        .id(("session-end", group))
        .test_support()
        .h(px(10.))
        .rounded(px(2.))
        .drag_over::<Drag>(move |gap, _, _, _| gap.bg(raised))
        .on_drop(cx.listener(move |shell, drag: &Drag, _, cx| {
            if let Drag::Session {
                group: from, id, ..
            } = drag
            {
                if *from == group {
                    shell.move_session(group, id, None, cx);
                }
            }
        }))
}

/// A workspace's header: its name, the turns finished since you looked, its
/// branch, and the button that starts a session in it. Under the pointer, or
/// with the keyboard on it, the branch gives way to `…` (its menu: New session,
/// Reveal folder, Close workspace), in the same place, so nothing is drawn over
/// anything. Dragged, it moves the workspace; a session dropped on it goes
/// first in it.
fn header(
    at: usize,
    group: &crate::directory::Group,
    unread: u32,
    shell: &Shell,
    window: &Window,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let path = group.path.clone();
    let name = group.name();
    let label: SharedString = format!("New session in {name}").into();
    let more_label: SharedString = format!("More for {name}").into();
    let (raised, muted, text) = (t.raised, t.muted, t.text);
    let ghost: SharedString = name.clone().into();
    let key = super::shell::group_key(at);
    let handle = shell.row_handle(&key).cloned();
    let menu_here = shell.menu_is_for_group(at);
    let shown = handle
        .as_ref()
        .is_some_and(|handle| handle.is_focused(window))
        || shell.is_hovered(&key)
        || menu_here;
    h_flex()
        .id(("group", at))
        .test_support()
        .relative()
        .on_drag(Drag::Workspace(at), move |_, _, _, cx| {
            cx.new(|_| Ghost {
                label: ghost.clone(),
            })
        })
        .drag_over::<Drag>(move |header, _, _, _| header.bg(raised))
        .on_drop(cx.listener(move |shell, drag: &Drag, _, cx| match drag {
            Drag::Workspace(from) => shell.move_workspace(*from, at, cx),
            Drag::Session { group, id, .. } if *group == at => {
                shell.move_session_first(at, id, cx);
            }
            Drag::Session { .. } => {}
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
                            ("escape", _, true) => shell.leave_rows(cx),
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
        .pl(px(12.))
        .pr(px(4.))
        // The gap after the group above ([`end_of`], with the two gaps between rows) is the space between.
        .pt(px(if at == 0 { 12. } else { 0. }))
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
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.muted)
                .child(name.to_uppercase()),
        )
        .children((unread > 0).then(|| unread_pill(at, unread, t)))
        .children(group.branch.clone().filter(|_| !shown).map(|branch| {
            div()
                .id(("branch", at))
                .test_support()
                .flex_none()
                .max_w(px(90.))
                .truncate()
                .font_family(mono(cx))
                .text_size(px(11.))
                .text_color(t.hint)
                .child(branch)
        }))
        // In the branch's place: the workspace's menu.
        .children(shown.then(|| {
            div()
                .id(("group-more", at))
                .test_support()
                .flex()
                .flex_none()
                .items_center()
                .justify_center()
                .size(px(22.))
                .rounded(px(4.))
                .cursor_pointer()
                .text_color(if menu_here { text } else { muted })
                .when(menu_here, |button| button.bg(raised))
                .hover(move |button| button.bg(raised).text_color(text))
                .aria_label(more_label)
                .child(Chrome::More.icon())
                .on_click(cx.listener(move |shell, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    shell.open_group_menu(at, None, window, cx);
                }))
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
                .child(Chrome::NewSession.icon())
                .on_click(cx.listener(move |shell, _, window, cx| {
                    shell.new_session(path.clone(), window, cx);
                })),
        )
}

/// What a workspace counts beside its name: the turns that finished since you
/// last looked at its sessions.
fn unread_pill(at: usize, count: u32, t: &Tokens) -> impl IntoElement {
    let words: SharedString = if count > 99 {
        "99+".into()
    } else {
        count.to_string().into()
    };
    div()
        .id(("unread", at))
        .test_support()
        .flex_none()
        .h(px(16.))
        .min_w(px(16.))
        .px(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .bg(t.accent_soft)
        .text_size(px(10.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.accent)
        .aria_label(SharedString::from(format!("{count} unread")))
        .child(words)
}

/// The icon of a session's state, painted in its token (§5); none for a
/// session with nothing to say. The ring stands where the session's tick has
/// it.
fn state_icon(state: State, ring: u32, t: &Tokens) -> Option<AnyElement> {
    match state {
        State::Idle => None,
        State::Running => Some(icons::ring(t, ring)),
        State::Waiting => Some(Glyph::Waiting.element(t)),
        State::Stopped => Some(Glyph::StoppedEarly.element(t)),
        State::Done => Some(Glyph::Done.element(t)),
    }
}

/// Where a row is drawn: its workspace, its number in the sidebar (ids and
/// `⌘1…9` count by it), and the group of days it is under (none for an open
/// session, which sits above them).
#[derive(Clone, Copy)]
struct Place {
    group: usize,
    number: usize,
    span: Option<crate::sessions::Age>,
}

/// One session's row, in the workspace at `place.group`: its state's glyph,
/// its title and, at the right, its meta; under the pointer or with the
/// keyboard on it the meta gives way to the pencil and `…` (the row keeps its
/// height), and while it is renamed the title is a field. A saved one is
/// dragged to another place in its group of days; dropped on a row, it goes in
/// front of it, and on the gap after the last ([`end_of`]), last.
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
        span,
    } = place;
    let (slot, id) = (entry.slot, entry.id.clone());
    let waiting = entry.state == State::Waiting;
    let raised = t.raised;
    let key = super::shell::row_key(&entry);
    let renaming = shell
        .renaming()
        .is_some_and(|renaming| id.as_deref() == Some(renaming.id()) && !renaming.in_strip());
    let handle = shell.row_handle(&key).cloned();
    let acts_shown = handle
        .as_ref()
        .is_some_and(|handle| handle.is_focused(window))
        || shell.is_hovered(&key)
        || shell.menu_is_for(&entry);
    let menu_here = shell.menu_is_for(&entry);
    let title = if renaming {
        shell
            .renaming()
            .map(|renaming| rename_field(number, renaming, t, cx).into_any_element())
    } else {
        None
    }
    .unwrap_or_else(|| {
        div()
            .id(("session-title", number))
            .test_support()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_size(px(13.))
            .text_color(if entry.current { t.text } else { t.muted })
            .child(SharedString::from(entry.title.clone()))
            .into_any_element()
    });
    let menu_entry = entry.clone();
    h_flex()
        .id(("session", number))
        .test_support()
        .relative()
        .aria_label(SharedString::from(entry.title.clone()))
        .aria_value(SharedString::from(entry.meta.clone()))
        .aria_selected(entry.current)
        .h(px(30.))
        .pr(px(8.))
        .gap(px(8.))
        .rounded(px(4.))
        .cursor_pointer()
        // The current row is `raised` alone (§5: no glyph for focus).
        .when(entry.current || menu_here, |el| el.bg(t.raised))
        .hover(move |row| row.bg(raised))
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
                        match (stroke.key.as_str(), stroke.modifiers.platform, plain) {
                            ("up", _, true) => shell.move_row_focus(&key, -1, window, cx),
                            ("down", _, true) => shell.move_row_focus(&key, 1, window, cx),
                            ("escape", _, true) => shell.leave_rows(cx),
                            // `⏎` and space open it: the click GPUI makes of them.
                            ("f2", _, true) => {
                                if let Some(id) = id {
                                    shell.rename_session(id, window, cx);
                                }
                            }
                            ("backspace" | "delete", true, _) => {
                                if let Some(id) = id {
                                    shell.delete_session(id, window, cx);
                                }
                            }
                            // The context-menu key, `⇧F10` and `⌘.`.
                            ("menu" | "f10", _, _) | (".", true, _) => {
                                shell.open_menu(group, &entry, None, window, cx);
                            }
                            _ => return,
                        }
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }))
        })
        .when_some(id.clone().filter(|_| !renaming), |row, id| {
            let (ghost, target) = (SharedString::from(entry.title.clone()), id.clone());
            row.on_drag(Drag::Session { group, id, span }, move |_, _, _, cx| {
                cx.new(|_| Ghost {
                    label: ghost.clone(),
                })
            })
            .drag_over::<Drag>(move |row, _, _, _| row.bg(raised))
            .on_drop(cx.listener(move |shell, drag: &Drag, _, cx| {
                if let Drag::Session {
                    group: from,
                    id,
                    span: from_span,
                } = drag
                {
                    if *from == group && *from_span == span {
                        shell.move_session(group, id, Some(&target), cx);
                    }
                }
            }))
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                shell.open_menu(group, &menu_entry, Some(event.position), window, cx);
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
        .child(
            div()
                .id(("session-state", number))
                .test_support()
                .w(px(14.))
                .flex_none()
                .children(state_icon(entry.state, entry.ring, t)),
        )
        .child(title)
        .child(
            div()
                .id(("session-meta", number))
                .test_support()
                .flex_none()
                .text_size(px(11.))
                .text_color(if waiting { t.warn } else { t.hint })
                .child(SharedString::from(entry.meta.clone()))
                .when(renaming || acts_shown, gpui_kit::Styled::hidden),
        )
        .child(actions(
            place,
            &entry,
            Look {
                shown: acts_shown,
                menu_here,
                renaming,
            },
            t,
            cx,
        ))
        .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
            if event.is_right_click()
                || shell
                    .renaming()
                    .is_some_and(|r| id.as_deref() == Some(r.id()))
            {
                return;
            }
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
        .h(px(24.))
        .px(px(6.))
        .flex()
        .items_center()
        .border_1()
        .border_color(t.accent)
        .rounded(px(4.))
        .bg(t.bg)
        .text_size(px(13.))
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

/// How a row's actions are drawn: shown (the pointer or the keyboard is on the
/// row, or its menu is open), whether its menu is the open one, and whether
/// its title is being edited (no actions then).
#[derive(Clone, Copy)]
struct Look {
    shown: bool,
    menu_here: bool,
    renaming: bool,
}

/// The pencil and `…` that replace a row's meta under the pointer or with
/// the keyboard on it: the same column, two 22 px buttons. An unsaved
/// session has no name to edit, so it has `…` alone.
fn actions(
    place: Place,
    entry: &Entry,
    look: Look,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let Place { group, number, .. } = place;
    let Look {
        shown,
        menu_here,
        renaming,
    } = look;
    let (raised, muted, text) = (t.raised, t.muted, t.text);
    let button = move |id: &'static str, chrome: Chrome, label: &'static str, on: bool| {
        div()
            .id((id, number))
            .test_support()
            .flex()
            .items_center()
            .justify_center()
            .size(px(22.))
            .rounded(px(4.))
            .cursor_pointer()
            .text_color(if on { text } else { muted })
            .when(on, |button| button.bg(raised))
            .hover(move |button| button.bg(raised).text_color(text))
            .aria_label(label)
            .child(chrome.icon())
    };
    let id = entry.id.clone();
    let menu_entry = entry.clone();
    h_flex()
        .id(("session-actions", number))
        .test_support()
        .hidden()
        .flex_none()
        .gap(px(2.))
        // Over the right padding, as the board's: the buttons' column ends
        // where the meta's did.
        .mr(px(-4.))
        .when(shown && !renaming, gpui_kit::Styled::flex)
        .children(id.map(|id| {
            button("session-rename-button", Chrome::Edit, "Rename", false).on_click(cx.listener(
                move |shell, _, window, cx| {
                    cx.stop_propagation();
                    shell.rename_session(&id, window, cx);
                },
            ))
        }))
        .child(
            button("session-more", Chrome::More, "More", menu_here).on_click(cx.listener(
                move |shell, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    shell.open_menu(group, &menu_entry, None, window, cx);
                },
            )),
        )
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
            .text_size(px(12.))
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
                        .text_size(px(13.))
                        .text_color(t.text)
                        .child(hit.title),
                )
                .child(
                    div()
                        .flex_none()
                        .text_size(px(11.))
                        .text_color(t.hint)
                        .child(SharedString::from(format!("{folder} · {}", hit.when))),
                ),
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
                .text_size(px(11.))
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
    let mut body: Vec<AnyElement> = Vec::new();
    let mut number = 0_usize;
    // The open sessions alone: the saved ones are the sidebar's, and the
    // palette's Sessions group searches them.
    for (at, listing) in shell.listings(cx) {
        let group = &shell.groups()[at];
        let unread = shell.unread_in(at, cx);
        body.push(rail_group(at, group, unread, t).into_any_element());
        for entry in listing.open {
            body.push(rail_session(number, entry, t, cx).into_any_element());
            number += 1;
        }
    }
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
            .child(chrome.icon())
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
        .child(TitleBar::new().bg(t.sunk).border_b_0())
        .child(div().mt(px(4.)).mb(px(6.)).child(tool(
            "rail-search",
            "Search sessions",
            Chrome::Search,
            Act::SearchSessions,
        )))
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

/// A workspace in the rail: its initial, and a dot at its corner with what
/// finished unseen in it.
fn rail_group(
    at: usize,
    group: &crate::directory::Group,
    unread: u32,
    t: &Tokens,
) -> impl IntoElement {
    let name = group.name();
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
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(t.muted)
        .aria_label(SharedString::from(name))
        .aria_value(SharedString::from(group.branch.clone().unwrap_or_default()))
        .child(initial)
        .children((unread > 0).then(|| {
            div()
                .id(("unread", at))
                .test_support()
                .absolute()
                .top(px(-3.))
                .right(px(-5.))
                .h(px(14.))
                .min_w(px(14.))
                .px(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .bg(t.accent)
                .text_size(px(9.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(t.bg)
                .aria_label(SharedString::from(format!("{unread} unread")))
                .child(SharedString::from(if unread > 9 {
                    "9+".to_string()
                } else {
                    unread.to_string()
                }))
        }))
}

/// A session in the rail: its state's icon, or a dot.
fn rail_session(
    number: usize,
    entry: Entry,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let (slot, id) = (entry.slot, entry.id.clone());
    let raised = t.raised;
    h_flex()
        .id(("session", number))
        .test_support()
        .relative()
        .aria_label(SharedString::from(entry.title.clone()))
        .aria_value(SharedString::from(entry.meta.clone()))
        .aria_selected(entry.current)
        .h(px(30.))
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
                .id(("session-state", number))
                .test_support()
                .w(px(14.))
                .h(px(14.))
                .flex()
                .items_center()
                .justify_center()
                .child(state_icon(entry.state, entry.ring, t).unwrap_or_else(|| {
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

/// The foot of the sidebar (§7): Open workspace…, Settings, Skills, Help,
/// each with its key where it has one. A click asks for what the key and
/// the menu bar ask for.
fn nav(t: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    let items = [
        (Act::OpenWorkspace.name(), Act::OpenWorkspace),
        ("Settings".to_string(), Act::Command(Builtin::Settings)),
        ("Skills".to_string(), Act::Command(Builtin::Skills)),
        ("Help".to_string(), Act::Command(Builtin::Keys)),
    ];
    v_flex()
        .id("sidebar-nav")
        .test_support()
        .flex_none()
        .px(px(8.))
        .py(px(8.))
        .gap(px(2.))
        .border_t_1()
        .border_color(t.line)
        .children(items.into_iter().enumerate().map(|(at, (name, act))| {
            h_flex()
                .id(("nav", at))
                .test_support()
                .h(px(28.))
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(4.))
                .text_size(px(13.))
                .text_color(t.muted)
                .cursor_pointer()
                .hover(|item| item.bg(t.raised).text_color(t.text))
                .child(div().flex_1().child(name))
                .children(keymap::for_act(act).map(|binding| keycap(binding.label(), t, false)))
                .on_click(cx.listener(move |_, _, window, cx| {
                    window.dispatch_action(Box::new(Do(act)), cx);
                }))
        }))
}

/// A 24 px toggle of a panel in the window's corner: a `hint` icon, `raised`
/// under the pointer, a tooltip that names the key; a press asks for what
/// the key asks for.
pub(super) fn panel_toggle(
    id: &'static str,
    chrome: Chrome,
    label: &'static str,
    act: Act,
    t: &Tokens,
) -> impl IntoElement {
    let tip = keymap::tip(label, act);
    let (raised, text) = (t.raised, t.text);
    div()
        .id(id)
        .test_support()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(24.))
        .rounded(px(4.))
        .cursor_pointer()
        .text_color(t.hint)
        .hover(move |button| button.bg(raised).text_color(text))
        .aria_label(label)
        // A press on it is no press on the strip it sits in: it never starts
        // a drag of the window.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
        })
        .child(chrome.icon())
        .on_click(move |_, window, cx| {
            window.dispatch_action(Box::new(Do(act)), cx);
        })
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
