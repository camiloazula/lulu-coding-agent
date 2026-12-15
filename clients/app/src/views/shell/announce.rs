//! Watching the open sessions and announcing the ones that are not in front:
//! a question waiting, a turn finished, the notice that says so (a card in the
//! window, or the system's when the window is behind), what a press on it does,
//! and the dock badge.
//!
//! What is up ([`Announcements`]) is this file's: the cards in the window, the
//! system's notifications posted, and whether the window is in front, which
//! decides between the two. What a session's change owes the person, and what
//! a press on a notice does, read the open sessions and stay the window's.

use std::collections::HashMap;
use std::time::Duration;

use gpui_kit::{App, Context, Window};

use agent::question::ApprovalChoice;

use super::{Glance, Shell};
use crate::directory::{self, SessionActivity};
use crate::glint;
use crate::notify::{self, Action, NoticeReason, Notification, Poster};

/// How long a finished turn's card stays up.
const FINISHED_FOR: Duration = Duration::from_secs(8);

/// The light on a running session's title moves a letter at each tick (80 ms);
/// after it has crossed the title it rests this many ticks and one more (see
/// `glint::head`), about three seconds, before it sweeps the title again.
const GLINT_REST: usize = 40;

/// A card in the window announcing a session that is not in front.
pub(in crate::views) struct Toast {
    pub notice: Notification,
}

/// What the window has announced of the sessions not in front: the cards in
/// the window and the system's notifications, and whether the window is in
/// front.
pub struct Announcements {
    poster: Box<dyn Poster>,
    /// System notifications up, by tag.
    posted: HashMap<String, Notification>,
    toasts: Vec<Toast>,
    /// The window is in front.
    active: bool,
}

impl Announcements {
    /// Nothing announced yet, in a window in front when `active`.
    pub(super) fn new(active: bool) -> Self {
        Self {
            poster: Box::new(notify::System),
            posted: HashMap::new(),
            toasts: Vec::new(),
            active,
        }
    }

    /// The cards announcing sessions that are not in front.
    #[must_use]
    pub fn announced(&self) -> Vec<&Notification> {
        self.toasts.iter().map(|toast| &toast.notice).collect()
    }

    pub(in crate::views) fn toasts(&self) -> &[Toast] {
        &self.toasts
    }

    /// Show notifications through `poster` instead of the system.
    pub(super) fn set_poster(&mut self, poster: Box<dyn Poster>) {
        self.poster = poster;
    }

    /// The window is in front.
    #[must_use]
    pub fn is_active(&self) -> bool {
        self.active
    }

    /// The window came to the front, or went behind; whether it moved.
    pub(super) fn set_active(&mut self, active: bool) -> bool {
        if self.active == active {
            return false;
        }
        self.active = active;
        true
    }

    /// The dock's badge says `count` sessions wait.
    pub(super) fn show_badge(&mut self, count: usize) {
        self.poster.badge(count);
    }

    /// Show a notice where it can be seen: a card in the window while the
    /// window is in front, else the system's; with a chime when `sounding`.
    pub(super) fn announce(
        &mut self,
        notice: Notification,
        sounding: bool,
        cx: &mut Context<Shell>,
    ) {
        if sounding {
            self.poster.chime();
        }
        if self.active {
            self.show_card(notice, cx);
        } else {
            self.post(&notice, cx);
        }
        cx.notify();
    }

