//! A session's row in the sidebar (`app.md` §7): its title, the workspace's
//! name where the row is away from its header, the slot at its right end
//! (the state that needs you, or the folder's git), its tooltip, the clicks
//! and keys that select it, the field its title is renamed in, and its
//! actions under the pointer. A row is drawn in one of four places
//! (`RowPlace`): its workspace, Needs you, Pinned or the Archived view.

use gpui_kit::component::h_flex;
use gpui_kit::component::input::{Escape, Input};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, App, ClickEvent, Context, InteractiveElement as _, IntoElement,
    KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, StyledText, TestSupportExt as _, Window,
};

use agent::worktree::WorktreeStatus;

use super::current_mark;
use crate::directory::{DirectoryEntry, SessionActivity};
use crate::glint;
use crate::icons::{self, Chrome, Glyph};
use crate::keymap::{row_key, selection_key, RowKey, SelectionKey};
use crate::theme::{space, TextRole, Tokens, Type as _};
use crate::views::shell::{mirror_key, MenuRow, Mirror, Shell};

/// The icon of a session's state, painted in its token (§5); none for a
/// session with nothing to say. The rail draws it for every state, a running
/// session's ring standing still (`Glyph::Running`) there because the rail has
/// no title to light; a row's slot draws only the states that need you
/// ([`slot_icon`]).
fn state_icon(state: SessionActivity, tokens: &Tokens) -> Option<AnyElement> {
    match state {
        SessionActivity::Idle => None,
        SessionActivity::Running => Some(Glyph::Running.element(tokens)),
        SessionActivity::Waiting => Some(Glyph::Waiting.element(tokens)),
        SessionActivity::Stopped => Some(Glyph::StoppedEarly.element(tokens)),
        SessionActivity::Done => Some(Glyph::Done.element(tokens)),
    }
}

/// What a row's slot holds: the icon of a state that needs you (waiting,
/// stopped early, done), else the git icon of the folder the session works in
/// (`hint`, `warn` or `ahead`), else nothing. A running or idle session has no
/// state icon here: a running one is told by the light on its title.
pub(in crate::views) fn slot_icon(
    state: SessionActivity,
    git: Option<&WorktreeStatus>,
    tokens: &Tokens,
) -> Option<AnyElement> {
    if state.needs_you() {
        return state_icon(state, tokens);
    }
    git.map(|git| icons::git(git.standing(), tokens))
}

/// Whether [`slot_icon`] gives the git icon: no state needs you, and the folder
/// is a repository.
pub(in crate::views) fn slot_holds_git(
    state: SessionActivity,
    git: Option<&WorktreeStatus>,
) -> bool {
    !state.needs_you() && git.is_some()
}

/// The slot at a row's right end: 22 px square, the same box as the `…` that
/// takes its place, holding `content` in the middle of it.
pub(in crate::views) fn state_slot(content: Option<AnyElement>) -> gpui_kit::Div {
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
pub(in crate::views) fn workspace_label(
    id: &'static str,
    number: usize,
    name: &str,
    tokens: &Tokens,
) -> impl IntoElement {
    div()
        .id((id, number))
        .test_support()
        .flex_shrink_1()
        .min_w_0()
        .max_w(px(WORKSPACE_LABEL))
        .truncate()
        .slot(TextRole::Meta, tokens)
        .text_color(tokens.hint)
        .aria_label(SharedString::from(name.to_string()))
        .child(SharedString::from(name.to_string()))
}

/// The widest a row's workspace label gets.
const WORKSPACE_LABEL: f32 = 90.;

/// The least a row's title keeps, whatever its workspace's name needs: the
/// title says which session the row is, so the label gives way to it.
pub(in crate::views) const TITLE_FLOOR: f32 = 120.;

/// A tooltip that says `words`: what a row says in words, its state or when it
/// was used and its whole branch.
pub(super) fn tooltip(
    words: &str,
) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView + 'static {
    let words = SharedString::from(words.to_string());
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(words.clone()).build(window, cx)
}

/// Where a row is drawn: its workspace, its number (a workspace row's is its
/// place in the sidebar, which ids and `⌘1…9` count by; a mirror's is its
/// place in its section) and the section whose mirror of the row it is, if
/// any (Needs you, Pinned).
#[derive(Clone, Copy)]
pub(super) struct RowPlace {
    pub(super) group: usize,
    pub(super) number: usize,
    pub(super) mirror: Option<Mirror>,
    /// The row is in Pinned: a pinned session's own row.
    pub(super) pinned: bool,
}

