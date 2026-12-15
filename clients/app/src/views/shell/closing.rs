//! Closing a session or a workspace, and the questions before a session is
//! deleted and before a workspace's idle sessions are archived (`app.md`
//! §13).
//!
//! A session closes from `⌘W` (once the palette, the meter's card, a popover and
//! the pane have nothing open), the `×` on its row, or the menu; a workspace
//! from `⇧⌘W`, the `×` on its header, or the menu. Closing stops the session's
//! agent (`Fleet::close`: the shared MCP capability runs on for
//! the others) and takes the session out of the window. The session itself is
//! the memory capability's and stays in its history.
//!
//! A turn running or a question waiting asks first, on a card centred in the
//! window on a scrim (an overlay, not a system dialog): the close happens on `⌘W` again or its button, and `⏎`,
//! `esc` or Keep open leave everything as it was. Nothing answers a waiting
//! question for you: closing stops the turn it belonged to. Deleting a
//! saved session asks on the same card, in the TUI's words (Delete / Keep),
//! and only its button deletes: no key closes it, and so with deleting
//! several selected sessions (`selecting.rs`). Archive all done asks there too
//! (Archive / Keep), by its button alone.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::{
    div, point, px, AnyElement, BoxShadow, Context, InteractiveElement as _, IntoElement,
    MouseDownEvent, ParentElement as _, SharedString, Styled as _, Subscription,
    TestSupportExt as _, Window,
};

use super::archiving::closed_words;
use super::starting::StartWith;
use super::trees::{self, PendingLeave, StartFolder};
use super::{Shell, StartingAgent};
use crate::directory::SessionActivity;
use crate::icons::Glyph;
use crate::theme::{tokens, TextRole, Tokens, Type as _};
use crate::views::popover::{overlay, PanelAnchor};
use crate::views::transcript::pill;
use crate::views::SessionView;

/// The card's width.
const WIDTH: f32 = 440.;

/// What is to be closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Closing {
    /// The open session with this key.
    Session(u64),
    /// The workspace of this folder (resolved).
    Workspace(PathBuf),
    /// Delete the saved session with this id.
    Delete(String),
    /// Delete the saved sessions with these ids, the selection's.
    DeleteMany(Vec<String>),
    /// Archive the idle sessions of the workspace of this folder (resolved).
    ArchiveAll(PathBuf),
    /// A session is leaving (archived or deleted) and its worktree has files
    /// not committed: Remove them with it, or Keep the files.
    Tree(PendingLeave),
}

impl Closing {
    /// No key answers it: only its button does.
    const fn button_only(&self) -> bool {
        matches!(
            self,
            Self::Delete(_) | Self::DeleteMany(_) | Self::ArchiveAll(_) | Self::Tree(_)
        )
    }
}

/// A close waiting for your word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Ask {
    pub what: Closing,
    pub title: String,
    pub body: String,
    /// What the button that closes says.
    pub yes: &'static str,
    /// What the button that keeps says.
    pub no: &'static str,
}

/// Why a session in `state` cannot just be closed, if it cannot.
fn reason(state: SessionActivity) -> Option<&'static str> {
    match state {
        SessionActivity::Waiting => {
            Some("A question is waiting on you; closing stops the turn without answering it.")
        }
        SessionActivity::Running => Some("A turn is running; closing stops it."),
        SessionActivity::Idle | SessionActivity::Stopped | SessionActivity::Done => None,
    }
}

/// What closing throws away besides the turn, as words ("2 queued messages,
/// the draft and the queued Commit 2 files"), empty when there is nothing: the
/// messages queued behind the turn, what is written in the composer, and a
/// revert or a commit held for the turn's end, and a shell running in the
/// Terminal tab (hung up with the session, and whatever it runs with it). None
/// of the rest is run or sent: the session is gone, and nothing was touched on
/// disk.
struct Losses {
    queued: usize,
    drafts: usize,
    /// The sessions with a shell running in their Terminal tab.
    terminals: usize,
    /// The held revert or commit of the one session, in words, or how many
    /// there are across a workspace's sessions.
    held: Vec<String>,
}