    /// A card in the window for `notice`; a finished turn's goes by itself.
    pub(super) fn show_card(&mut self, notice: Notification, cx: &mut Context<Shell>) {
        let tag = notice.tag();
        self.toasts.retain(|toast| toast.notice.tag() != tag);
        if notice.kind == NoticeReason::Finished {
            let key = notice.session;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(FINISHED_FOR).await;
                let _ = this.update(cx, |shell, cx| {
                    shell.announcements.toasts.retain(|toast| {
                        !(toast.notice.session == key
                            && toast.notice.kind == NoticeReason::Finished)
                    });
                    cx.notify();
                });
            })
            .detach();
        }
        self.toasts.push(Toast { notice });
    }

    fn post(&mut self, notice: &Notification, cx: &mut App) {
        self.poster.post(notice, cx);
        self.posted.insert(notice.tag(), notice.clone());
    }

    /// Whether a notice with this tag is up, as a card or in the system.
    pub(super) fn is_announced(&self, tag: &str) -> bool {
        self.posted.contains_key(tag) || self.toasts.iter().any(|toast| toast.notice.tag() == tag)
    }

    /// The question, or the turn, a notice was about is over: take it back.
    pub(super) fn take_back(&mut self, key: u64, kind: NoticeReason, cx: &mut App) {
        let tag = notify::tag(key, kind);
        self.toasts.retain(|toast| toast.notice.tag() != tag);
        if self.posted.remove(&tag).is_some() {
            self.poster.dismiss(&tag, cx);
        }
    }

    /// Everything about the session `key` that was announced is taken back:
    /// the person is looking at it. Whether a card went.
    pub(super) fn withdraw(&mut self, key: u64, cx: &mut App) -> bool {
        let before = self.toasts.len();
        self.toasts.retain(|toast| toast.notice.session != key);
        let tags: Vec<String> = self
            .posted
            .keys()
            .filter(|tag| notify::parse_tag(tag).is_some_and(|(session, _)| session == key))
            .cloned()
            .collect();
        for tag in tags {
            self.poster.dismiss(&tag, cx);
            self.posted.remove(&tag);
        }
        before != self.toasts.len()
    }

    /// The app is quitting: take back every notification this launch posted.
    /// The system keeps a delivered one after the process is gone, and it would
    /// name a question nobody is asking.
    pub(super) fn dismiss_all(&mut self, cx: &mut App) {
        let up: Vec<String> = self.posted.drain().map(|(tag, _)| tag).collect();
        for tag in up {
            self.poster.dismiss(&tag, cx);
        }
    }

    /// The window came to the front: what was posted to the system while it
    /// was behind is taken back, and those of it `unseen` says are cards in
    /// the window now.
    fn bring_in(&mut self, cx: &mut Context<Shell>, unseen: impl Fn(&Notification, &App) -> bool) {
        let up: Vec<(String, Notification)> = self.posted.drain().collect();
        for (tag, notice) in up {
            self.poster.dismiss(&tag, cx);
            if unseen(&notice, cx) {
                self.show_card(notice, cx);
            }
        }
    }

    /// The window went behind: a card in a window nobody sees is posted to
    /// the system.
    fn post_cards(&mut self, cx: &mut App) {
        let cards: Vec<Notification> = self
            .toasts
            .iter()
            .filter(|toast| matches!(toast.notice.kind, NoticeReason::Question { .. }))
            .map(|toast| toast.notice.clone())
            .collect();
        self.toasts.clear();
        for notice in cards {
            self.post(&notice, cx);
        }
    }
}

impl Shell {
    /// A session changed: see what of it the window shows, and whether the
    /// person is owed word of it.
    pub(super) fn changed(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(at) = self.sessions.of_key(key) else {
            return;
        };
        // The light on a running session's title in the sidebar moves with that
        // session's tick. The sidebar is told only when the light is somewhere
        // else (or gone), and only while it is drawn: a hidden sidebar and the
        // closed floating sidebar cost no frame, and a resting light costs none either.
        let glow = self.glow_of(at, cx);
        if glow != self.sessions.open[at].glow {
            self.sessions.open[at].glow = glow;
            if self.dock.drawn() {
                cx.notify();
            }
        }
        let now = Glance::of(self.sessions.open[at].session_view.read(cx));
        let before = std::mem::replace(&mut self.sessions.open[at].last, now.clone());
        if now == before {
            return;
        }
        if now.pane != before.pane
            || now.pane_open != before.pane_open
            || now.pane_tab != before.pane_tab
        {
            self.keep_soon(cx);
        }
        if now.id != before.id || now.title != before.title || now.saves != before.saves {
            self.refresh_groups(cx);
        }
        // A turn began or ended: the folder it works in may have changed.
        if (now.state == SessionActivity::Running) != (before.state == SessionActivity::Running) {
            self.refresh_git_of_open_session(at, cx);
        }
        if now.id != before.id {
            // The agent's session, for a config handed to it from Settings.
            if let (Some(id), Some(link), Some(_)) = (
                &now.id,
                self.sessions.open[at].session_view.read(cx).link(),
                &self.env,
            ) {
                link.saver.set_agent_session(&link.op_tx, id);
            }
        }
        let seen = at == self.sessions.front_index() && self.window_in_front();
        if before.question != now.question {
            // The question this session asked is over, or a new one is.
            if let Some(old) = before.question {
                self.announcements
                    .take_back(key, NoticeReason::Question { approval_id: old }, cx);
            }
            if let Some(approval_id) = now.question {
                if !seen {
                    self.ask(at, approval_id, cx);
                }
            }
        }
        if before.state == SessionActivity::Running
            && now.state != SessionActivity::Running
            && now.state != SessionActivity::Waiting
            && !seen
        {
            self.finished(at, cx);
        }
        self.show_badge(cx);
        cx.notify();
    }

