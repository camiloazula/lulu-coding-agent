//! The strip over the centre column (`app.md` §7): 34 px, the height of the
//! sidebar's title row, so the two read as one bar across the window, with a
//! `line` rule along its bottom edge. It says where you are and acts on it:
//! at the left, after the window controls, the sidebar's toggle while the
//! sidebar is not beside it (hidden, or floating in a narrow window) and Back
//! and Forward,
//! the session's title (a click opens the session's menu, hung from it), the
//! project's name and its other folders (a click opens the project's menu) and its branch; at the right the
//! view switch (Chat and Trace, icon buttons), the changes the session's tools made (`2 files · +14 −3`, a
//! click opens the pane on Changes), the window's corner (Open workspace,
//! Settings and Help) and the review pane's toggle. With the pane beside the
//! session the strip is two headers with a `line` rule between them: the
//! session's, ending in the changes and the view switch, and the pane's, with
//! the window's corner, Expand and the pane's toggle. Apart from
//! its buttons it is the window's handle: a press and a move drag the window
//! and a double click zooms it, as the sidebar's row does.

use gpui_kit::component::input::{Escape, Input};
use gpui_kit::component::{h_flex, TITLE_BAR_HEIGHT};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use super::shell::{Shell, TopRow, STRIP_PROJECT, STRIP_TITLE};
use super::sidebar::{corner_button, corner_choice, panel_toggle, title_buttons};
use super::CentreColumn;
use crate::icons::{Chrome, Glyph};
use crate::keymap::{Act, Do};
use crate::theme::{mono, space, tokens, TextRole, Tokens, Type as _};
use agent::commands::Builtin;

/// The room after the window's own controls (the traffic lights) when the
/// sidebar that holds them is hidden.
const AFTER_CONTROLS: f32 = 80.;

/// Under this column width the strip leaves out the folder and the branch, so
/// the session's title keeps its words (§7): a narrow window, or a pane
/// beside the session.
const ROOMY: f32 = 640.;

/// A press on one of the strip's buttons is no press on the strip: it never
/// starts a drag of the window.
fn no_drag<E: gpui_kit::InteractiveElement>(element: E) -> E {
    let mut element = element;
    element
        .interactivity()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
    element
}

/// What the session's tools changed, in words: `2 files · +14 −3`.
fn changes_words(files: usize, added: usize, removed: usize) -> String {
    let noun = if files == 1 { "file" } else { "files" };
    format!("{files} {noun} · +{added} −{removed}")
}

