//! Watching the open sessions and announcing the ones that are not in front:
//! a question waiting, a turn finished, the notice that says so (a card in the
//! window, or the system's when the window is behind), what a press on it does,
//! and the dock badge.

use gpui_kit::{App, Context, Window};

use agent::question::Choice;

use super::{Shell, Toast, FINISHED_FOR, GLINT_REST};
use crate::directory::{self, State};
use crate::glint;
use crate::notify::{self, Action, Kind, Notice};

impl Shell {
    /// A session changed: see what of it the window shows, and whether the
    /// person is owed word of it.
    pub(super) fn changed(&mut self, key: u64, cx: &mut Context<Self>) {
        let Some(at) = self.slot_of_key(key) else {
            return;
        };
        // The light on a running session's title in the sidebar moves with that
        // session's tick. The sidebar is told only when the light is somewhere
        // else (or gone), and only while it is drawn: a hidden sidebar and the
        // closed floating sidebar cost no frame, and a resting light costs none either.
        let glow = self.glow_of(at, cx);
        if glow != self.open[at].glow {
            self.open[at].glow = glow;
            if self.sidebar_drawn() {
                cx.notify();
            }
        }
        let now = Self::glance(self.open[at].ws.read(cx));
        let before = std::mem::replace(&mut self.open[at].last, now.clone());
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
        if (now.state == State::Running) != (before.state == State::Running) {
            self.refresh_git_of_slot(at, cx);
        }
        if now.id != before.id {
            // The agent's session, for a config handed to it from Settings.
            if let (Some(id), Some(link), Some(_)) =
                (&now.id, self.open[at].ws.read(cx).link(), &self.env)
            {
                link.saver.set_agent_session(&link.op_tx, id);
            }
        }
        let seen = at == self.front && self.active;
        if before.question != now.question {
            // The question this session asked is over, or a new one is.
            if let Some(old) = before.question {
                self.take_back(key, Kind::Question { approval_id: old }, cx);
            }
            if let Some(approval_id) = now.question {
                if !seen {
                    self.ask(at, approval_id, cx);
                }
            }
        }
        if before.state == State::Running
            && now.state != State::Running
            && now.state != State::Waiting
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
        let ws = self.open[at].ws.read(cx);
        if ws.state() != State::Running {
            return None;
        }
        let letters = self.title_of_slot(at, cx).chars().count();
        let head = glint::head(u64::from(ws.light()?), letters, GLINT_REST);
        glint::on_text(head, letters).then_some(head)
    }

    /// Where the light stands on the title of the open session `at`, as the
    /// sidebar last heard of it.
    #[must_use]
    pub fn glow(&self, at: usize) -> Option<usize> {
        self.open.get(at).and_then(|slot| slot.glow)
    }

    pub(super) fn show_badge(&mut self, cx: &App) {
        let count = directory::waiting(&self.opens(cx));
        self.poster.badge(count);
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
        let ws = self.open[at].ws.read(cx);
        // The workspace's name, also for a session in one of its worktrees.
        let folder = self
            .groups
            .get(self.open[at].group)
            .map_or_else(String::new, |group| group.name.clone());
        let name = ws
            .current
            .as_deref()
            .and_then(|id| {
                self.groups
                    .iter()
                    .flat_map(|group| &group.saved)
                    .find(|row| row.id == id)
                    .map(|row| row.title.clone())
            })
            .unwrap_or_else(|| ws.title());
        format!("{folder} · {name}")
    }

    /// A session not in front asks a question.
    fn ask(&mut self, at: usize, approval_id: u64, cx: &mut Context<Self>) {
        if !self.notifying() {
            return;
        }
        let Some(prompt) = self.open[at].ws.read(cx).conversation.question.clone() else {
            return;
        };
        let notice = Notice {
            session: self.open[at].key,
            kind: Kind::Question { approval_id },
            title: self.name_of(at, cx),
            body: notify::asks(&prompt),
        };
        self.announce(notice, cx);
    }

    /// A session not in front finished a turn.
    fn finished(&mut self, at: usize, cx: &mut Context<Self>) {
        if !self.notifying() {
            return;
        }
        let ws = self.open[at].ws.read(cx);
        let stopped = ws.state() == State::Stopped;
        let body = ws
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
        let notice = Notice {
            session: self.open[at].key,
            kind: Kind::Finished,
            title: self.name_of(at, cx),
            body,
        };
        self.announce(notice, cx);
    }