    /// Where the light stands on the title of the open session `at` in the
    /// sidebar: the head of the glint while its turn runs and the light is on
    /// its letters, none otherwise (no turn, a question waiting, the light at
    /// rest, a held clock).
    fn glow_of(&self, at: usize, cx: &App) -> Option<usize> {
        let session_view = self.sessions.open[at].session_view.read(cx);
        if session_view.state() != SessionActivity::Running {
            return None;
        }
        let letters = self.sessions.title_of(at, &self.lists, cx).chars().count();
        let head = glint::head(
            u64::from(session_view.ticker().light()?),
            letters,
            GLINT_REST,
        );
        glint::on_text(head, letters).then_some(head)
    }

    /// Where the light stands on the title of the open session `at`, as the
    /// sidebar last heard of it.
    #[must_use]
    pub fn glow(&self, at: usize) -> Option<usize> {
        self.sessions.open.get(at).and_then(|slot| slot.glow)
    }

    pub(super) fn show_badge(&mut self, cx: &App) {
        let count = directory::waiting(&self.sessions.opens(&self.lists, cx));
        self.announcements.show_badge(count);
    }

    /// Whether notifications are on (`app.notifications`).
    fn notifying(&self) -> bool {
        self.env
            .as_ref()
            .is_none_or(|env| env.saver.config().app.notifications())
    }

    /// Whether a notification makes a sound (`app.sound`, off unless set).
    fn sounding(&self) -> bool {
        self.env
            .as_ref()
            .is_some_and(|env| env.saver.config().app.sound())
    }

    /// The workspace and the session's name, for a notice's title.
    fn name_of(&self, at: usize, cx: &App) -> String {
        let session_view = self.sessions.open[at].session_view.read(cx);
        // The workspace's name, also for a session in one of its worktrees.
        let folder = self
            .lists
            .groups
            .get(self.sessions.open[at].group)
            .map_or_else(String::new, |group| group.name.clone());
        let name = session_view
            .current
            .as_deref()
            .and_then(|id| {
                self.lists
                    .groups
                    .iter()
                    .flat_map(|group| &group.saved)
                    .find(|row| row.id == id)
                    .map(|row| row.title.clone())
            })
            .unwrap_or_else(|| session_view.title());
        format!("{folder} · {name}")
    }

    /// A session not in front asks a question.
    fn ask(&mut self, at: usize, approval_id: u64, cx: &mut Context<Self>) {
        if !self.notifying() {
            return;
        }
        let Some(prompt) = self.sessions.open[at]
            .session_view
            .read(cx)
            .conversation
            .question
            .clone()
        else {
            return;
        };
        let notice = Notification {
            session: self.sessions.open[at].key,
            kind: NoticeReason::Question { approval_id },
            title: self.name_of(at, cx),
            body: notify::asks(&prompt),
        };
        let sounding = self.sounding();
        self.announcements.announce(notice, sounding, cx);
    }

    /// A session not in front finished a turn.
    fn finished(&mut self, at: usize, cx: &mut Context<Self>) {
        if !self.notifying() {
            return;
        }
        let session_view = self.sessions.open[at].session_view.read(cx);
        let stopped = session_view.state() == SessionActivity::Stopped;
        let body = session_view
            .conversation
            .turns()
            .last()
            .map(|turn| turn.summary.clone())
            .filter(|summary| !summary.is_empty())
            .unwrap_or_else(|| {
                if stopped {
                    "The turn stopped early.".to_string()
                } else {
                    "The turn finished.".to_string()
                }
            });
        let notice = Notification {
            session: self.sessions.open[at].key,
            kind: NoticeReason::Finished,
            title: self.name_of(at, cx),
            body,
        };
        let sounding = self.sounding();
        self.announcements.announce(notice, sounding, cx);
    }