/// The strip.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn render(shell: &Shell, window: &Window, cx: &mut Context<Shell>) -> impl IntoElement {
    let t = *tokens(cx);
    // No sidebar beside the session: hidden, or floating in a narrow window.
    // The window controls, the toggle, Back and Forward start the strip.
    let hidden = !shell.dock().docked();
    let front = shell.sessions().front().cloned();
    let viewport = window.viewport_size().width.as_f32();
    // With the side panel beside the session the strip is two headers, the
    // session's and the panel's, with a `line` rule between them (as the rule
    // under the strip, and the panel's own edge below it).
    let beside = front.as_ref().and_then(|session_view| {
        let session_view = session_view.read(cx);
        session_view
            .pane_beside()
            .then(|| session_view.pane_shown_width(viewport))
    });
    let switch = front
        .as_ref()
        .map(|session_view| view_switch(session_view, session_view.read(cx).view(), &t));
    let title = front
        .as_ref()
        .map(|_| {
            shell
                .sessions()
                .title_of(shell.sessions().front_index(), shell.lists(), cx)
        })
        .unwrap_or_default();
    // The project's name, with how many other folders it has, and the branch
    // of the session in front: its own when it works in a worktree, else the
    // workspace's.
    let project = shell
        .front_group()
        .map(|group| (group.name.clone(), group.extra_words()));
    let branch = shell.front_branch();
    let roomy = front
        .as_ref()
        .is_none_or(|session_view| session_view.read(cx).column_width(viewport) >= ROOMY);
    let front_id = front
        .as_ref()
        .and_then(|session_view| session_view.read(cx).current.clone());
    let editing = shell
        .rows()
        .renaming()
        .filter(|renaming| renaming.in_strip() && front_id.as_deref() == Some(renaming.id()));
    let pane_open = front
        .as_ref()
        .is_some_and(|session_view| session_view.read(cx).pane_open());
    let pane_label = if pane_open {
        "Hide Side Panel"
    } else {
        "Show Side Panel"
    };
    let expand = front.clone().filter(|_| pane_open).map(|session_view| {
        expand_button(&session_view, session_view.read(cx).pane_expanded(), &t)
    });
    let changes = front.as_ref().map(|session_view| {
        let rows = session_view.read(cx).change_rows();
        (
            rows.len(),
            rows.iter().map(|row| row.added).sum::<usize>(),
            rows.iter().map(|row| row.removed).sum::<usize>(),
        )
    });
    let title_el: AnyElement = match editing {
        Some(renaming) => rename_field(renaming, &t, cx).into_any_element(),
        None => title_button(&title, front.is_some(), shell, &t, cx).into_any_element(),
    };
    let panel_toggle = front.as_ref().map(|_| {
        panel_toggle(
            "pane-toggle",
            Chrome::PaneToggle,
            pane_label,
            Act::ReviewPane,
            &t,
        )
        .into_any_element()
    });
    let changes = changes
        .filter(|(files, _, _)| *files > 0)
        .map(|(files, added, removed)| {
            changes_pill(files, added, removed, &t, cx).into_any_element()
        });
    // The window's two doors, then the pane's toggle at the very edge, since
    // it toggles what is to its right.
    let doors = corner(&t).into_any_element();
    // Over the welcome the strip is on `sunk`, the sidebar's colour and the
    // welcome's ground, so the window reads as one surface; over a session
    // with turns it has no ground of its own (`bg` is the shell's).
    let welcome = front
        .as_ref()
        .is_some_and(|session_view| super::neurons::shows(session_view.read(cx)));
    let row = h_flex()
        .id("strip")
        .flex_none()
        .w_full()
        .h(TITLE_BAR_HEIGHT)
        .items_center()
        .border_b_1()
        .border_color(t.line)
        .when(welcome, |row| row.bg(t.sunk));
    let strip = TopRow::moves_window(row, cx)
        // After `on_double_click`, which is implemented for `Stateful` only.
        .test_support();
    let gutter = h_flex()
        .id("gutter")
        .gap(px(8.))
        .items_center()
        .min_w_0()
        // Back and Forward, with the sidebar's toggle before them while
        // the sidebar is not beside the session.
        .when(hidden, |left| {
            left.child(title_buttons(
                shell,
                hidden.then_some(("show-sidebar", true)),
                &t,
            ))
        })
        .child(title_el)
        .children(
            project
                .filter(|_| roomy && front.is_some())
                .map(|(name, extra)| project_chip(&name, extra, shell, &t, cx).into_any_element()),
        )
        .children(
            branch
                .filter(|_| roomy)
                .map(|branch| branch_label(&branch, &t, cx).into_any_element()),
        )
        .test_support();
    // The session's header: where you are at its left, and at its right, at
    // the edge the panel starts from, what the column shows (`Chat | Trace`)
    // and what the tools changed.
    let header = h_flex()
        .id("strip-session")
        .flex_1()
        .min_w_0()
        .h_full()
        .items_center()
        .justify_between()
        .gap(px(12.))
        .pl(px(if hidden { AFTER_CONTROLS } else { 12. }))
        .pr(px(12.))
        .child(gutter);
    match beside {
        // Two headers with a rule between them: the panel's own edge below
        // is the same line, one pixel in the panel's box.
        Some(pane_width) => strip
            .child(
                header.child(
                    h_flex()
                        .gap(px(8.))
                        .items_center()
                        .flex_none()
                        .children(changes)
                        .children(switch),
                ),
            )
            .child(
                h_flex()
                    .id("strip-pane")
                    .test_support()
                    .w(px(pane_width))
                    .flex_none()
                    .h_full()
                    .items_center()
                    .justify_end()
                    .gap(px(8.))
                    .px(px(12.))
                    .bg(t.sunk)
                    .border_l_1()
                    .border_color(t.line)
                    .child(doors)
                    .children(expand)
                    .children(panel_toggle),
            ),
        None => strip.child(
            header.child(
                h_flex()
                    .gap(px(8.))
                    .items_center()
                    .flex_none()
                    // What the centre column shows: the chat or its trace.
                    .children(switch)
                    .children(changes)
                    .child(doors)
                    // With the side panel open: put it in the session's place,
                    // or the session back.
                    .children(expand)
                    .children(panel_toggle),
            ),
        ),
    }
}

