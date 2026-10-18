//! The sidebar (`app.md` §7): 260 px of `sunk` running to the window's top
//! edge, the window controls in its top row, a search over every session's
//! title and transcript, then each open workspace as a group (its name, its
//! branch and a new-session button) with its sessions under it, each with the
//! state its agent is in, and at the foot Open workspace…, Settings, Skills
//! and Help. The current session carries the `accent` bar.
//!
//! Drag a workspace by its header, or a session by its row, to arrange them
//! (kept between launches); a workspace's header counts the turns that
//! finished since you last looked at it. Under 1180 px the window shows the
//! sidebar as a rail of state icons ([`rail`]); `⌘B` hides it as well.
//!
//! With the sidebar hidden (`⌘B`) the window controls sit over the
//! transcript's top-left gutter with the toggle beside them and the current
//! session's title and workspace in muted after it, so the folder is never
//! out of sight ([`gutter`]).

use gpui_kit::component::input::Input;
use gpui_kit::component::{h_flex, v_flex, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, AppContext as _, Context, FontWeight, HighlightStyle,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, TestSupportExt as _, Window,
};

use agent::commands::Builtin;

use super::keycap::keycap;
use super::shell::{Hit, Shell};
use crate::directory::{Entry, State};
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
    /// A saved session, of the workspace at `group`.
    Session { group: usize, id: String },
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
pub(super) fn render(shell: &Shell, _window: &mut Window, cx: &mut Context<Shell>) -> AnyElement {
    let t = *tokens(cx);
    if shell.compact() {
        return rail(shell, &t, cx).into_any_element();
    }
    let searching = !shell.search.query.trim().is_empty();
    let body = if searching {
        results(shell, &t, cx)
    } else {
        groups(shell, &t, cx)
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
        // The window controls sit in the sidebar's top row; the row moves
        // the window.
        .child(TitleBar::new().bg(t.sunk).border_b_0())
        .child(search_field(shell, &t))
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
fn search_field(shell: &Shell, t: &Tokens) -> impl IntoElement {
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
fn groups(shell: &Shell, t: &Tokens, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let rows = shell.rows(cx);
    let mut out = Vec::new();
    let mut number = 0_usize;
    for (at, entries) in rows {
        let group = &shell.groups()[at];
        let unread = shell.unread_in(at, cx);
        out.push(header(at, group, unread, t, cx).into_any_element());
        for entry in entries {
            out.push(session(at, number, entry, t, cx).into_any_element());
            number += 1;
        }
        out.push(end_of(at, t, cx).into_any_element());
    }
    out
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
            if let Drag::Session { group: from, id } = drag {
                if *from == group {
                    shell.move_session(group, id, None, cx);
                }
            }
        }))
}

