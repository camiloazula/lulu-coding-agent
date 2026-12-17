//! The window drawn (`app.md` §5, §7): the sidebar, the strip over the
//! session in front, the views over and under that session, and the layers
//! over them all, in the order they are painted. What the window writes
//! before it draws is `Shell::before_draw`'s, in `shell.rs`.

use gpui_kit::{
    div, AnyElement, Context, Entity, InteractiveElement as _, IntoElement, ModifiersChangedEvent,
    MouseButton, MouseDownEvent, MouseUpEvent, ParentElement as _, Render, StyleRefinement,
    Styled as _, TestSupportExt as _, Window,
};

use super::super::{sidebar, strip, toast, SessionView};
use super::{closing, menu_layer, project, recent, sheet, Shell};
use crate::history::Way;
use crate::keymap::{self, Act, Do};
use crate::theme::{tokens, TextRole, Tokens, Type as _};

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let width = self.before_draw(window, cx);
        tree(self, width, window, cx)
    }
}

/// What the centre column holds, drawn before the tree is built: the strip,
/// the session in front, and the views over and under it.
struct Centre {
    strip: AnyElement,
    front: Option<Entity<SessionView>>,
    line: Option<AnyElement>,
    neurons: Option<[AnyElement; 2]>,
    mark: Option<AnyElement>,
}

/// The window's tree, with the sidebar `width` wide: its parts are drawn
/// first, in the order they are painted, then put in their places.
fn tree(
    shell: &Shell,
    width: f32,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let look = *tokens(cx);
    let sidebar = shell
        .dock
        .docked()
        .then(|| sidebar::render(shell, window, cx));
    // Where the sidebar floats, it is drawn over everything but the menus
    // and the sheet.
    let float = shell
        .dock
        .float_open()
        .then(|| sidebar::floating(shell, window, cx));
    let strip = strip::render(shell, window, cx).into_any_element();
    let front = shell.sessions.front().cloned();
    // The running line over the strip's rule, across the centre column
    // only: the sidebar's edge to the pane's, or the whole width where the
    // pane is the column. The last child of the column, so it is painted
    // after the strip and its rule: 2 px over the rule and the row above
    // it. Its own view, drawn from its cache when the shell is.
    let viewport = window.viewport_size().width.as_f32();
    let line = front.as_ref().map(|session_view| {
        let column = session_view.read(cx).column_width(viewport);
        shell.views.cached_line(column)
    });
    // The resting cells and the light over them are two views side by
    // side, not one inside the other: a cached view drawn again draws
    // everything inside it again, so the cells, under a light drawn each
    // frame, would never come from their cache.
    // They lie under the centre column only, not under the pane beside
    // it, so their quiet middle is where the welcome's block is.
    let neurons = front
        .as_ref()
        .filter(|session_view| super::super::neurons::shows(session_view.read(cx)))
        .map(|session_view| session_view.read(cx).column_width(viewport));
    let neurons = neurons.map(|column| shell.views.cached_neurons(column, cx));
    let mark = front.as_ref().map(|_| shell.views.cached_mark());
    let sheet = sheet::render(shell, window, cx);
    let centre_parts = Centre {
        strip,
        front,
        line,
        neurons,
        mark,
    };
    // The sheet is drawn beside the window's root, not inside it: the
    // window's chords (`⌘N`, `⌘O`, `⌘1…9`) are bound in the root's key
    // context and are not heard while the sheet has the keyboard.
    div()
        .size_full()
        .child(
            gpui_kit::component::h_flex()
                .id("shell")
                .test_support()
                .key_context(keymap::WORKSPACE)
                .relative()
                .size_full()
                .bg(look.bg)
                .text_color(look.text)
                .on_action(cx.listener(Shell::on_do))
                // Each press and release on the top rows, as the window
                // got it, before anything under it does (`POINTER_LOG`).
                .capture_any_mouse_down(cx.listener(|shell, event: &MouseDownEvent, window, cx| {
                    shell.log_top_row("press", event.button, event.position, window, cx);
                }))
                .capture_any_mouse_up(cx.listener(|shell, event: &MouseUpEvent, window, cx| {
                    shell.log_top_row("release", event.button, event.position, window, cx);
                }))
                // The mouse's back and forward buttons (and the system's
                // swipe, which arrives as them) go along the history. A
                // layer over the window takes the press before it gets here.
                .on_mouse_down(
                    MouseButton::Navigate(gpui_kit::NavigationDirection::Back),
                    cx.listener(|shell, _, window, cx| shell.walk_history(Way::Back, window, cx)),
                )
                .on_mouse_down(
                    MouseButton::Navigate(gpui_kit::NavigationDirection::Forward),
                    cx.listener(|shell, _, window, cx| {
                        shell.walk_history(Way::Forward, window, cx);
                    }),
                )
                // The sidebar's edge, held, follows the pointer over the
                // whole window; let go anywhere, it is dropped.
                .on_mouse_move(cx.listener(Shell::drag_sidebar_edge))
                .on_mouse_up(
                    MouseButton::Left,
                    cx.listener(|shell, _, _, cx| shell.drop_sidebar_edge(cx)),
                )
                // `ctrl` let go ends the cycle through the recent sessions.
                .on_modifiers_changed(cx.listener(|shell, event: &ModifiersChangedEvent, _, cx| {
                    if !event.modifiers.control {
                        shell.end_cycle(cx);
                    }
                }))
                // Where the shell's own keyboard is: an empty child, under the
                // shell's actions, that no press lands on (a focusable element
                // takes the keyboard from whatever a press inside it lands on).
                .child(div().absolute().size_0().track_focus(shell.keyboard.keys()))
                .children(sidebar)
                .child(centre(shell, centre_parts, &look, window, cx))
                // Over both columns, so its half over the centre column
                // is pressed as well as its half over the sidebar.
                .children(shell.dock.edge_shown().then(|| sidebar::edge(width, cx)))
                .children(float)
                .children(toast::render(shell, cx))
                .children(closing::card::render(shell, window, cx))
                .children(project::dialog::render(shell, window, cx))
                .children(menu_layer(shell, window, cx)),
        )
        .children(sheet)
}

