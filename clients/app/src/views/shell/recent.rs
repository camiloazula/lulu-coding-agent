//! The recent sessions and `ctrl-tab` (`app.md` §7): the open sessions in the
//! order they were last in front, the session in front first, and the keys
//! that cycle through them across workspaces as a window switcher does.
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

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AnyElement, Context, InteractiveElement as _, MouseDownEvent, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window,
};

use super::Shell;
use crate::theme::{space, tokens, Slot, Type as _};
use crate::views::popover::{overlay, shell, Place};
use crate::views::sidebar::{slot_icon, state_slot, workspace_label, TITLE_FLOOR};

/// The chooser's width.
const WIDTH: f32 = 420.;

/// A cycle through the recent sessions, from the first `ctrl-tab` to the
/// release of `ctrl`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views) struct Cycle {
    /// The slots' keys in the order they were last in front, as the cycle
    /// began: what it walks along.
    order: Vec<u64>,
    /// Where in `order` the cycle stands.
    at: usize,
}

impl Shell {
    /// The session whose slot has `key` is in front: first in the list.
    pub(super) fn touch_recent(&mut self, key: u64) {
        self.recent.retain(|found| *found != key);
        self.recent.insert(0, key);
    }

    /// The sessions whose slots have these `keys` are gone (closed): out of the
    /// list, and out of a cycle that runs, which keeps standing on the same
    /// session (or the nearest one when it was that one that went) and ends
    /// when fewer than two are left.
    pub(super) fn forget_recent(&mut self, keys: &[u64]) {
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

    /// The keys of the open sessions in the order they were last in front,
    /// the session in front first. A session never in front yet (it cannot
    /// happen: adopting brings one to the front) would come last.
    fn recent_keys(&self) -> Vec<u64> {
        let mut keys: Vec<u64> = self
            .recent
            .iter()
            .copied()
            .filter(|key| self.slot_of_key(*key).is_some())
            .collect();
        let rest: Vec<u64> = self
            .open
            .iter()
            .map(|slot| slot.key)
            .filter(|key| !keys.contains(key))
            .collect();
        keys.extend(rest);
        keys
    }

    /// The places of the open sessions in the order they were last in front.
    #[must_use]
    pub fn recent_slots(&self) -> Vec<usize> {
        self.recent_keys()
            .into_iter()
            .filter_map(|key| self.slot_of_key(key))
            .collect()
    }

    /// Whether the chooser is up (`ctrl-tab` pressed, `ctrl` not let go).
    #[must_use]
    pub fn is_cycling(&self) -> bool {
        self.cycling.is_some()
    }

    /// `ctrl-tab` (`by` 1) or `ctrl-shift-tab` (`by` -1): the session `by`
    /// places along the recent sessions comes to the front, and the chooser is
    /// up until `ctrl` goes. With fewer than two sessions open there is
    /// nowhere to go.
    pub fn cycle_recent(&mut self, by: isize, window: &mut Window, cx: &mut Context<Self>) {
        self.close_menu(cx);
        let (order, from) = match &self.cycling {
            Some(cycle) => (cycle.order.clone(), cycle.at),
            None => (self.recent_keys(), 0),
        };
        if order.len() < 2 {
            return;
        }
        let len = order.len() as isize;
        let at = (from as isize + by).rem_euclid(len) as usize;
        let key = order[at];
        self.cycling = Some(Cycle { order, at });
        if let Some(slot) = self.slot_of_key(key) {
            self.switch_to(slot, window, cx);
        }
        cx.notify();
    }

    /// `ctrl` was let go, or the window left the front: the chooser closes and
    /// the session reached is the one last in front.
    pub(super) fn end_cycle(&mut self, cx: &mut Context<Self>) {
        if self.cycling.take().is_none() {
            return;
        }
        if let Some(key) = self.open.get(self.front).map(|slot| slot.key) {
            self.touch_recent(key);
            self.history.visit(key);
        }
        cx.notify();
    }

    /// The chooser's rows: for each session in the order of the cycle, its
    /// title, its workspace and its state, and which one the cycle stands on.
    fn chooser_rows(&self, cx: &gpui_kit::App) -> Option<(Vec<Chosen>, usize)> {
        let cycle = self.cycling.as_ref()?;
        let rows = cycle
            .order
            .iter()
            .filter_map(|key| {
                let at = self.slot_of_key(*key)?;
                let slot = &self.open[at];
                let ws = slot.ws.read(cx);
                // The folder it works in: its worktree, else its workspace.
                let folder = slot.tree.as_ref().map_or_else(
                    || self.groups[slot.group].path.as_path(),
                    |tree| tree.folder.as_path(),
                );
                Some(Chosen {
                    title: self.title_of_slot(at, cx),
                    workspace: self.groups[slot.group].name.clone(),
                    state: ws.state(),
                    git: self.git.get(folder).cloned(),
                })
            })
            .collect();
        Some((rows, cycle.at))
    }
}

/// One row of the chooser: what a sidebar row of the session draws.
struct Chosen {
    title: String,
    workspace: String,
    state: crate::directory::State,
    /// Where the folder it works in stands with git, for the icon of its slot
    /// when no state needs you.
    git: Option<agent::worktree::Status>,
}

impl Chosen {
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(in crate::views) fn chooser(
    shell_view: &Shell,
    window: &Window,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let (rows, current) = shell_view.chooser_rows(cx)?;
    let t = *tokens(cx);
    let list = rows.iter().enumerate().map(|(at, row)| {
        let on = at == current;
        h_flex()
            .id(("recent-row", at))
            .test_support()
            .aria_label(SharedString::from(row.title.clone()))
            .aria_value(SharedString::from(row.words()))
            .aria_selected(on)
            .h(px(space::control(t.size) + 2.))
            .pr(px(8.))
            .gap(px(8.))
            .rounded(px(4.))
            .when(on, |row| row.bg(t.raised))
            .child(div().w(px(3.)).h(px(16.)).rounded(px(2.)).bg(if on {
                t.accent
            } else {
                t.clear()
            }))
            .child(
                div()
                    .flex_1()
                    .min_w(px(TITLE_FLOOR))
                    .truncate()
                    .slot(Slot::Ui, &t)
                    .text_color(if on { t.text } else { t.muted })
                    .child(SharedString::from(row.title.clone())),
            )
            .child(workspace_label("recent-workspace", at, &row.workspace, &t))
            .child(state_slot(slot_icon(row.state, row.git.as_ref(), &t)))
    });
    let panel = shell("recent", WIDTH, &t)
        .test_support()
        .aria_label("Recent sessions")
        .child(
            div()
                .px(px(12.))
                .pt(px(10.))
                .pb(px(4.))
                .slot(Slot::Meta, &t)
                .strong()
                .text_color(t.hint)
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
        Place::Centre,
        panel,
        &t,
        window,
        cx.listener(|shell, _: &MouseDownEvent, _, cx| shell.end_cycle(cx)),
    ))
}