/// Before the side panel's toggle while it is open: Expand Side Panel, an
/// icon that puts the panel in the session's place, and while it is there
/// Show session, an icon too, which puts the session back beside it; each
/// names itself in its tooltip.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn expand_button(
    session_view: &gpui_kit::Entity<super::SessionView>,
    expanded: bool,
    t: &Tokens,
) -> AnyElement {
    let session_view = session_view.clone();
    let press = move |_: &ClickEvent, window: &mut Window, cx: &mut gpui_kit::App| {
        session_view.update(cx, |session_view, cx| {
            session_view.set_pane_expanded(!expanded, window, cx);
        });
    };
    let (id, chrome, label) = if expanded {
        ("pane-show-session", Chrome::ShowSession, "Show session")
    } else {
        ("pane-expand", Chrome::ExpandPane, "Expand Side Panel")
    };
    corner_button(id, chrome.icon(), label, label.to_string(), t, press).into_any_element()
}

/// The view switch (§7, §16): Chat and Trace, two icon buttons of the size of
/// the strip's others, side by side. The one in use is on `raised` with its
/// icon in `accent`; the other is `hint`, `text` under the pointer. Each
/// names itself in its tooltip and its label, never its key.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn view_switch(
    session_view: &gpui_kit::Entity<super::SessionView>,
    current: CentreColumn,
    t: &Tokens,
) -> AnyElement {
    let part = |view: CentreColumn, chrome: Chrome, id: &'static str| {
        let on = view == current;
        let session_view = session_view.clone();
        corner_choice(
            id,
            if on {
                chrome.painted(t.accent)
            } else {
                chrome.icon()
            },
            view.name(),
            on,
            t,
            move |_: &ClickEvent, _, cx| {
                cx.stop_propagation();
                session_view.update(cx, |session_view, cx| session_view.set_view(view, cx));
            },
        )
    };
    h_flex()
        .id("view-switch")
        .test_support()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .child(part(CentreColumn::Chat, Chrome::ViewChat, "view-chat"))
        .child(part(CentreColumn::Trace, Chrome::ViewTrace, "view-trace"))
        .into_any_element()
}

/// The window's doors in its corner (§7): Settings and Help, the buttons of
/// the panel toggles, `hint` with a tooltip that names what it does; a press
/// asks for what the key, the menu bar and the palette ask for. They are
/// drawn in every state the strip is. Open workspace is the sidebar's, beside
/// the list it adds to (its search row, and the rail).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn corner(t: &Tokens) -> impl IntoElement {
    let help = corner_button(
        "help-button",
        Chrome::Help.icon(),
        HELP,
        HELP.to_string(),
        t,
        |_, window, cx| window.dispatch_action(Box::new(Do(Act::Command(Builtin::Keys))), cx),
    );
    h_flex()
        .id("corner")
        .test_support()
        .gap(px(4.))
        .ml(px(4.))
        .items_center()
        .flex_none()
        .child(panel_toggle(
            "settings-button",
            Chrome::Settings,
            SETTINGS,
            Act::Command(Builtin::Settings),
            t,
        ))
        .child(help)
}

/// The corner buttons' names: their accessibility labels and the words of
/// their tooltips.
const SETTINGS: &str = "Settings";
const HELP: &str = "Help";

/// The session's title, with a chevron: a click opens its menu, hung from it.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn title_button(
    title: &str,
    open: bool,
    shell: &Shell,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let (raised, text) = (t.raised, t.text);
    let bounds = {
        // Where the title is laid out, for the menu to hang from.
        let map = shell.rows().bounds();
        gpui_kit::canvas(
            move |title, _, _| {
                map.borrow_mut().insert(STRIP_TITLE.to_string(), title);
            },
            |_, (), _, _| {},
        )
        // From the button's own corner, over its padding too.
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    };
    no_drag(
        h_flex()
            .id("strip-title")
            .relative()
            .gap(px(6.))
            .items_center()
            .min_w_0()
            .h(px(space::compact(t.size)))
            .px(px(8.))
            .rounded(px(4.))
            .slot(TextRole::Ui, t)
            .strong()
            .text_color(text)
            .when(open, |button| {
                button
                    .cursor_pointer()
                    .hover(move |button| button.bg(raised))
            }),
    )
    .child(bounds)
    .child(
        div()
            .id("strip-title-text")
            .truncate()
            .child(SharedString::from(title.to_string())),
    )
    .children(open.then(|| Glyph::Unfolded.element(t)))
    .aria_label(SharedString::from(title.to_string()))
    .when(open, |button| {
        button.on_click(cx.listener(|shell, _: &ClickEvent, window, cx| {
            cx.stop_propagation();
            shell.open_front_menu(window, cx);
        }))
    })
    .test_support()
}

