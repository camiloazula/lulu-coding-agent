//! The recent sessions, `ctrl-tab`, Back and Forward (`app.md` §7): the open
//! sessions in the order they were last in front, the session in front first,
//! the keys that cycle through them across workspaces as a window switcher
//! does, and the walk along the sessions that were in front, one after the
//! other, as a browser walks its pages.
//!
//! The first `ctrl-tab` brings the previous session to the front and puts the
//! chooser up, one row per open session in that order with the one reached
//! marked; each press after it, `ctrl` still held, goes one further along the
//! list as it was when the first was pressed (`ctrl-shift-tab` the other way,
//! and a first `ctrl-shift-tab` reaches the session least recently in front).
//! Letting `ctrl` go, which the window sees as a change of modifiers, closes
//! the chooser, and the session reached becomes the one last in front. While
//! the cycle runs the list is not rewritten, so passing through a session
//! does not reorder anything.
//!
//! Back and Forward (the keys, the title row's buttons and the mouse's
//! buttons) walk a [`History`] of open sessions' keys. It is written by
//! `Shell::switch_to` (every way a session comes to the front goes through
//! it), by the end of a `ctrl-tab` cycle (which records only where it ends)
//! and by closing, which forgets the sessions that went. Going moves the
//! cursor first, so the `switch_to` that follows records nothing: the session
//! is already the one in front of the history.

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, MouseDownEvent, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::Shell;
use crate::history::{History, Way};
use crate::theme::{space, tokens, TextRole, Type as _};
use crate::views::composer::popover::{overlay, shell, PanelAnchor};
use crate::views::sidebar::{slot_icon, state_slot, workspace_label, TITLE_FLOOR};

/// The chooser's width.
const WIDTH: f32 = 420.;

/// A cycle through the recent sessions, from the first `ctrl-tab` to the
/// release of `ctrl`.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Cycle {
    /// The open sessions' keys in the order they were last in front, as the
    /// cycle began: what it walks along.
    order: Vec<u64>,
    /// Where in `order` the cycle stands.
    at: usize,
}

/// The sessions that were in front, by their keys as open sessions: in the
/// order they were last there, and one after the other.
#[derive(Debug, Default)]
pub struct FrontHistory {
    /// The open sessions, the one last in front first.
    recent: Vec<u64>,
    /// The sessions that were in front one after the other, and the one in
    /// front: what Back and Forward walk along.
    history: History<u64>,
    /// `ctrl-tab` is cycling through [`Self::recent`] and `ctrl` is held.
    cycling: Option<Cycle>,
}

impl FrontHistory {
    /// The open session with `key` is in front: first in the list, and
    /// where the history stands.
    pub(super) fn touch(&mut self, key: u64) {
        self.recent.retain(|found| *found != key);
        self.recent.insert(0, key);
        self.history.visit(key);
    }

    /// The open sessions with these `keys` are gone (closed): out of the
    /// list and the history, and out of a cycle that runs, which keeps
    /// standing on the same session (or the nearest one when it was that one
    /// that went) and ends when fewer than two are left.
    pub(super) fn forget(&mut self, keys: &[u64]) {
        self.forget_recent(keys);
        self.history.forget(keys);
    }

    fn forget_recent(&mut self, keys: &[u64]) {
        self.recent.retain(|found| !keys.contains(found));
        let Some(cycle) = self.cycling.as_mut() else {
            return;
        };
        let before = cycle.order[..cycle.at.min(cycle.order.len())]
            .iter()
            .filter(|key| keys.contains(key))
            .count();
        cycle.order.retain(|key| !keys.contains(key));
        cycle.at = cycle.at.saturating_sub(before);
        if cycle.order.len() < 2 {
            self.cycling = None;
        } else {
            cycle.at = cycle.at.min(cycle.order.len() - 1);
        }
    }

    /// The keys of the `open` sessions (in the window's order) in the order
    /// they were last in front, the session in front first. A session never
    /// in front yet (it cannot happen: adopting brings one to the front)
    /// would come last.
    pub(super) fn keys(&self, open: &[u64]) -> Vec<u64> {
        let mut keys: Vec<u64> = self
            .recent
            .iter()
            .copied()
            .filter(|key| open.contains(key))
            .collect();
        let rest: Vec<u64> = open
            .iter()
            .copied()
            .filter(|key| !keys.contains(key))
            .collect();
        keys.extend(rest);
        keys
    }

    /// Whether Back (or Forward) has a session to go to.
    #[must_use]
    pub fn can_go(&self, way: Way) -> bool {
        self.history.can_go(way)
    }

    /// Whether the chooser is up (`ctrl-tab` pressed, `ctrl` not let go).
    #[must_use]
    pub fn is_cycling(&self) -> bool {
        self.cycling.is_some()
    }