impl Losses {
    fn of(session_view: &SessionView, cx: &gpui_kit::App) -> Self {
        Self {
            queued: session_view.queued_messages().len(),
            drafts: usize::from(!session_view.draft(cx).trim().is_empty()),
            terminals: usize::from(session_view.terminal_running(cx)),
            held: session_view.queued_run().into_iter().collect(),
        }
    }

    fn add(&mut self, other: Self) {
        self.queued += other.queued;
        self.drafts += other.drafts;
        self.terminals += other.terminals;
        self.held.extend(other.held);
    }

    /// The sentence that follows the reason (with its leading space).
    fn words(&self, one_session: bool) -> String {
        let mut parts = Vec::new();
        match self.queued {
            0 => {}
            1 => parts.push("1 queued message".to_string()),
            n => parts.push(format!("{n} queued messages")),
        }
        match (self.drafts, one_session) {
            (0, _) => {}
            (_, true) => parts.push("the draft".to_string()),
            (1, false) => parts.push("1 draft".to_string()),
            (n, false) => parts.push(format!("{n} drafts")),
        }
        match (self.held.as_slice(), one_session) {
            ([], _) => {}
            ([held], true) => parts.push(format!("the queued {held}")),
            (held, _) if held.len() == 1 => parts.push("1 queued revert or commit".to_string()),
            (held, _) => parts.push(format!("{} queued reverts or commits", held.len())),
        }
        match (self.terminals, one_session) {
            (0, _) => {}
            (_, true) => parts.push("the running terminal".to_string()),
            (1, false) => parts.push("1 running terminal".to_string()),
            (n, false) => parts.push(format!("{n} running terminals")),
        }
        let Some(last) = parts.pop() else {
            return String::new();
        };
        if parts.is_empty() {
            format!(" It also drops {last}.")
        } else {
            format!(" It also drops {} and {last}.", parts.join(", "))
        }
    }
}

/// `n` sessions, in words.
pub(super) fn sessions(n: usize) -> String {
    if n == 1 {
        "1 session".to_string()
    } else {
        format!("{n} sessions")
    }
}

/// How many sessions in use stay, in a sentence: `1 session in use stays.`
pub(super) fn in_use_stay(n: usize) -> String {
    let verb = if n == 1 { "stays" } else { "stay" };
    format!("{} in use {verb}.", sessions(n))
}

/// A close that waits for your word, and the listener for its keys, up while
/// it is.
#[derive(Default)]
pub struct PendingClose {
    ask: Option<Ask>,
    keys: Option<Subscription>,
}

impl PendingClose {
    /// Whether a close is waiting for your word.
    #[must_use]
    pub fn is_up(&self) -> bool {
        self.ask.is_some()
    }

    /// The close waiting for your word, for the card to draw.
    const fn ask(&self) -> Option<&Ask> {
        self.ask.as_ref()
    }

    /// The title and the words of the close waiting for your word.
    #[must_use]
    pub fn asked(&self) -> Option<(&str, &str)> {
        self.ask
            .as_ref()
            .map(|ask| (ask.title.as_str(), ask.body.as_str()))
    }

    /// Whether the ask up is answered by its button alone: a delete or an
    /// archive of many. A close key keeps what is asked about.
    pub(super) fn of_the_button(&self) -> bool {
        self.ask.as_ref().is_some_and(|ask| ask.what.button_only())
    }

    /// Whether the ask up is about one session.
    pub(super) fn about_a_session(&self) -> bool {
        self.ask
            .as_ref()
            .is_some_and(|ask| matches!(ask.what, Closing::Session(_)))
    }

    /// Put `ask` up and listen for its keys: `⏎` and `esc` keep, so a send
    /// typed past the card never closes anything. The field and the composer
    /// have these keys for themselves, so they are taken before they get
    /// there, while the ask is up and only then.
    pub(super) fn put_up(&mut self, ask: Ask, window: &mut Window, cx: &mut Context<Shell>) {
        let (this, own) = (cx.weak_entity(), window.window_handle());
        self.keys = Some(cx.intercept_keystrokes(move |event, window, cx| {
            let key = &event.keystroke;
            if window.window_handle() != own || key.modifiers.modified() {
                return;
            }
            // The composer has `⏎` for itself and the card guards a turn: both
            // keys keep. Only `⌘W` again and the button close.
            if !matches!(key.key.as_str(), "enter" | "escape") {
                return;
            }
            let _ = this.update(cx, |shell, cx| shell.answer_close(false, window, cx));
            cx.stop_propagation();
        }));
        self.ask = Some(ask);
        cx.notify();
    }