/// The ids a row's parts are drawn under, by number: a mirrored row has names
/// of its own, so the row in its workspace keeps the plain ones.
pub(super) struct Ids {
    pub(super) row: &'static str,
    pub(super) title: &'static str,
    /// The slot at the right end when it holds a state's icon or nothing
    /// ([`RowPlace::git_id`] when it holds the git icon).
    pub(super) state: &'static str,
    /// The workspace's name, on a row away from its workspace's header.
    pub(super) workspace: &'static str,
    pub(super) actions: &'static str,
    pub(super) more: &'static str,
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

pub(super) const PINNED: Ids = Ids {
    row: "pinned-session",
    title: "pinned-title",
    state: "pinned-state",
    workspace: "pinned-workspace",
    actions: "pinned-actions",
    more: "pinned-more",
};

pub(super) const ARCHIVED: Ids = Ids {
    row: "archived-session",
    title: "archived-title",
    state: "archived-state",
    workspace: "archived-workspace",
    actions: "archived-actions",
    more: "archived-more",
};

impl RowPlace {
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
    fn key(self, entry: &DirectoryEntry) -> String {
        mirror_key(self.mirror, entry)
    }
}

/// A click that selects instead of opening (`app.md` §7): `⌘`-click takes the
/// row in or out of the selection, `⇧`-click selects from the row last clicked.
/// Whether it was one; on a row with no id (a session not saved yet) it does
/// nothing, and is still the selection's.
pub(super) fn select_click(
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
pub(super) fn select_key(
    shell: &mut Shell,
    stroke: &Keystroke,
    key: &str,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> bool {
    match selection_key(stroke) {
        Some(SelectionKey::Extend { back }) => {
            shell.extend_selection(key, if back { -1 } else { 1 }, window, cx);
            true
        }
        Some(SelectionKey::All) => {
            shell.select_all(cx);
            true
        }
        None => false,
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
pub(super) fn session(
    place: RowPlace,
    entry: DirectoryEntry,
    shell: &Shell,
    window: &Window,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let RowPlace {
        group,
        number,
        mirror,
        ..
    } = place;
    let ids = place.ids();
    let (slot, id) = (entry.slot, entry.id.clone());
    let raised = tokens.raised;
    let accent_soft = tokens.accent_soft;
    let key = place.key(&entry);
    let click_key = key.clone();
    let renaming = mirror.is_none()
        && shell
            .rows()
            .renaming()
            .is_some_and(|renaming| id.as_deref() == Some(renaming.id()) && !renaming.in_strip());
    let handle = shell.rows().row_handle(&key).cloned();
    let acts_shown = handle
        .as_ref()
        .is_some_and(|handle| handle.is_focused(window))
        || shell.rows().is_hovered(&key)
        || shell.menus().is_for(&key);
    let menu_here = shell.menus().is_for(&key);
    let selected = shell.rows().selection().holds(id.as_deref());
    let title = session_label(place, &entry, renaming, shell, tokens, cx);
    let menu_entry = entry.clone();
    h_flex()
        .id((ids.row, number))
        .test_support()
        .flex_none()
        .relative()
        .aria_label(SharedString::from(entry.title.clone()))
        .aria_value(SharedString::from(entry.meta.clone()))
        .aria_selected(entry.current)
        .h(px(space::row(tokens.size)))
        .pr(px(8.))
        .gap(px(8.))
        .rounded(px(4.))
        .cursor_pointer()
        .when(
            !renaming && !menu_here && !entry.meta.is_empty(),
            |element| element.tooltip(tooltip(&entry.meta)),
        )
        // The current row is `raised` alone (§5: no glyph for focus); a
        // selected row is `accent_soft`, current or not.
        .when(selected, |element| element.bg(accent_soft))
        .when(!selected && (entry.current || menu_here), |element| {
            element.bg(tokens.raised)
        })
        .hover(move |row| row.bg(if selected { accent_soft } else { raised }))
        .on_hover(cx.listener({
            let key = key.clone();
            move |shell, on: &bool, _, cx| shell.hover_row(&key, *on, cx)
        }))
        .when_some(handle, |row, handle| {
            // No tab stop: `⇥` here is the row's own key (`RowKey::Tab`), and
            // the root's is unbound in the sidebar.
            row.track_focus(&handle)
                .on_key_down(cx.listener(session_keys(place, entry.clone(), key.clone())))
        })
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |shell, event: &MouseDownEvent, window, cx| {
                let row = MenuRow {
                    group,
                    entry: &menu_entry,
                    mirror,
                };
                shell.open_menu(row, Some(event.position), window, cx);
            }),
        )
        // Where the row is laid out, for its menu to hang from.
        .child(
            gpui_kit::canvas(
                {
                    let (bounds, key) = (shell.rows().bounds(), key);
                    move |row, _, _| {
                        bounds.borrow_mut().insert(key, row);
                    }
                },
                |_, (), _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .child(current_mark(entry.current, tokens))
        .child(title)
        .children(
            entry
                .workspace
                .as_deref()
                .filter(|_| !renaming)
                .map(|name| workspace_label(ids.workspace, number, name, tokens)),
        )
        // The slot, or in its place, in the same box, the `…`.
        .children(
            (!renaming).then(|| session_side(place, &entry, acts_shown, menu_here, tokens, cx)),
        )
        .on_click(cx.listener(move |shell, event: &ClickEvent, window, cx| {
            if event.is_right_click()
                || shell
                    .rows()
                    .renaming()
                    .is_some_and(|renamed_row| id.as_deref() == Some(renamed_row.id()))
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

/// What a key does with the keyboard on the row of `entry` at `place`, drawn
/// under `key`: the selection's keys first, then `↑` `↓` along the rows,
/// `esc`, Rename (`F2`, not on a mirror), Delete and the context-menu key.
fn session_keys(
    place: RowPlace,
    entry: DirectoryEntry,
    key: String,
) -> impl Fn(&mut Shell, &KeyDownEvent, &mut Window, &mut Context<Shell>) + 'static {
    let RowPlace { group, mirror, .. } = place;
    move |shell, event, window, cx| {
        // The field has its own keys.
        if shell.rows().renaming().is_some() {
            return;
        }
        let stroke = &event.keystroke;
        let id = entry.id.as_deref();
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
            Some(RowKey::Escape) => shell.escape_rows(cx),
            // `⏎` and space open it: the click GPUI makes of them.
            Some(RowKey::Rename) if mirror.is_none() => {
                if let Some(id) = id {
                    shell.rename_session(id, window, cx);
                }
            }
            Some(RowKey::Delete) => {
                if let Some(id) = id {
                    shell.delete_row(id, window, cx);
                }
            }
            // The context-menu key, `⇧F10` and `⌘.`.
            Some(RowKey::Menu) => {
                let row = MenuRow {
                    group,
                    entry: &entry,
                    mirror,
                };
                shell.open_menu(row, None, window, cx);
            }
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }
}

/// The row's title, in `text` on the current row and `muted` on the others,
/// with the light on a running session's title; or, while it is renamed, the
/// field it is renamed in.
fn session_label(
    place: RowPlace,
    entry: &DirectoryEntry,
    renaming: bool,
    shell: &Shell,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let (number, ids, slot) = (place.number, place.ids(), entry.slot);
    if renaming {
        shell
            .rows()
            .renaming()
            .map(|renaming| rename_field(number, renaming, tokens, cx).into_any_element())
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
            .slot(TextRole::Ui, tokens)
            .text_color(if entry.current {
                tokens.text
            } else {
                tokens.muted
            });
        // The light on a running session's title, where the shell last put it.
        match slot.and_then(|slot| shell.glow(slot)) {
            Some(head) if entry.state == SessionActivity::Running => name
                .child(
                    StyledText::new(SharedString::from(entry.title.clone()))
                        .with_highlights(glint::marks(&entry.title, head, tokens)),
                )
                .into_any_element(),
            _ => name
                .child(SharedString::from(entry.title.clone()))
                .into_any_element(),
        }
    })
}

/// The right end of the row of `entry` at `place`: the slot (the icon of a
/// state that needs you, else the git icon of its folder), or in its place,
/// in the same box, the row's actions while they are shown (`acts_shown`),
/// its `…` held open while its menu is (`menu_here`).
fn session_side(
    place: RowPlace,
    entry: &DirectoryEntry,
    acts_shown: bool,
    menu_here: bool,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> AnyElement {
    if acts_shown {
        return actions(place, entry, menu_here, tokens, cx).into_any_element();
    }
    let git = entry.git.as_ref();
    let id = if slot_holds_git(entry.state, git) {
        place.git_id()
    } else {
        place.ids().state
    };
    state_slot(slot_icon(entry.state, git, tokens))
        .id((id, place.number))
        .test_support()
        .into_any_element()
}

/// The title as a field in its row, with an `accent` border: `⏎` saves it,
/// `esc` leaves it as it was.
fn rename_field(
    number: usize,
    renaming: &crate::views::shell::Renaming,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    div()
        .id(("session-rename", number))
        .test_support()
        .flex_1()
        .min_w_0()
        .h(px(space::compact(tokens.size)))
        .px(px(6.))
        .flex()
        .items_center()
        .border_1()
        .border_color(tokens.accent)
        .rounded(px(4.))
        .bg(tokens.bg)
        .slot(TextRole::Ui, tokens)
        .text_color(tokens.text)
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
pub(super) fn actions(
    place: RowPlace,
    entry: &DirectoryEntry,
    menu_here: bool,
    tokens: &Tokens,
    cx: &mut Context<Shell>,
) -> impl IntoElement {
    let RowPlace {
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
            more_button(ids.more, number, menu_here, "More", tokens).on_click(cx.listener(
                move |shell, _: &ClickEvent, window, cx| {
                    cx.stop_propagation();
                    let row = MenuRow {
                        group,
                        entry: &menu_entry,
                        mirror,
                    };
                    shell.open_menu(row, None, window, cx);
                },
            )),
        )
}

/// A `…`: 22 px, in `muted` (`text` on `raised` while its menu is open or under
/// the pointer), named `label` to a screen reader. A row's and a workspace
/// header's are this one.
pub(super) fn more_button(
    id: &'static str,
    number: usize,
    on: bool,
    label: impl Into<SharedString>,
    tokens: &Tokens,
) -> impl gpui_kit::StatefulInteractiveElement + IntoElement {
    let (raised, muted, text) = (tokens.raised, tokens.muted, tokens.text);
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