/// A workspace's header: its name, the turns finished since you looked, its
/// branch, and the button that starts a session in it. Dragged, it moves the
/// workspace; a session dropped on it goes first in it.
fn header(
    at: usize,
    group: &crate::directory::Group,
    unread: u32,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let path = group.path.clone();
    let name = group.name();
    let label: SharedString = format!("New session in {name}").into();
    let (raised, muted, text) = (t.raised, t.muted, t.text);
    let group_name: SharedString = format!("group-{at}").into();
    let close_label: SharedString = format!("Close {name}").into();
    let ghost: SharedString = name.clone().into();
    h_flex()
        .id(("group", at))
        .test_support()
        .group(group_name.clone())
        .relative()
        .on_drag(Drag::Workspace(at), move |_, _, _, cx| {
            cx.new(|_| Ghost {
                label: ghost.clone(),
            })
        })
        .drag_over::<Drag>(move |header, _, _, _| header.bg(raised))
        .on_drop(cx.listener(move |shell, drag: &Drag, _, cx| match drag {
            Drag::Workspace(from) => shell.move_workspace(*from, at, cx),
            Drag::Session { group, id } if *group == at => {
                shell.move_session_first(at, id, cx);
            }
            Drag::Session { .. } => {}
        }))
        .gap(px(8.))
        .items_center()
        .pl(px(12.))
        .pr(px(4.))
        // The gap after the group above ([`end_of`], with the two gaps between rows) is the space between.
        .pt(px(if at == 0 { 12. } else { 0. }))
        .pb(px(4.))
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
        .children(group.branch.clone().map(|branch| {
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
        .child(
            div()
                .id(("close-workspace", at))
                .test_support()
                .flex()
                .items_center()
                .justify_center()
                // Over the branch, at the left of the new-session button, so
                // the header reads the same until it is hovered.
                .absolute()
                .right(px(30.))
                .size(px(24.))
                .rounded(px(4.))
                .cursor_pointer()
                .text_color(muted)
                .bg(t.sunk)
                .invisible()
                .group_hover(group_name, gpui_kit::Styled::visible)
                .hover(move |button| button.bg(raised).text_color(text))
                .aria_label(close_label)
                .child(Chrome::Remove.icon())
                .on_click(cx.listener(move |shell, _, window, cx| {
                    cx.stop_propagation();
                    shell.close_workspace(at, window, cx);
                })),
        )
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

/// One session's row, in the workspace at `group`. A saved one is dragged to
/// another place in its workspace; dropped on a row, it goes in front of it,
/// and on the gap after the last ([`end_of`]), last.
fn session(
    group: usize,
    number: usize,
    entry: Entry,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let (slot, id) = (entry.slot, entry.id.clone());
    let waiting = entry.state == State::Waiting;
    let row: SharedString = format!("session-row-{number}").into();
    let close_label: SharedString = format!("Close {}", entry.title).into();
    let (raised, muted, text) = (t.raised, t.muted, t.text);
    h_flex()
        .id(("session", number))
        .test_support()
        .group(row.clone())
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
        .when(entry.current, |el| el.bg(t.raised))
        .hover({
            let raised = t.raised;
            move |row| row.bg(raised)
        })
        .when_some(id.clone(), |row, id| {
            let (ghost, target) = (SharedString::from(entry.title.clone()), id.clone());
            row.on_drag(Drag::Session { group, id }, move |_, _, _, cx| {
                cx.new(|_| Ghost {
                    label: ghost.clone(),
                })
            })
            .drag_over::<Drag>(move |row, _, _, _| row.bg(raised))
            .on_drop(cx.listener(move |shell, drag: &Drag, _, cx| {
                if let Drag::Session { group: from, id } = drag {
                    if *from == group {
                        shell.move_session(group, id, Some(&target), cx);
                    }
                }
            }))
        })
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
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .text_size(px(13.))
                .text_color(if entry.current { t.text } else { t.muted })
                .child(entry.title),
        )
        .child(
            div()
                .id(("session-meta", number))
                .test_support()
                .flex_none()
                .text_size(px(11.))
                .text_color(if waiting { t.warn } else { t.hint })
                .child(SharedString::from(entry.meta)),
        )
        // An open session closes from its row; a saved one has nothing to
        // close.
        .children(slot.map(|at| {
            div()
                .id(("session-close", number))
                .test_support()
                .flex()
                .items_center()
                .justify_center()
                // Over the time, at the row's right, so the row reads the
                // same until it is hovered.
                .absolute()
                .right(px(4.))
                .top(px(5.))
                .size(px(20.))
                .rounded(px(4.))
                .cursor_pointer()
                .text_color(muted)
                .bg(t.raised)
                .invisible()
                .group_hover(row, gpui_kit::Styled::visible)
                .hover(move |button| button.bg(raised).text_color(text))
                .aria_label(close_label)
                .child(Chrome::Remove.icon())
                .on_click(cx.listener(move |shell, _, window, cx| {
                    cx.stop_propagation();
                    shell.close_session(at, window, cx);
                }))
        }))
        .on_click(
            cx.listener(move |shell, _, window, cx| match (slot, id.clone()) {
                (Some(at), _) => shell.switch_to(at, window, cx),
                (None, Some(id)) => shell.open_session(&id, None, window, cx),
                (None, None) => {}
            }),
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
    let rows = shell.rows(cx);
    let mut body: Vec<AnyElement> = Vec::new();
    let mut number = 0_usize;
    for (at, entries) in rows {
        let group = &shell.groups()[at];
        let unread = shell.unread_in(at, cx);
        body.push(rail_group(at, group, unread, t).into_any_element());
        for entry in entries {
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

/// With the sidebar hidden: the toggle, and the session's title and
/// workspace in muted, over the transcript's top-left gutter, after the
/// window controls.
pub(super) fn gutter(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement {
    let t = *tokens(cx);
    let (title, folder) = shell
        .front()
        .map(|ws| {
            let ws = ws.read(cx);
            let folder = ws
                .folder()
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            (ws.title(), folder)
        })
        .unwrap_or_default();
    let (raised, muted, text) = (t.raised, t.muted, t.text);
    h_flex()
        .id("gutter")
        .test_support()
        .absolute()
        .top_0()
        .left_0()
        .h(px(36.))
        .gap(px(8.))
        .items_center()
        // After the native window controls.
        .pl(px(80.))
        .child(
            div()
                .id("show-sidebar")
                .test_support()
                .flex()
                .items_center()
                .justify_center()
                .size(px(24.))
                .rounded(px(4.))
                .cursor_pointer()
                .text_color(muted)
                .hover(move |button| button.bg(raised).text_color(text))
                .aria_label("Show the sidebar")
                .child(Chrome::Sidebar.icon())
                .on_click(cx.listener(|_, _, window, cx| {
                    window.dispatch_action(Box::new(Do(Act::ToggleSidebar)), cx);
                })),
        )
        .child(
            div()
                .id("gutter-title")
                .test_support()
                .truncate()
                .text_size(px(12.))
                .text_color(t.muted)
                .child(SharedString::from(format!("{title} · {folder}"))),
        )
}