    /// Show a notice where it can be seen: a card in the window while the
    /// window is in front, else the system's.
    fn announce(&mut self, notice: Notice, cx: &mut Context<Self>) {
        if self.sounding() {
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
    fn show_card(&mut self, notice: Notice, cx: &mut Context<Self>) {
        let tag = notice.tag();
        self.toasts.retain(|toast| toast.notice.tag() != tag);
        if notice.kind == Kind::Finished {
            let key = notice.session;
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(FINISHED_FOR).await;
                let _ = this.update(cx, |shell, cx| {
                    shell.toasts.retain(|toast| {
                        !(toast.notice.session == key && toast.notice.kind == Kind::Finished)
                    });
                    cx.notify();
                });
            })
            .detach();
        }
        self.toasts.push(Toast { notice });
    }

    fn post(&mut self, notice: &Notice, cx: &mut App) {
        self.poster.post(notice, cx);
        self.posted.insert(notice.tag(), notice.clone());
    }

    /// Whether a notice with this tag is up, as a card or in the system.
    fn is_announced(&self, tag: &str) -> bool {
        self.posted.contains_key(tag) || self.toasts.iter().any(|toast| toast.notice.tag() == tag)
    }

    /// Announce every question that waits in a session nobody is looking at
    /// and has no notice yet: one asked while its session was in front and
    /// then left, or while the window was behind.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn announce_waiting(&mut self, cx: &mut Context<Self>) {
        let waiting: Vec<(usize, u64)> = self
            .open
            .iter()
            .enumerate()
            .filter(|(at, _)| !(*at == self.front && self.active))
            .filter_map(|(at, slot)| {
                slot.ws
                    .read(cx)
                    .conversation
                    .question
                    .as_ref()
                    .map(|q| (at, q.approval_id))
            })
            .filter(|(at, approval_id)| {
                let tag = notify::tag(
                    self.open[*at].key,
                    Kind::Question {
                        approval_id: *approval_id,
                    },
                );
                !self.is_announced(&tag)
            })
            .collect();
        for (at, approval_id) in waiting {
            self.ask(at, approval_id, cx);
        }
    }

    /// The question, or the turn, a notice was about is over: take it back.
    pub(super) fn take_back(&mut self, key: u64, kind: Kind, cx: &mut Context<Self>) {
        let tag = notify::tag(key, kind);
        self.toasts.retain(|toast| toast.notice.tag() != tag);
        if self.posted.remove(&tag).is_some() {
            self.poster.dismiss(&tag, cx);
        }
    }

    /// The app is quitting: take back every notification this launch posted.
    /// The system keeps a delivered one after the process is gone, and it would
    /// name a question nobody is asking.
    pub(super) fn dismiss_all(&mut self, cx: &mut Context<Self>) {
        let up: Vec<String> = self.posted.drain().map(|(tag, _)| tag).collect();
        for tag in up {
            self.poster.dismiss(&tag, cx);
        }
    }

    /// The window came to the front, or went behind.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn activation(&mut self, active: bool, cx: &mut Context<Self>) {
        if self.active == active {
            return;
        }
        self.active = active;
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
            let up: Vec<(String, Notice)> = self.posted.drain().collect();
            for (tag, notice) in up {
                self.poster.dismiss(&tag, cx);
                let unseen = notice.kind == Kind::Finished
                    && self.slot_of_key(notice.session).is_some_and(|at| {
                        at != self.front && self.open[at].ws.read(cx).state() == State::Done
                    });
                if unseen {
                    self.show_card(notice, cx);
                }
            }
            let front_key = self.open.get(self.front).map(|slot| slot.key);
            let waiting: Vec<(usize, u64)> = self
                .open
                .iter()
                .enumerate()
                .filter(|(_, slot)| Some(slot.key) != front_key)
                .filter_map(|(at, slot)| {
                    slot.ws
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
            let cards: Vec<Notice> = self
                .toasts
                .iter()
                .filter(|toast| matches!(toast.notice.kind, Kind::Question { .. }))
                .map(|toast| toast.notice.clone())
                .collect();
            self.toasts.clear();
            for notice in cards {
                self.post(&notice, cx);
            }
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
        kind: Kind,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(at) = self.slot_of_key(session) else {
            return;
        };
        match (action, kind) {
            (Action::Open, _) => {
                self.take_back(session, kind, cx);
                self.switch_to(at, window, cx);
            }
            (Action::AllowOnce | Action::Deny, Kind::Question { approval_id }) => {
                let choice = if action == Action::Deny {
                    Choice::Deny
                } else {
                    Choice::AllowOnce
                };
                let ws = self.open[at].ws.clone();
                let waits = ws
                    .read(cx)
                    .conversation
                    .question
                    .as_ref()
                    .is_some_and(|q| q.approval_id == approval_id);
                if waits {
                    ws.update(cx, |ws, cx| ws.answer_question_from_afar(choice, cx));
                }
                self.take_back(session, kind, cx);
            }
            // A finished turn has nothing to allow.
            (Action::AllowOnce | Action::Deny, Kind::Finished) => {}
        }
        cx.notify();
    }
}