/// The centre column: the strip over the session in front, the neurons
/// under an empty one, the critter and the chooser over it, and the running
/// line over the strip's rule.
fn centre(
    shell: &Shell,
    parts: Centre,
    tokens: &Tokens,
    window: &Window,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let Centre {
        strip,
        front,
        line,
        neurons,
        mark,
    } = parts;
    gpui_kit::component::v_flex()
        .relative()
        .flex_1()
        .min_w_0()
        .h_full()
        .child(strip)
        .child(
            div()
                .relative()
                .flex_1()
                .min_h_0()
                .w_full()
                // Under an empty session, the neurons: its own view, drawn
                // from its cache when the shell is, and alone when it moves.
                .children(neurons.into_iter().flatten())
                .child(match front {
                    // Cached: a notify to the shell draws the sidebar, not
                    // the session in front again; the session draws itself
                    // when it is notified.
                    Some(front) => front
                        .cached(StyleRefinement::default().size_full())
                        .into_any_element(),
                    None => nothing_open(tokens).into_any_element(),
                })
                // Over the session, the critter on the running line: its
                // own view, painted into the slot the session lays out
                // (`views::live_mark`).
                .children(mark)
                .children(recent::chooser(shell, window, cx)),
        )
        .children(line)
}

/// What the window says when every workspace has been closed.
fn nothing_open(tokens: &Tokens) -> impl IntoElement {
    gpui_kit::component::v_flex()
        .id("no-workspace")
        .test_support()
        .size_full()
        .items_center()
        .justify_center()
        .gap(gpui_kit::px(8.))
        .slot(TextRole::Ui, tokens)
        .text_color(tokens.muted)
        .child("No project is open")
        .child({
            use gpui_kit::StatefulInteractiveElement as _;
            let (raised, text) = (tokens.raised, tokens.text);
            gpui_kit::component::h_flex()
                .id("no-workspace-open")
                .test_support()
                .aria_label(Act::OpenWorkspace.name())
                .gap(gpui_kit::px(6.))
                .items_center()
                .h(gpui_kit::px(30.))
                .px(gpui_kit::px(12.))
                .rounded(gpui_kit::px(6.))
                .border_1()
                .border_color(tokens.line)
                .bg(tokens.surface)
                .cursor_pointer()
                .hover(move |button| button.bg(raised))
                .slot(TextRole::Ui, tokens)
                .text_color(text)
                .child(crate::icons::Chrome::OpenWorkspace.icon())
                .child(Act::OpenWorkspace.name())
                .on_click(|_, window, cx| {
                    window.dispatch_action(Box::new(Do(Act::OpenWorkspace)), cx);
                })
        })
}