/// The title as a field, with an `accent` border: `⏎` saves it, `esc` leaves it.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn rename_field(
    renaming: &super::shell::Renaming,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    div()
        .id("strip-rename")
        .test_support()
        .w(px(280.))
        .h(px(space::compact(t.size)))
        .px(px(6.))
        .flex()
        .items_center()
        .border_1()
        .border_color(t.accent)
        .rounded(px(4.))
        .bg(t.bg)
        .slot(TextRole::Ui, t)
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

/// The project's name, muted, with how many other folders it has (`lulu +1
/// folder`) and a chevron: a click opens its menu, hung from it (Switch
/// project, Edit project…, Reveal folder).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn project_chip(
    name: &str,
    extra: Option<String>,
    shell: &Shell,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let (raised, muted, text) = (t.raised, t.muted, t.text);
    let bounds = {
        // Where the chip is laid out, for the menu to hang from.
        let map = shell.rows().bounds();
        gpui_kit::canvas(
            move |chip, _, _| {
                map.borrow_mut().insert(STRIP_PROJECT.to_string(), chip);
            },
            |_, (), _, _| {},
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    };
    let label = match &extra {
        Some(extra) => format!("{name} {extra}"),
        None => name.to_string(),
    };
    no_drag(
        h_flex()
            .id("strip-project")
            .relative()
            .items_center()
            .gap(px(4.))
            .h(px(space::compact(t.size)))
            .px(px(6.))
            .rounded(px(4.))
            .slot(TextRole::Meta, t)
            .text_color(muted)
            .cursor_pointer()
            .hover(move |button| button.bg(raised).text_color(text)),
    )
    .aria_label(SharedString::from(label))
    .child(bounds)
    .child(SharedString::from(name.to_string()))
    .children(extra.map(|extra| {
        div()
            .id("strip-project-extra")
            .test_support()
            .text_color(t.hint)
            .child(SharedString::from(extra))
    }))
    .child(Glyph::Unfolded.element(t))
    .on_click(cx.listener(|shell, _: &ClickEvent, window, cx| {
        cx.stop_propagation();
        shell.open_project_menu(window, cx);
    }))
    .test_support()
}

/// The workspace's branch, in `hint`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn branch_label(branch: &str, t: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    h_flex()
        .id("strip-branch")
        .test_support()
        .gap(px(4.))
        .items_center()
        .flex_none()
        .max_w(px(180.))
        .code(TextRole::Meta, t, mono(cx))
        .text_color(t.hint)
        .aria_label(SharedString::from(branch.to_string()))
        .child(Chrome::Branch.painted(t.hint))
        .child(
            div()
                .truncate()
                .child(SharedString::from(branch.to_string())),
        )
}

/// What the session's tools changed: a click opens the pane on Changes.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn changes_pill(
    files: usize,
    added: usize,
    removed: usize,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let (raised, muted, text) = (t.raised, t.muted, t.text);
    let (ok, err) = (t.ok, t.err);
    let noun = if files == 1 { "file" } else { "files" };
    no_drag(
        h_flex()
            .id("strip-changes")
            .gap(px(6.))
            .items_center()
            .h(px(space::compact(t.size)))
            .px(px(8.))
            .rounded(px(4.))
            .slot(TextRole::Meta, t)
            .text_color(muted)
            .cursor_pointer()
            .hover(move |button| button.bg(raised).text_color(text)),
    )
    .aria_label(SharedString::from(changes_words(files, added, removed)))
    .child(SharedString::from(format!("{files} {noun}")))
    .child(
        div()
            .text_color(ok)
            .child(SharedString::from(format!("+{added}"))),
    )
    .child(
        div()
            .text_color(err)
            .child(SharedString::from(format!("−{removed}"))),
    )
    .on_click(cx.listener(|shell, _: &ClickEvent, window, cx| {
        shell.open_front_changes(window, cx);
    }))
    .test_support()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changes_say_how_many_files_and_lines() {
        assert_eq!(changes_words(1, 2, 0), "1 file · +2 −0");
        assert_eq!(changes_words(3, 14, 3), "3 files · +14 −3");
    }
}