    /// Take the ask down, and its keys with it.
    pub(super) fn take(&mut self) -> Option<Ask> {
        let ask = self.ask.take()?;
        self.keys = None;
        Some(ask)
    }
}

impl Shell {
    /// The ask about a session becomes the ask about its workspace.
    pub(super) fn widen_close_to_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Closing::Session(key)) = self.closing.take().map(|ask| ask.what) else {
            return;
        };
        if let Some(at) = self.sessions.of_key(key) {
            self.close_workspace(self.sessions.open[at].group, window, cx);
        }
    }

    // -- a session ---------------------------------------------------------

    /// Close the open session `at`: at once when nothing is going on in it,
    /// else after you say so.
    pub fn close_session(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(slot) = self.sessions.open.get(at) else {
            return;
        };
        let key = slot.key;
        let session_view = slot.session_view.read(cx);
        let state = session_view.state();
        let mut losses = Losses::of(session_view, cx);
        let why = match reason(state) {
            Some(why) => why,
            // Nothing is going on in the session, but a shell is running in
            // its Terminal tab, and what it runs ends with it.
            None if losses.terminals > 0 => {
                losses.terminals = 0;
                "A shell is running in its Terminal tab; closing hangs it up."
            }
            None => {
                self.drop_session(key, window, cx);
                return;
            }
        };
        let title = self.sessions.title_of(at, &self.lists, cx);
        let body = format!("{why}{}", losses.words(true));
        let ask = Ask {
            what: Closing::Session(key),
            title: format!("Close “{title}”?"),
            body,
            yes: "Close session",
            no: "Keep open",
        };
        self.closing.put_up(ask, window, cx);
    }

    /// `⌘W` with nothing else open: the session in front closes, or, when it
    /// is the only one and has said nothing, the window.
    pub fn close_front_session(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let alone_and_silent = self.sessions.open.len() == 1
            && self.sessions.front().is_some_and(|session_view| {
                let session_view = session_view.read(cx);
                session_view.is_empty() && session_view.current.is_none()
            });
        if alone_and_silent || self.sessions.open.is_empty() {
            window.remove_window();
            return;
        }
        self.close_session(self.sessions.front_index(), window, cx);
    }

    /// Take the session with this key out of the window and stop its agent.
    pub(super) fn drop_session(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(at) = self.sessions.of_key(key) else {
            return;
        };
        let stops = self.leave_session(at, window, cx);
        self.stop_agents(stops, None, cx);
    }

    /// Take the open session `at` out of the window; the agent to stop comes
    /// back, for the caller to stop (and to do what must wait until it has).
    pub(super) fn leave_session(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<tokio::sync::mpsc::Sender<agent::AgentOp>> {
        let group = self.sessions.open[at].group;
        let path = self.lists.groups[group].path.clone();
        let stops = self.take_slots(&[at], window, cx);
        // The window is never left with no session while it has a workspace.
        if self.sessions.open.is_empty() {
            self.start_empty_in(path, window, cx);
        }
        self.after_close(cx);
        stops
    }

    // -- a workspace -------------------------------------------------------

    /// Close the workspace listed at `group` and every session open in it:
    /// at once when none is running or waiting, else after you say so.
    pub fn close_workspace(&mut self, group: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(found) = self.lists.groups.get(group) else {
            return;
        };
        let key = found.key.clone();
        let name = found.name.clone();
        let here: Vec<SessionActivity> = self
            .sessions
            .open
            .iter()
            .filter(|slot| slot.group == group)
            .map(|slot| slot.session_view.read(cx).state())
            .collect();
        let busy = here
            .iter()
            .filter(|state| **state == SessionActivity::Running)
            .count();
        let waiting = here
            .iter()
            .filter(|state| **state == SessionActivity::Waiting)
            .count();
        let mut losses = Losses {
            queued: 0,
            drafts: 0,
            terminals: 0,
            held: Vec::new(),
        };
        for slot in self.sessions.open.iter().filter(|slot| slot.group == group) {
            losses.add(Losses::of(slot.session_view.read(cx), cx));
        }
        if busy + waiting + losses.terminals == 0 {
            self.drop_workspace(&key, window, cx);
            return;
        }
        let mut body = format!("{} open in it", sessions(here.len()));
        let parts: Vec<String> = [(busy, "running"), (waiting, "waiting on you")]
            .into_iter()
            .filter(|(n, _)| *n > 0)
            .map(|(n, what)| format!("{n} {what}"))
            .collect();
        if parts.is_empty() {
            // Only shells in Terminal tabs: the losses say which.
            let _ = write!(
                body,
                "; closing hangs up their shells.{}",
                losses.words(false)
            );
        } else {
            let _ = write!(
                body,
                " ({}); closing stops their turns.{}",
                parts.join(", "),
                losses.words(false)
            );
        }
        let ask = Ask {
            what: Closing::Workspace(key),
            title: format!("Close {name}?"),
            body,
            yes: "Close project",
            no: "Keep open",
        };
        self.closing.put_up(ask, window, cx);
    }

    /// `⇧⌘W`: the workspace of the session in front.
    pub fn close_front_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(slot) = self.sessions.in_front() {
            self.close_workspace(slot.group, window, cx);
        }
    }

    /// Take the workspace with this folder (resolved) out of the sidebar, its
    /// sessions out of the window and its agents stopped; the app forgets it.
    fn drop_workspace(&mut self, key: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(group) = crate::directory::position_of(&self.lists.groups, key) else {
            return;
        };
        let here: Vec<usize> = self
            .sessions
            .open
            .iter()
            .enumerate()
            .filter(|(_, slot)| slot.group == group)
            .map(|(at, _)| at)
            .collect();
        let stops = self.take_slots(&here, window, cx);
        self.sessions.count_close(key);
        self.lists.groups.remove(group);
        // A menu on a row of it would act on what is gone.
        if self.menus.is_in(key) {
            self.close_menu(cx);
        }
        for slot in &mut self.sessions.open {
            if slot.group > group {
                slot.group -= 1;
            }
        }
        self.stop_agents(stops, Some(key.to_path_buf()), cx);
        if self.sessions.open.is_empty() {
            match self.lists.groups.first().map(|group| group.path.clone()) {
                Some(path) => self.start_empty_in(path, window, cx),
                None => cx.notify(),
            }
        }
        self.after_close(cx);
    }

    // -- the ask -----------------------------------------------------------

    /// Your word on the close that asked: `true` closes, `false` keeps.
    pub fn answer_close(&mut self, close: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ask) = self.closing.take() else {
            return;
        };
        cx.notify();
        if !close {
            // The session still leaves; only its worktree's files are kept.
            if let Closing::Tree(pending) = ask.what {
                self.answer_tree(pending, false, window, cx);
            }
            return;
        }
        match ask.what {
            Closing::Session(key) => self.drop_session(key, window, cx),
            Closing::Workspace(path) => self.drop_workspace(&path, window, cx),
            Closing::Delete(id) => self.delete_now(&id, window, cx),
            Closing::DeleteMany(ids) => self.delete_many_now(&ids, window, cx),
            Closing::ArchiveAll(path) => self.archive_all_now(&path, window, cx),
            Closing::Tree(pending) => self.answer_tree(pending, true, window, cx),
        }
    }

    // -- what closing does ---------------------------------------------------

    /// Remove the open sessions at `places` (ascending) and put another in
    /// front if the one in front went. The agents to stop come back.
    pub(super) fn take_slots(
        &mut self,
        places: &[usize],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<tokio::sync::mpsc::Sender<agent::AgentOp>> {
        let front_key = self.sessions.in_front().map(|slot| slot.key);
        let front_group = self.sessions.in_front().map(|slot| slot.group);
        let mut stops = Vec::new();
        let mut gone = Vec::new();
        for &at in places.iter().rev() {
            let slot = self.sessions.open.remove(at);
            // A session in a worktree that saved nothing leaves it nobody's.
            if let Some(tree) = slot
                .tree
                .as_ref()
                .filter(|_| slot.session_view.read(cx).current.is_none())
            {
                if let Some(found) = agent::worktree::of_cwd(&tree.folder) {
                    self.sessions.abandon(found);
                }
            }
            if let Some(link) = slot.session_view.read(cx).link() {
                stops.push(link.op_tx.clone());
            }
            gone.push(slot.key);
        }
        self.history.forget(&gone);
        for key in gone {
            self.withdraw(key, cx);
        }
        if self.sessions.open.is_empty() {
            self.sessions.set_front(0);
            // No session in front: the running line follows none.
            self.views
                .run_line()
                .update(cx, |line, cx| line.follow(None, cx));
            return stops;
        }
        // The one in front stays in front, wherever it is now.
        if let Some(at) = front_key.and_then(|key| self.sessions.of_key(key)) {
            self.sessions.set_front(at);
        } else if let Some(at) = self
            .history
            .current()
            .and_then(|key| self.sessions.of_key(key))
        {
            // It went: the session the history stands on, as a browser does
            // after a closed tab, so what is ahead of it is not lost.
            self.switch_to(at, window, cx);
        } else {
            // Nothing to stand on: the nearest session of its workspace, else
            // the first.
            let near = front_group
                .and_then(|group| {
                    let before = places
                        .first()
                        .copied()
                        .unwrap_or(0)
                        .min(self.sessions.open.len());
                    let same = |at: &usize| self.sessions.open[*at].group == group;
                    (0..before)
                        .rev()
                        .find(same)
                        .or_else(|| (before..self.sessions.open.len()).find(same))
                })
                .unwrap_or(0);
            self.switch_to(near, window, cx);
        }
        stops
    }

    /// Stop the agents behind `stops` on the bridge's runtime; with `folder`,
    /// forget that workspace's own capabilities after.
    pub(super) fn stop_agents(
        &mut self,
        stops: Vec<tokio::sync::mpsc::Sender<agent::AgentOp>>,
        folder: Option<PathBuf>,
        cx: &mut Context<Self>,
    ) {
        let Some(env) = self.env.clone() else {
            return;
        };
        let (fleet, memory) = (env.fleet.clone(), Arc::clone(&env.memory));
        // What the sessions closed empty leave behind, once their agents are
        // stopped: their worktrees, if nothing is in them.
        let abandoned = self.sessions.take_abandoning();
        let open = self.sessions.trees(None);
        let stopped = env.bridge.run(async move {
            for op_tx in stops {
                fleet.close(&op_tx).await;
            }
            if let Some(folder) = folder {
                fleet.forget_folder(&folder).await;
            }
            if abandoned.is_empty() {
                None
            } else {
                trees::abandon_all(memory, abandoned, open).await
            }
        });
        // The cancelled turn is saved while the agent stops, so the lists are
        // read again once it has, not before: a session closed in its first
        // turn stays listed, and an older one has its new time.
        cx.spawn(async move |this, cx| {
            let words = stopped.await.ok().flatten();
            let _ = this.update(cx, |shell, cx| {
                if let Some(words) = words {
                    shell.say(&words, cx);
                }
                shell.refresh_groups(cx);
            });
        })
        .detach();
    }

    /// An empty session in the workspace at `path`: the window never has no
    /// session while it has a workspace.
    fn start_empty_in(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let key = crate::directory::resolve(&path);
        let marker = StartingAgent::New(key.clone(), self.sessions.closes_of(&key));
        let with = StartWith::new_session(path, marker, StartFolder::Folder);
        self.start(with, window, cx);
    }

    /// The rest of a close: the badge, the notices of what is left, the
    /// lists, and what the window keeps.
    pub(super) fn after_close(&mut self, cx: &mut Context<Self>) {
        self.sync_looking(cx);
        self.show_badge(cx);
        self.announce_waiting(cx);
        self.refresh_groups(cx);
        self.keep_soon(cx);
        cx.notify();
    }

    /// Close N: the open ones that are idle close, through the Close path and
    /// without asking; one in use stays and is counted.
    pub(super) fn close_many(
        &mut self,
        ids: &[String],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_selection(cx);
        let mut keys = Vec::new();
        let mut staying = 0;
        for id in ids {
            let Some(slot) = self
                .sessions
                .of_id(id, cx)
                .map(|at| &self.sessions.open[at])
            else {
                continue;
            };
            if slot.session_view.read(cx).state().busy() {
                staying += 1;
            } else {
                keys.push(slot.key);
            }
        }
        let closed = keys.len();
        for key in keys {
            self.drop_session(key, window, cx);
        }
        self.say(&closed_words(closed, staying), cx);
    }
}

