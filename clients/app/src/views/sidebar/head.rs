//! The sidebar's head (`app.md` §7): the search field with New session and
//! the view menu's button beside it, and the title bar's buttons (the
//! sidebar's toggle, Back and Forward).

use gpui_kit::component::h_flex;
use gpui_kit::component::input::{IndentInline, Input, MoveDown};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, ClickEvent, Context, InteractiveElement as _, IntoElement, KeyDownEvent,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window,
};

use super::{corner_button, corner_control, Corner, CornerButton};
use crate::directory::SidebarList;
use crate::history::Way;
use crate::icons::Chrome;
use crate::keymap::{row_key, Act, Do, RowKey};
use crate::theme::{space, TextRole, Tokens, Type as _};
use crate::views::shell::{Shell, NEW_BUTTON, VIEW_MENU};

/// The search row: a field in the shape of the board's, with its key at the
/// right, and the view menu's button after it.
pub(super) fn search_field(
    shell: &Shell,
    window: &Window,
    tokens: &Tokens,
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
                .h(px(space::control(tokens.size)))
                .px(px(8.))
                .gap(px(6.))
                .items_center()
                .border_1()
                .border_color(tokens.line)
                .rounded(px(4.))
                .bg(tokens.bg)
                .slot(TextRole::Meta, tokens)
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
                .child(Chrome::Search.painted(tokens.hint))
                .child(
                    div().flex_1().min_w_0().child(
                        Input::new(shell.search().input())
                            .appearance(false)
                            .bordered(false)
                            .aria_label("Search sessions"),
                    ),
                ),
        )
        .children(
            shell
                .lists()
                .time_shown()
                .then(|| new_button(shell, window, tokens, cx)),
        )
        .child(view_button(shell, window, tokens, cx))
        // Open workspace adds a workspace to this list, so it is the list's,
        // not the window corner's.
        .child(panel_toggle(
            "open-workspace-button",
            Chrome::OpenWorkspace,
            OPEN_WORKSPACE,
            Act::OpenWorkspace,
            tokens,
        ))
}

/// Open workspace's name: its accessibility label and its tooltip.
const OPEN_WORKSPACE: &str = "Open project…";

/// The `+` at the search row in the By time view, where no workspace header
/// has one: a session in the workspace of the one in front (`⌘N`). A stop of
/// the keyboard before the view button.
fn new_button(
    shell: &Shell,
    window: &Window,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let (raised, muted, text) = (tokens.raised, tokens.hint, tokens.text);
    let handle = shell.rows().row_handle(NEW_BUTTON).cloned();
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
        None => "Open a project".into(),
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
                    match row_key(stroke) {
                        Some(RowKey::Up) => shell.move_row_focus(NEW_BUTTON, -1, window, cx),
                        Some(RowKey::Down) => shell.move_row_focus(NEW_BUTTON, 1, window, cx),
                        Some(RowKey::Tab { back }) => {
                            shell.move_row_focus(NEW_BUTTON, if back { -1 } else { 1 }, window, cx);
                        }
                        Some(RowKey::Escape) => shell.escape_rows(cx),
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
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let (raised, muted, text) = (tokens.raised, tokens.hint, tokens.text);
    let focused = shell
        .rows()
        .row_handle(VIEW_MENU)
        .is_some_and(|handle| handle.is_focused(window));
    let open = shell.menus().is_for_view() || focused;
    let away = shell.lists().view() != SidebarList::Workspaces;
    let handle = shell.rows().row_handle(VIEW_MENU).cloned();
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
        .text_color(if away { tokens.accent } else { muted })
        .when(open, |button| button.bg(raised).text_color(text))
        .hover(move |button| button.bg(raised).text_color(text))
        .aria_label("View")
        .aria_value(SharedString::from(shell.lists().view().words()))
        // A tab stop among the rows: `⇥` or `↓` from the search field reaches
        // it, `⏎` or space opens its menu, `↓` goes on to the rows.
        .when_some(handle, |button, handle| {
            button
                .track_focus(&handle)
                .tab_stop(true)
                .on_key_down(cx.listener(|shell, event: &KeyDownEvent, window, cx| {
                    let stroke = &event.keystroke;
                    match row_key(stroke) {
                        Some(RowKey::Up) => shell.move_row_focus(VIEW_MENU, -1, window, cx),
                        Some(RowKey::Down) => shell.move_row_focus(VIEW_MENU, 1, window, cx),
                        Some(RowKey::Tab { back }) => {
                            shell.move_row_focus(VIEW_MENU, if back { -1 } else { 1 }, window, cx);
                        }
                        Some(RowKey::Escape) => shell.escape_rows(cx),
                        Some(RowKey::Menu) => {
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
                    let bounds = shell.rows().bounds();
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

/// A 24 px toggle of a panel in the window's corner: a `hint` icon, `raised`
/// under the pointer, a tooltip that says what it does (never its key); a
/// press asks for what the key asks for.
pub(in crate::views) fn panel_toggle(
    id: &'static str,
    chrome: Chrome,
    label: &'static str,
    act: Act,
    tokens: &Tokens,
) -> impl IntoElement {
    corner_button(
        id,
        chrome.icon(),
        label,
        label.to_string(),
        tokens,
        move |_, window, cx| {
            window.dispatch_action(Box::new(Do(act)), cx);
        },
    )
}

/// The sidebar's toggle (`⌘B`): in the sidebar's top row, beside the window
/// controls, and, once it is hidden, in the gutter where they stay.
pub(in crate::views) fn toggle_sidebar(
    id: &'static str,
    hidden: bool,
    tokens: &Tokens,
) -> impl IntoElement {
    let words = if hidden {
        "Show sidebar"
    } else {
        "Hide sidebar"
    };
    panel_toggle(id, Chrome::Sidebar, words, Act::ToggleSidebar, tokens)
}

/// The top row's buttons after the window controls: the sidebar's toggle where
/// this row holds it (`toggle` is its id and whether it shows the sidebar
/// hidden), then Back and Forward.
pub(in crate::views) fn title_buttons(
    shell: &Shell,
    toggle: Option<(&'static str, bool)>,
    tokens: &Tokens,
) -> impl IntoElement {
    h_flex()
        .id("title-buttons")
        .test_support()
        .gap(px(4.))
        .items_center()
        .flex_none()
        .children(toggle.map(|(id, hidden)| toggle_sidebar(id, hidden, tokens).into_any_element()))
        .child(history_button(shell, Way::Back, tokens))
        .child(history_button(shell, Way::Forward, tokens))
}

/// Back or Forward (`⌘[`, `⌘]`): a `hint` chevron that asks for what the key
/// asks for, `line` and dead while there is nowhere to go.
fn history_button(shell: &Shell, way: Way, tokens: &Tokens) -> impl IntoElement {
    let (id, chrome) = match way {
        Way::Back => ("history-back", Chrome::HistoryBack),
        Way::Forward => ("history-forward", Chrome::HistoryForward),
    };
    let button = CornerButton {
        id,
        icon: chrome.icon(),
        label: way.words(),
        tip: way.words().to_string(),
    };
    corner_control(
        button,
        if shell.history().can_go(way) {
            Corner::Button
        } else {
            Corner::Dead
        },
        tokens,
        move |_, window, cx| {
            window.dispatch_action(Box::new(Do(Act::Go(way))), cx);
        },
    )
}