    /// Announce every question that waits in a session nobody is looking at
    /// and has no notice yet: one asked while its session was in front and
    /// then left, or while the window was behind.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn announce_waiting(&mut self, cx: &mut Context<Self>) {
        let waiting: Vec<(usize, u64)> = self
            .sessions
            .open
            .iter()
            .enumerate()
            .filter(|(at, _)| !(*at == self.sessions.front_index() && self.window_in_front()))
            .filter_map(|(at, slot)| {
                slot.session_view
                    .read(cx)
                    .conversation
                    .question
                    .as_ref()
                    .map(|q| (at, q.approval_id))
            })
            .filter(|(at, approval_id)| {
                let tag = notify::tag(
                    self.sessions.open[*at].key,
                    NoticeReason::Question {
                        approval_id: *approval_id,
                    },
                );
                !self.announcements.is_announced(&tag)
            })
            .collect();
        for (at, approval_id) in waiting {
            self.ask(at, approval_id, cx);
        }
    }

    /// The window came to the front, or went behind.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn activation(&mut self, active: bool, cx: &mut Context<Self>) {
        if !self.announcements.set_active(active) {
            return;
        }
        self.sync_looking(cx);
        // `ctrl` let go while the window is behind is never heard: the cycle
        // ends as if it had been.
        if !active {
            self.end_cycle(cx);
        }
        if active {
            // What was posted to the system while the window was behind is
            // in the window now: the questions still waiting (below) and the
            // turns that finished and were not looked at.
            let (open, front) = (&self.sessions.open, self.sessions.front_index());
            self.announcements.bring_in(cx, |notice, cx| {
                notice.kind == NoticeReason::Finished
                    && open
                        .iter()
                        .position(|slot| slot.key == notice.session)
                        .is_some_and(|at| {
                            at != front
                                && open[at].session_view.read(cx).state() == SessionActivity::Done
                        })
            });
            let front_key = self.sessions.in_front().map(|slot| slot.key);
            let waiting: Vec<(usize, u64)> = self
                .sessions
                .open
                .iter()
                .enumerate()
                .filter(|(_, slot)| Some(slot.key) != front_key)
                .filter_map(|(at, slot)| {
                    slot.session_view
                        .read(cx)
                        .conversation
                        .question
                        .as_ref()
                        .map(|q| (at, q.approval_id))
                })
                .collect();
            for (at, approval_id) in waiting {
                self.ask(at, approval_id, cx);
            }
            if let Some(key) = front_key {
                self.withdraw(key, cx);
            }
            self.refresh_branches(cx);
            self.refresh_git(cx);
        } else {
            // A card in a window nobody sees is posted to the system.
            self.announcements.post_cards(cx);
            // And a question asked while its session was in front, which
            // nobody was told of, is told now.
            self.announce_waiting(cx);
        }
        cx.notify();
    }

    /// The person pressed `action` on a notice about `session`. Allow once
    /// and Deny answer the question it was about, and only if that question
    /// still waits; Open switches to the session.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub fn respond(
        &mut self,
        session: u64,
        kind: NoticeReason,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.sessions.of_key(session) else {
            return;
        };
        match (action, kind) {
            (Action::Open, _) => {
                self.announcements.take_back(session, kind, cx);
                self.switch_to(at, window, cx);
            }
            (Action::AllowOnce | Action::Deny, NoticeReason::Question { approval_id }) => {
                let choice = if action == Action::Deny {
                    ApprovalChoice::Deny
                } else {
                    ApprovalChoice::AllowOnce
                };
                let session_view = self.sessions.open[at].session_view.clone();
                let waits = session_view
                    .read(cx)
                    .conversation
                    .question
                    .as_ref()
                    .is_some_and(|q| q.approval_id == approval_id);
                if waits {
                    session_view.update(cx, |session_view, cx| {
                        session_view.answer_question_from_afar(choice, cx);
                    });
                }
                self.announcements.take_back(session, kind, cx);
            }
            // A finished turn has nothing to allow.
            (Action::AllowOnce | Action::Deny, NoticeReason::Finished) => {}
        }
        cx.notify();
    }
}