/// The card, centred in the window on the scrim every overlay has; a press
/// on the scrim keeps, as `esc` does.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn render(
    shell: &Shell,
    window: &Window,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let ask = shell.closing.ask().cloned()?;
    let t = *tokens(cx);
    let entity = cx.entity();
    let (yes, no) = (entity.clone(), entity);
    Some(overlay(
        "close-ask",
        PanelAnchor::Centre,
        card(&ask, &t, yes, no),
        &t,
        window,
        cx.listener(|shell, _: &MouseDownEvent, window, cx| shell.answer_close(false, window, cx)),
    ))
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn card(
    ask: &Ask,
    t: &Tokens,
    yes: gpui_kit::Entity<Shell>,
    no: gpui_kit::Entity<Shell>,
) -> impl IntoElement {
    let paint = Glyph::Waiting.paint(t);
    v_flex()
        .id("close-ask")
        .test_support()
        .occlude()
        .w(px(WIDTH))
        .gap(px(8.))
        .px(px(14.))
        .py(px(12.))
        .rounded(px(10.))
        .border_1()
        .border_color(t.warn)
        .bg(t.surface)
        .shadow(vec![BoxShadow {
            color: t.shadow,
            offset: point(px(0.), px(16.)),
            blur_radius: px(40.),
            spread_radius: px(0.),
            inset: false,
        }])
        .child(
            h_flex()
                .gap(px(8.))
                .items_center()
                .slot(TextRole::Ui, t)
                .strong()
                .text_color(paint)
                .child(Glyph::Waiting.icon(t))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .child(SharedString::from(ask.title.clone())),
                ),
        )
        .child(
            div()
                .slot(TextRole::Ui, t)
                .text_color(t.muted)
                .child(SharedString::from(ask.body.clone())),
        )
        .child(
            h_flex()
                .gap(px(8.))
                .items_center()
                .child(pill("close-ask-yes", ask.yes, true, t, {
                    move |_, window, app| {
                        yes.update(app, |shell, cx| shell.answer_close(true, window, cx));
                    }
                }))
                .child(pill("close-ask-no", ask.no, false, t, {
                    move |_, window, app| {
                        no.update(app, |shell, cx| shell.answer_close(false, window, cx));
                    }
                })),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn losses(queued: usize, drafts: usize, held: &[&str]) -> Losses {
        Losses {
            queued,
            drafts,
            terminals: 0,
            held: held.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn what_closing_drops_is_said_in_words() {
        assert_eq!(losses(0, 0, &[]).words(true), "");
        assert_eq!(
            losses(1, 0, &[]).words(true),
            " It also drops 1 queued message."
        );
        assert_eq!(
            losses(2, 1, &[]).words(true),
            " It also drops 2 queued messages and the draft."
        );
        assert_eq!(
            losses(0, 0, &["Revert src/a.rs"]).words(true),
            " It also drops the queued Revert src/a.rs."
        );
        assert_eq!(
            losses(1, 1, &["Commit 2 files"]).words(true),
            " It also drops 1 queued message, the draft and the queued Commit 2 files."
        );
        // Across a workspace's sessions only the counts are said.
        assert_eq!(
            losses(3, 2, &["Commit 1 file", "Revert a"]).words(false),
            " It also drops 3 queued messages, 2 drafts and 2 queued reverts or commits."
        );
        assert_eq!(
            losses(0, 1, &["Commit 1 file"]).words(false),
            " It also drops 1 draft and 1 queued revert or commit."
        );
        let with_terminals = |terminals| Losses {
            terminals,
            ..losses(1, 0, &[])
        };
        assert_eq!(
            with_terminals(1).words(true),
            " It also drops 1 queued message and the running terminal."
        );
        assert_eq!(
            with_terminals(2).words(false),
            " It also drops 1 queued message and 2 running terminals."
        );
    }
}
