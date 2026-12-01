//! The strip over the centre column (`app.md` §7): 34 px, the height of the
//! sidebar's title row, so the two read as one bar across the window, with a
//! `line` rule along its bottom edge. It says where you are and acts on it:
//! at the left, after the window controls, the sidebar's toggle while the
//! sidebar is hidden and Back and Forward (which start the strip in the rail),
//! the session's title (a click opens the session's menu, hung from it), the
//! workspace's folder (a click reveals it) and its branch; at the right the
//! view switch (`Chat | Trace`), the changes the session's tools made (`2 files · +14 −3`, a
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

use super::shell::{Shell, STRIP_TITLE};
use super::sidebar::{corner_button, panel_toggle, title_buttons};
use super::View;
use crate::icons::{Chrome, Glyph};
use crate::keymap::{Act, Do};
use crate::theme::{mono, space, tokens, Slot, Tokens, Type as _};
use agent::commands::Builtin;

/// The room after the window's own controls (the traffic lights) when the
/// sidebar that holds them is hidden.
const AFTER_CONTROLS: f32 = 80.;

/// Under this width of the strip the view switch drops its words and keeps
/// its icons, which name themselves in their tooltips: the strip is tight,
/// and the title keeps its room.
pub(super) const SWITCH_WORDS_FROM: f32 = 720.;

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
pub(super) fn render(shell: &Shell, window: &Window, cx: &mut Context<Shell>) -> impl IntoElement {
    let t = *tokens(cx);
    let hidden = shell.sidebar_hidden();
    let front = shell.front().cloned();
    let viewport = window.viewport_size().width.as_f32();
    // With the side panel beside the session the strip is two headers, the
    // session's and the panel's, with a `line` rule between them (as the rule
    // under the strip, and the panel's own edge below it).
    let beside = front
        .as_ref()
        .and_then(|ws| {
            let ws = ws.read(cx);
            ws.pane_beside(viewport)
                .then(|| ws.pane_shown_width(viewport))
        });
    let strip_width = front
        .as_ref()
        .map_or(viewport - shell.sidebar_width(), |ws| {
            ws.read(cx).column_width(viewport)
        });
    let switch = front
        .as_ref()
        .map(|ws| view_switch(ws, ws.read(cx).view(), strip_width >= SWITCH_WORDS_FROM, &t));
    let title = front
        .as_ref()
        .map(|_| shell.title_of_slot(shell.front_index(), cx))
        .unwrap_or_default();
    // The workspace's folder (its primary, whatever its project is called),
    // and the branch of the session in front: its own when it works in a
    // worktree, else the workspace's.
    let folder = shell
        .front_group()
        .map_or_else(String::new, crate::directory::Group::folder_name);
    let branch = shell.front_branch();
    let folder_path = shell.front_group().map(|group| group.path.clone());
    let front_id = front.as_ref().and_then(|ws| ws.read(cx).current.clone());
    let editing = shell
        .renaming()
        .filter(|renaming| renaming.in_strip() && front_id.as_deref() == Some(renaming.id()));
    let pane_open = front.as_ref().is_some_and(|ws| ws.read(cx).pane_open());
    let pane_label = if pane_open {
        "Hide Side Panel"
    } else {
        "Show Side Panel"
    };
    let expand = front
        .clone()
        .filter(|_| pane_open)
        .map(|ws| expand_button(&ws, ws.read(cx).pane_expanded(), &t));
    let changes = front.as_ref().map(|ws| {
        let rows = ws.read(cx).change_rows();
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
    let row = h_flex()
        .id("strip")
        .flex_none()
        .w_full()
        .h(TITLE_BAR_HEIGHT)
        .items_center()
        .border_b_1()
        .border_color(t.line);
    let strip = Shell::moves_window(row, cx)
        // After `on_double_click`, which is implemented for `Stateful` only.
        .test_support();
    let gutter = h_flex()
        .id("gutter")
        .gap(px(8.))
        .items_center()
        .min_w_0()
        // Back and Forward, with the sidebar's toggle before them while
        // the sidebar is hidden; in the rail they start the strip.
        .when(hidden || shell.compact(), |left| {
            left.child(title_buttons(
                shell,
                hidden.then_some(("show-sidebar", true)),
                &t,
            ))
        })
        .child(title_el)
        .children(
            front
                .is_some()
                .then(|| folder_button(&folder, folder_path, &t, cx).into_any_element()),
        )
        .children(branch.map(|branch| branch_label(&branch, &t, cx).into_any_element()))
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
fn expand_button(
    ws: &gpui_kit::Entity<super::Workspace>,
    expanded: bool,
    t: &Tokens,
) -> AnyElement {
    let ws = ws.clone();
    let press = move |_: &ClickEvent, window: &mut Window, cx: &mut gpui_kit::App| {
        ws.update(cx, |ws, cx| ws.set_pane_expanded(!expanded, window, cx));
    };
    let (id, chrome, label) = if expanded {
        ("pane-show-session", Chrome::ShowSession, "Show session")
    } else {
        ("pane-expand", Chrome::ExpandPane, "Expand Side Panel")
    };
    corner_button(id, chrome.icon(), label, label.to_string(), t, press).into_any_element()
}

/// The view switch (§7, §16): `Chat | Trace`, an icon and a word each in one
/// box. The part in use is on `raised`, its word in `text` and its icon in
/// `accent`; the other is `muted`. With `words` off the icons stay, and each
/// part's tooltip is its name, as it always is (never its key).
fn view_switch(
    ws: &gpui_kit::Entity<super::Workspace>,
    current: View,
    words: bool,
    t: &Tokens,
) -> AnyElement {
    let part = |view: View, chrome: Chrome, id: &'static str| {
        let on = view == current;
        let (raised, text) = (t.raised, t.text);
        let ws = ws.clone();
        let name = view.name();
        no_drag(
            h_flex()
                .id(id)
                .gap(px(6.))
                .items_center()
                .h(px(space::compact(t.size) - 4.))
                .px(px(if words { space::S } else { 5. }))
                .rounded(px(4.))
                .slot(Slot::Ui, t)
                .emphasis(on)
                .text_color(if on { text } else { t.muted })
                .when(on, |part| part.bg(raised))
                .when(!on, |part| {
                    part.cursor_pointer()
                        .hover(move |part| part.text_color(text))
                }),
        )
        .aria_label(name)
        .aria_selected(on)
        .child(if on {
            chrome.painted(t.accent)
        } else {
            chrome.icon()
        })
        .when(words, |part| part.child(name))
        .tooltip(move |window, cx| {
            gpui_kit::component::tooltip::Tooltip::new(name).build(window, cx)
        })
        .on_click(move |_: &ClickEvent, _, cx| {
            cx.stop_propagation();
            ws.update(cx, |ws, cx| ws.set_view(view, cx));
        })
        .test_support()
    };
    // The whole box swallows a press, its gap and its edge too: none of it
    // starts a drag of the window.
    no_drag(h_flex().id("view-switch"))
        .test_support()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .h(px(space::compact(t.size)))
        .p(px(1.))
        .rounded(px(6.))
        .border_1()
        .border_color(t.line)
        .child(part(View::Chat, Chrome::ViewChat, "view-chat"))
        .child(part(View::Trace, Chrome::ViewTrace, "view-trace"))
        .into_any_element()
}

/// The window's doors in its corner (§7): Settings and Help, the buttons of
/// the panel toggles, `hint` with a tooltip that names what it does; a press
/// asks for what the key, the menu bar and the palette ask for. They are
/// drawn in every state the strip is. Open workspace is the sidebar's, beside
/// the list it adds to (its search row, and the rail).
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
        let map = shell.row_bounds();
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
            .slot(Slot::Ui, t)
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

/// The workspace's folder, muted: a click reveals it.
fn folder_button(
    folder: &str,
    path: Option<std::path::PathBuf>,
    t: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let (raised, muted, text) = (t.raised, t.muted, t.text);
    no_drag(
        h_flex()
            .id("strip-folder")
            .items_center()
            .h(px(space::compact(t.size)))
            .px(px(6.))
            .rounded(px(4.))
            .slot(Slot::Meta, t)
            .text_color(muted)
            .cursor_pointer()
            .hover(move |button| button.bg(raised).text_color(text)),
    )
    .aria_label(SharedString::from(format!("Reveal {folder}")))
    .child(SharedString::from(folder.to_string()))
    .on_click(cx.listener(move |_, _: &ClickEvent, _, cx| {
        if let Some(path) = &path {
            cx.reveal_path(path);
        }
    }))
    .test_support()
}

/// The workspace's branch, in `hint`.
fn branch_label(branch: &str, t: &Tokens, cx: &mut Context<Shell>) -> impl IntoElement {
    h_flex()
        .id("strip-branch")
        .test_support()
        .gap(px(4.))
        .items_center()
        .flex_none()
        .max_w(px(180.))
        .code(Slot::Meta, t, mono(cx))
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
            .slot(Slot::Meta, t)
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