    /// The cycle that runs, for the chooser to draw.
    const fn cycle(&self) -> Option<&Cycle> {
        self.cycling.as_ref()
    }

    /// The session the history stands on.
    pub(super) fn current(&self) -> Option<u64> {
        self.history.current().copied()
    }

    /// `ctrl-tab` (`by` 1) or `ctrl-shift-tab` (`by` -1) over the `open`
    /// sessions: the key of the session `by` places along the recent sessions,
    /// the cycle standing on it until `ctrl` goes. With fewer than two
    /// sessions open there is nowhere to go.
    pub(super) fn step(&mut self, by: isize, open: &[u64]) -> Option<u64> {
        let (order, from) = match &self.cycling {
            Some(cycle) => (cycle.order.clone(), cycle.at),
            None => (self.keys(open), 0),
        };
        if order.len() < 2 {
            return None;
        }
        let len = order.len() as isize;
        let at = (from as isize + by).rem_euclid(len) as usize;
        let key = order[at];
        self.cycling = Some(Cycle { order, at });
        Some(key)
    }

    /// `ctrl` was let go: the cycle ends. Whether one ran.
    pub(super) fn end(&mut self) -> bool {
        self.cycling.take().is_some()
    }

    /// Back or Forward: the key of the `open` session one step `way` along
    /// the history, where the history then stands. Every close tells the
    /// history, so an entry that is not open any more cannot be reached today.
    /// The walk is defensive all the same: it steps over such entries on a
    /// copy, so the cursor stays on the session in front when none is left to
    /// reach, and drops them whatever happens.
    pub(super) fn walk(&mut self, way: Way, open: &[u64]) -> Option<u64> {
        let mut copy = self.history.clone();
        let mut stale = Vec::new();
        let reached = loop {
            let Some(key) = copy.walk(way) else {
                break None;
            };
            if open.contains(&key) {
                break Some(key);
            }
            stale.push(key);
        };
        if reached.is_some() {
            self.history = copy;
        }
        self.history.forget(&stale);
        reached
    }
}

impl Shell {
    /// The sessions that were in front.
    #[must_use]
    pub fn history(&self) -> &FrontHistory {
        &self.history
    }

    /// The keys of the open sessions, in the window's order.
    fn open_keys(&self) -> Vec<u64> {
        self.sessions.open.iter().map(|slot| slot.key).collect()
    }

    /// The places of the open sessions in the order they were last in front.
    #[must_use]
    pub fn recent_open_sessions(&self) -> Vec<usize> {
        self.history
            .keys(&self.open_keys())
            .into_iter()
            .filter_map(|key| self.sessions.of_key(key))
            .collect()
    }

    /// `ctrl-tab` (`by` 1) or `ctrl-shift-tab` (`by` -1): the session `by`
    /// places along the recent sessions comes to the front, and the chooser is
    /// up until `ctrl` goes ([`FrontHistory::step`]).
    pub fn cycle_recent(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        let Some(key) = self.history.step(by, &self.open_keys()) else {
            return;
        };
        if let Some(slot) = self.sessions.of_key(key) {
            self.switch_to(slot, window, cx);
        }
        cx.notify();
    }

    /// `ctrl` was let go, or the window left the front: the chooser closes and
    /// the session reached is the one last in front.
    pub(in crate::views) fn end_cycle(&mut self, cx: &mut Context<Self>) {
        if !self.history.end() {
            return;
        }
        if let Some(key) = self.sessions.in_front().map(|slot| slot.key) {
            self.history.touch(key);
        }
        cx.notify();
    }

    /// Back or Forward: the session one step `way` along the history comes to
    /// the front ([`FrontHistory::walk`]). Nowhere to go does nothing.
    pub fn walk_history(&mut self, way: Way, window: &mut Window, cx: &mut Context<Self>) {
        self.end_cycle(cx);
        self.close_menu(cx);
        let reached = self.history.walk(way, &self.open_keys());
        match reached.and_then(|key| self.sessions.of_key(key)) {
            Some(at) => self.switch_to(at, window, cx),
            None => cx.notify(),
        }
    }
}

/// The chooser's rows: for each session in the order of the cycle, its
/// title, its workspace and its state, and which one the cycle stands on.
fn chooser_rows(shell: &Shell, cx: &gpui_kit::App) -> Option<(Vec<RecentRow>, usize)> {
    let cycle = shell.history.cycle()?;
    let rows = cycle
        .order
        .iter()
        .filter_map(|key| {
            let at = shell.sessions.of_key(*key)?;
            let slot = &shell.sessions.open[at];
            let session_view = slot.session_view.read(cx);
            // The folder it works in: its worktree, else its workspace.
            let folder = slot.tree.as_ref().map_or_else(
                || shell.lists.groups[slot.group].path.as_path(),
                |tree| tree.folder.as_path(),
            );
            Some(RecentRow {
                title: shell.sessions.title_of(at, &shell.lists, cx),
                workspace: shell.lists.groups[slot.group].name.clone(),
                state: session_view.state(),
                git: shell.git.states().get(folder).cloned(),
            })
        })
        .collect();
    Some((rows, cycle.at))
}

/// One row of the chooser: what a sidebar row of the session draws.
struct RecentRow {
    title: String,
    workspace: String,
    state: crate::directory::SessionActivity,
    /// Where the folder it works in stands with git, for the icon of its slot
    /// when no state needs you.
    git: Option<agent::worktree::WorktreeStatus>,
}

impl RecentRow {
    /// What the row says to a screen reader: the state's words and the
    /// workspace after them, or the workspace alone while the session is idle.
    fn words(&self) -> String {
        match self.state.words() {
            Some(state) => format!("{state} · {}", self.workspace),
            None => self.workspace.clone(),
        }
    }
}

/// The chooser, while a cycle runs: the overlay shell of `app.md` §9.12,
/// centred in the window, a row for each open session in the order they
/// were last in front, the one reached marked with the `accent` bar and
/// `raised`. A press on the scrim closes it and leaves the session reached in
/// front.
pub(in crate::views) fn chooser(
    root_shell: &Shell,
    window: &Window,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let (rows, current) = chooser_rows(root_shell, cx)?;
    let tokens = *tokens(cx);
    let list = rows.iter().enumerate().map(|(at, row)| {
        let on = at == current;
        h_flex()
            .id(("recent-row", at))
            .test_support()
            .aria_label(SharedString::from(row.title.clone()))
            .aria_value(SharedString::from(row.words()))
            .aria_selected(on)
            .h(px(space::control(tokens.size) + 2.))
            .pr(px(8.))
            .gap(px(8.))
            .rounded(px(4.))
            .when(on, |row| row.bg(tokens.raised))
            .child(div().w(px(3.)).h(px(16.)).rounded(px(2.)).bg(if on {
                tokens.accent
            } else {
                tokens.clear()
            }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(TITLE_FLOOR))
                    .truncate()
                    .slot(TextRole::Ui, &tokens)
                    .text_color(if on { tokens.text } else { tokens.muted })
                    .child(SharedString::from(row.title.clone())),
            )
            .child(workspace_label(
                "recent-workspace",
                at,
                &row.workspace,
                &tokens,
            ))
            .child(state_slot(slot_icon(row.state, row.git.as_ref(), &tokens)))
    });
    let panel = shell("recent", WIDTH, &tokens)
        .test_support()
        .aria_label("Recent sessions")
        .child(
            div()
                .px(px(12.))
                .pt(px(10.))
                .pb(px(4.))
                .slot(TextRole::Meta, &tokens)
                .strong()
                .text_color(tokens.hint)
                .child("RECENT SESSIONS"),
        )
        .child(
            v_flex()
                .id("recent-list")
                .test_support()
                .px(px(8.))
                .pb(px(8.))
                .gap(px(2.))
                .children(list),
        );
    Some(overlay(
        "recent",
        PanelAnchor::Centre,
        panel,
        &tokens,
        window,
        cx.listener(|shell, _: &MouseDownEvent, _, cx| shell.end_cycle(cx)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table of steps over the open sessions 1, 2 and 3, and the order,
    /// the cycle and the history after each.
    #[test]
    fn the_history_keeps_the_order_cycles_and_walks_back() {
        let open = [1, 2, 3];
        let mut history = FrontHistory::default();
        assert_eq!(history.keys(&open), [1, 2, 3], "never in front: last");
        for key in open {
            history.touch(key);
        }
        assert_eq!(history.keys(&open), [3, 2, 1]);
        assert!(history.can_go(Way::Back) && !history.can_go(Way::Forward));
        assert_eq!(history.step(1, &open), Some(2));
        assert!(history.is_cycling());
        assert_eq!(history.step(1, &open), Some(1));
        assert_eq!(history.keys(&open), [3, 2, 1], "a cycle reorders nothing");
        assert!(history.end());
        assert!(!history.end(), "ended already");
        history.touch(1);
        assert_eq!(history.keys(&open), [1, 3, 2]);
        assert_eq!(history.step(-1, &open), Some(2), "the least recent");
        history.forget(&[3]);
        assert!(history.is_cycling());
        history.forget(&[2]);
        assert!(!history.is_cycling(), "one left: nowhere to cycle");
        assert_eq!(history.current(), Some(1));
        assert_eq!(history.walk(Way::Back, &[1]), None, "2 and 3 went");
        assert_eq!(history.current(), Some(1));
        assert_eq!(history.step(1, &[1]), None);
    }
}
