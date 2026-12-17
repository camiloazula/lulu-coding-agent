//! Starting sessions (`app.md` §13): opening a saved session (in front if it
//! is open, else on an agent started in its folder, with its turns put back),
//! a new session in a workspace or in a worktree made for it, and what a
//! session is given as it comes: its saved turns, or its starters.
//!
//! The welcome's setup row asks the window for another place to begin
//! (`app.md` §9.16): another workspace, or a worktree of this one, or back to
//! a plain session. The empty session being set up is replaced by the session
//! that starts in that place: what is typed in it when the new one is there,
//! its images and long pastes too, goes along, and the empty one is closed
//! behind, with its clean worktree if it had one (`take_slots` leaves a
//! worktree whose session saved nothing nobody's, and `abandon_all` removes it
//! with its branch). One move from a session is on its way at a time. Also
//! what the window tells the session in front about it: where it could begin
//! ([`Setup`]).

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{AppContext as _, Context, Entity, WeakEntity, Window};

use super::trees::{self, StartFolder};
use super::{Clock, Link, Resume, Shell, Started, StartingAgent};
use crate::directory;
use crate::starters;
use crate::views::empty::setup::{Folder, Setup};
use crate::views::SessionView;

/// The agents on their way, each kept to one start by its marker: a part of
/// the open sessions.
#[derive(Default)]
pub(super) struct Starts {
    agents: HashSet<StartingAgent>,
}

impl Starts {
    /// Whether an agent for `marker` is on its way.
    pub(super) fn is_starting(&self, marker: &StartingAgent) -> bool {
        self.agents.contains(marker)
    }

    /// An agent for `marker` is on its way; whether it was not already.
    pub(super) fn begin_start(&mut self, marker: StartingAgent) -> bool {
        self.agents.insert(marker)
    }

    /// The agent for `marker` is there, or will not be.
    pub(super) fn end_start(&mut self, marker: &StartingAgent) {
        self.agents.remove(marker);
    }
}

/// What a session on its way takes from the empty session it replaces: that
/// session's key. The text and what its chips stand for are read from it when
/// the new session is there, not when it was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Carry {
    left: u64,
}

/// What a session starts with: the workspace at `path`, the `marker` that
/// keeps it to one agent, the saved session to `resume` if any, and the
/// folder it runs in (`place`).
pub(super) struct StartWith {
    pub(super) path: PathBuf,
    pub(super) marker: StartingAgent,
    pub(super) resume: Option<Resume>,
    pub(super) place: StartFolder,
}

impl StartWith {
    /// A start of a new session: nothing to resume.
    pub(super) const fn new_session(
        path: PathBuf,
        marker: StartingAgent,
        place: StartFolder,
    ) -> Self {
        Self {
            path,
            marker,
            resume: None,
            place,
        }
    }
}

impl Shell {
    /// Open the session `id`: in front if it is open, else on an agent
    /// started in its folder, with its turns put back. `find` brings the
    /// turn that holds it into view.
    pub fn open_session(
        &mut self,
        id: &str,
        find: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_float(cx);
        if let Some(at) = self.sessions.of_id(id, cx) {
            self.switch_to(at, window, cx);
            if let Some(find) = find {
                self.reveal(at, &find, cx);
            }
            return;
        }
        let Some(env) = self.env.clone() else {
            return;
        };
        let id = id.to_string();
        // On its way already (a double click, a second press of the same
        // key): it comes to the front when it is there.
        if self.sessions.is_starting(&StartingAgent::Saved(id.clone())) {
            return;
        }
        // The folder it was saved in: a listed session says so (a session in a
        // worktree is listed under its workspace and starts in the worktree);
        // one found by search may be in a workspace not listed yet.
        let known = self.lists.groups.iter().find_map(|group| {
            group
                .saved
                .iter()
                .chain(&group.archived)
                .find(|row| row.id == id)
                .map(|row| {
                    (
                        group.path.clone(),
                        row.tree.as_ref().map_or(StartFolder::Folder, |tree| {
                            StartFolder::Tree(tree.folder.clone())
                        }),
                    )
                })
        });
        if let Some((path, place)) = known {
            let marker = StartingAgent::Saved(id.clone());
            let resume = Some(Resume { id, find });
            self.start(
                StartWith {
                    path,
                    marker,
                    resume,
                    place,
                },
                window,
                cx,
            );
            return;
        }
        self.sessions.begin_start(StartingAgent::Saved(id.clone()));
        let memory = Arc::clone(&env.memory);
        let wanted = id.clone();
        let meta = env
            .bridge
            .run(async move { memory.session_meta(&wanted).await });
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Some(meta)) = meta.await else {
                let _ = this.update(cx, |shell, _| {
                    shell.sessions.end_start(&StartingAgent::Saved(id));
                });
                return;
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                let cwd = PathBuf::from(&meta.cwd);
                // A session saved in a worktree belongs to the workspace that
                // made it and runs in the worktree.
                let (path, place) = match agent::worktree::of_cwd(&cwd) {
                    Some((workspace, _)) => (workspace, StartFolder::Tree(cwd)),
                    None => (cwd, StartFolder::Folder),
                };
                let marker = StartingAgent::Saved(id.clone());
                // Counted already, above, while the folder was being found.
                shell.sessions.end_start(&marker);
                let resume = Some(Resume { id, find });
                shell.start(
                    StartWith {
                        path,
                        marker,
                        resume,
                        place,
                    },
                    window,
                    cx,
                );
            });
        })
        .detach();
    }

    /// Start an agent for a session of the workspace `with.path`, in the
    /// folder `with.place` says, and adopt it as a session, resuming one if
    /// asked.
    pub(super) fn start(&mut self, with: StartWith, window: &mut Window, cx: &mut Context<Self>) {
        let StartWith {
            path,
            marker,
            resume,
            place,
        } = with;
        let Some(env) = self.env.clone() else {
            self.say(
                "Sessions start with the app's agents; this window has none.",
                cx,
            );
            return;
        };
        // One agent at a time for each thing asked for.
        if !self.sessions.begin_start(marker.clone()) {
            return;
        }
        let fleet = env.fleet.clone();
        let workspace = path.clone();
        // The workspace may be closed while this agent is on its way: the
        // folder's close count tells (see [`closing`]).
        let key = directory::resolve(&path);
        let closes = self.sessions.closes_of(&key);
        let started = env
            .bridge
            .run(async move { trees::launch(fleet, workspace, place).await });
        cx.spawn_in(window, async move |this, cx| {
            let (started, note) = match started.await {
                Ok(Ok(started)) => started,
                Ok(Err(why)) => return start_failed(&this, &marker, why.to_string(), cx),
                Err(failed) => return start_failed(&this, &marker, failed.to_string(), cx),
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.sessions.end_start(&marker);
                let carry = shell.sessions.take_carry(&marker);
                let front = shell.front_to_keep(carry.as_ref(), cx);
                if shell.sessions.closes_of(&key) == closes {
                    if let Some(session_view) =
                        shell.adopt_started(started, path, resume, window, cx)
                    {
                        if let Some(note) = note {
                            session_view
                                .update(cx, |session_view, cx| session_view.notice(note, cx));
                        }
                        if let Some(carry) = carry {
                            shell.carry_over(&session_view, carry, window, cx);
                        }
                        if let Some(front) = front {
                            shell.keep_front(front, window, cx);
                        }
                    }
                } else {
                    // Its workspace was closed meanwhile: it does not bring
                    // the workspace back.
                    shell.stop_agents(vec![started.op_tx.clone()], Some(key), cx);
                }
            });
        })
        .detach();
    }

    /// Make the session of an agent just started, and give it what it opens
    /// with.
    fn adopt_started(
        &mut self,
        started: Started,
        path: PathBuf,
        resume: Option<Resume>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Entity<SessionView>> {
        let env = self.env.clone()?;
        let Started {
            op_tx,
            events,
            workspace,
            folders,
            facts,
            notices,
            ..
        } = started;
        let events = env.bridge.forward(events, |event| event);
        let link = Link {
            bridge: env.bridge.clone(),
            op_tx,
            memory: Arc::clone(&env.memory),
            saver: Arc::clone(&env.saver),
        };
        let clock = self.clock;
        let resuming = resume.as_ref().map(|resume| resume.id.clone());
        let session_view = cx.new(|cx| {
            let mut session_view =
                SessionView::new(Some(link), Some(events), facts, workspace, window, cx);
            if clock == Clock::Still {
                session_view.hold_clock_still();
            }
            // Its session from the first moment, not once the transcript has
            // been read: asking for the session meanwhile finds this one.
            session_view.current = resuming;
            // What the folder's project config may not set, said once, as at
            // the TUI's start.
            session_view.notices = notices;
            session_view.set_run_folders(folders);
            session_view
        });
        self.adopt(session_view.clone(), path.clone(), window, cx);
        match resume {
            Some(resume) => self.load(&session_view, resume, cx),
            None => self.gather_starters(&session_view, path, cx),
        }
        Some(session_view)
    }

    /// Put the saved turns of `resume.id` into `session_view`, and bring the one with
    /// `resume.find` into view.
    fn load(&mut self, session_view: &Entity<SessionView>, resume: Resume, cx: &mut Context<Self>) {
        let Some(env) = self.env.clone() else {
            return;
        };
        let memory = Arc::clone(&env.memory);
        let wanted = resume.id.clone();
        // The transcript and what its turns did, read together off the
        // window's thread: a record that does not read is turns shown as
        // saved, never a failed open.
        let loaded = env.bridge.run(async move {
            let messages = memory.load_transcript(&wanted).await?;
            let recorded = agent::turn::trace::Recorded::read(&memory.load_trace(&wanted).await);
            Ok::<_, agent::capabilities_core::MemoryError>((messages, recorded))
        });
        let session_view = session_view.downgrade();
        cx.spawn(async move |_, cx| {
            let (messages, recorded) = match loaded.await {
                Ok(Ok(loaded)) => loaded,
                Ok(Err(why)) => return fail_in(&session_view, why.to_string(), cx),
                Err(failed) => return fail_in(&session_view, failed.to_string(), cx),
            };
            let turn = resume
                .find
                .as_deref()
                .and_then(|find| turn_holding(&messages, find));
            let _ = session_view.update(cx, |session_view, cx| {
                session_view.resume_saved(resume.id, &messages, &recorded, cx);
                if let Some(turn) = turn {
                    session_view.reveal_turn(turn);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Read what the empty session of `session_view` offers, off the window's thread:
    /// the workspace's saved sessions are listed there, after they have been
    /// read, so the last one's record is found.
    pub(super) fn gather_starters(
        &mut self,
        session_view: &Entity<SessionView>,
        path: PathBuf,
        cx: &mut Context<Self>,
    ) {
        let Some(env) = self.env.clone() else {
            return;
        };
        let memory = Arc::clone(&env.memory);
        let gathered = env.bridge.run(starters::gather(path, memory));
        let session_view = session_view.downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(starters) = gathered.await {
                let _ = session_view.update(cx, |session_view, cx| {
                    session_view.set_starters(starters, cx);
                });
            }
        })
        .detach();
    }

    /// Bring turn `find` of the session at `at` into view.
    fn reveal(&mut self, at: usize, find: &str, cx: &mut Context<Self>) {
        let Some(env) = self.env.clone() else {
            return;
        };
        let (Some(id), find) = (
            self.sessions.open[at].session_view.read(cx).current.clone(),
            find.to_string(),
        ) else {
            return;
        };
        let memory = Arc::clone(&env.memory);
        let loaded = env
            .bridge
            .run(async move { memory.load_transcript(&id).await.ok() });
        let session_view = self.sessions.open[at].session_view.downgrade();
        cx.spawn(async move |_, cx| {
            if let Ok(Some(messages)) = loaded.await {
                if let Some(turn) = turn_holding(&messages, &find) {
                    let _ = session_view.update(cx, |session_view, cx| {
                        session_view.reveal_turn(turn);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    /// Where the session in front could begin, for its setup row: every
    /// workspace of the sidebar, the one it is listed under, the branch it is
    /// on, whether it is in a worktree, and whether a worktree can be made
    /// (the folder is a repository, as far as the window has read it), and
    /// whether a move of it is on its way.
    #[must_use]
    pub(in crate::views) fn setup(&self) -> Setup {
        let slot = self.sessions.in_front();
        let group = slot.and_then(|slot| self.lists.groups.get(slot.group));
        Setup {
            folders: self
                .lists
                .groups
                .iter()
                .map(|group| Folder {
                    name: group.name.clone(),
                    extra: group.extra_words(),
                    path: group.path.clone(),
                    branch: group.branch.clone(),
                })
                .collect(),
            at: slot.map(|slot| slot.group),
            branch: self.front_branch(),
            tree: slot.is_some_and(|slot| slot.tree.is_some()),
            repo: group.is_some_and(|group| {
                group.branch.is_some() || self.git.states().contains_key(&group.path)
            }),
            pending: slot.is_some_and(|slot| self.moving(slot.key)),
        }
    }

    /// Switch project, from the strip's chip: the project menu of the welcome's
    /// setup row over the session in front, which is to have said nothing
    /// (the chip's menu disables the item otherwise). Another project is
    /// chosen from it, or one opened through the project dialog; both move
    /// the empty session.
    pub(in crate::views) fn switch_front_project(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(slot) = self.sessions.in_front() else {
            return;
        };
        if !self.still_empty(slot.key, cx) {
            return;
        }
        slot.session_view.clone().update(cx, |session_view, cx| {
            session_view.open_popover(crate::views::composer::TrayFact::Workspace, window, cx);
        });
    }

    /// Whether a move of the empty session `key` is on its way: a new session
    /// is starting to take its place.
    fn moving(&self, key: u64) -> bool {
        self.sessions.carries().any(|carry| carry.left == key)
    }

    /// A session in the folder `path`, plain: the empty one already there
    /// (outside a worktree, with nothing written in its composer, and not the
    /// one `carry` leaves) if there is one, else a fresh agent. With a
    /// `carry`, the session that comes takes it.
    pub(super) fn begin_session(
        &mut self,
        path: PathBuf,
        carry: Option<Carry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let group = self.lists.group_index(&path, self.env.as_ref());
        let left = carry.as_ref().map(|carry| carry.left);
        let empty = self.sessions.open.iter().position(|slot| {
            let session_view = slot.session_view.read(cx);
            slot.group == group
                && slot.tree.is_none()
                && Some(slot.key) != left
                && session_view.is_empty()
                && session_view.current.is_none()
                && session_view.draft(cx).is_empty()
        });
        if let Some(at) = empty {
            self.switch_to(at, window, cx);
            if let Some(carry) = carry {
                let session_view = self.sessions.open[at].session_view.clone();
                self.carry_over(&session_view, carry, window, cx);
            }
            return;
        }
        let key = self.lists.groups[group].key.clone();
        let marker = StartingAgent::New(key.clone(), self.sessions.closes_of(&key));
        self.start_carrying(path, marker, StartFolder::Folder, carry, window, cx);
    }

    /// A session in a worktree made for it, in the workspace at `path`; with
    /// a `carry`, the session that comes takes it.
    pub(super) fn begin_tree_session(
        &mut self,
        path: PathBuf,
        carry: Option<Carry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = directory::resolve(&path);
        let marker = StartingAgent::NewTree(key.clone(), self.sessions.closes_of(&key));
        self.start_carrying(path, marker, StartFolder::New, carry, window, cx);
    }

    /// Start the agent for `marker`, with what the session that comes is to
    /// take along. One already on its way is not started again, and the one
    /// that comes takes the first carry asked for.
    #[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
    fn start_carrying(
        &mut self,
        path: PathBuf,
        marker: StartingAgent,
        place: StartFolder,
        carry: Option<Carry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let (Some(carry), Some(_)) = (carry, &self.env) {
            self.sessions.carry(marker.clone(), carry);
            cx.notify();
        }
        self.start(StartWith::new_session(path, marker, place), window, cx);
    }

    /// The empty session `from`, set up by its welcome, goes to the workspace
    /// at `path` (in a worktree of it, when `tree`) with what is written in
    /// its composer when the new session is there. One move of a session is
    /// on its way at a time: while it is, another asked of the same session
    /// is ignored.
    pub fn move_empty(
        &mut self,
        from: &Entity<SessionView>,
        path: PathBuf,
        tree: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(left) = self
            .sessions
            .open
            .iter()
            .find(|slot| &slot.session_view == from)
        else {
            return;
        };
        if self.moving(left.key) {
            return;
        }
        let carry = Some(Carry { left: left.key });
        if tree {
            self.begin_tree_session(path, carry, window, cx);
        } else {
            self.begin_session(path, carry, window, cx);
        }
    }

    /// Whether the open session `key` is still the empty one it was: it has
    /// said nothing and nothing was saved from it.
    pub(super) fn still_empty(&self, key: u64, cx: &Context<Self>) -> bool {
        self.sessions.of_key(key).is_some_and(|at| {
            let behind = self.sessions.open[at].session_view.read(cx);
            crate::views::empty::applies(behind) && behind.current.is_none()
        })
    }

    /// The session in front, to keep in front when the empty session `carry`
    /// names has been used since the move was asked for (a message sent in it
    /// while the new one started): the person is working there.
    pub(super) fn front_to_keep(&self, carry: Option<&Carry>, cx: &Context<Self>) -> Option<u64> {
        let carry = carry?;
        let used = self.sessions.of_key(carry.left).is_some() && !self.still_empty(carry.left, cx);
        used.then(|| self.sessions.in_front().map(|slot| slot.key))
            .flatten()
    }

    /// Bring the open session `key` to the front again.
    pub(super) fn keep_front(&mut self, key: u64, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(at) = self.sessions.of_key(key) {
            self.switch_to(at, window, cx);
        }
    }

    /// The session `session_view` has come in place of the empty one `carry` names: it
    /// takes what that session's composer holds now (the text and what its
    /// chips stand for), and the empty one is closed. One that has been used
    /// since is left as it is, and nothing is taken from it: the new session
    /// stays empty beside it.
    pub(super) fn carry_over(
        &mut self,
        session_view: &Entity<SessionView>,
        carry: Carry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Carry { left } = carry;
        if !self.still_empty(left, cx) {
            return;
        }
        let Some(at) = self.sessions.of_key(left) else {
            return;
        };
        let (text, carried) = self.sessions.open[at].session_view.read(cx).drafted(cx);
        if !text.is_empty() {
            session_view.update(cx, |session_view, cx| {
                session_view.take_up(&text, carried, window, cx);
            });
        }
        self.drop_session(left, window, cx);
    }

    /// A session in the folder `path`, new: the one already there if it is
    /// empty (outside a worktree, with nothing written in its composer), else
    /// a fresh agent.
    pub fn new_session(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.begin_session(path, None, window, cx);
    }

    /// Add `path` to the sidebar and put a session in it in front.
    pub fn open_workspace(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let group = self.lists.group_index(&path, self.env.as_ref());
        self.refresh_groups(cx);
        let there = self
            .sessions
            .open
            .iter()
            .position(|slot| slot.group == group);
        match there {
            Some(at) => self.switch_to(at, window, cx),
            None => self.new_session(path, window, cx),
        }
        self.keep_soon(cx);
    }
}

/// The turn of a saved transcript that holds `find` (any case), as the
/// window shows its turns: the first whose message or answer does, or that
/// shows a `!cmd` run whose command or output does. A run saved into a
/// message is shown at the end of the turn before, as it was live; one saved
/// into the first message is a turn of its own above it.
fn turn_holding(messages: &[agent::model::Message], find: &str) -> Option<usize> {
    let find = find.to_lowercase();
    let holds = |text: &str| text.to_lowercase().contains(&find);
    let turns = crate::conversation::saved_words(messages);
    let led = usize::from(turns.first().is_some_and(|turn| !turn.runs.is_empty()));
    turns.iter().enumerate().find_map(|(at, turn)| {
        let shown = at + led;
        if turn
            .runs
            .iter()
            .any(|run| holds(&run.command) || holds(&run.output))
        {
            // Never 0 - 1: a first message's runs lead a turn of their own.
            Some(shown - 1)
        } else {
            (holds(&turn.said) || holds(&turn.answer)).then_some(shown)
        }
    })
}

/// An agent did not start: say why in the session in front, and let the
/// same be asked for again.
fn start_failed(
    this: &WeakEntity<Shell>,
    marker: &StartingAgent,
    why: String,
    cx: &mut gpui_kit::AsyncApp,
) {
    let _ = this.update(cx, |shell, cx| {
        shell.sessions.end_start(marker);
        shell.sessions.take_carry(marker);
        shell.say(&why, cx);
    });
}

fn fail_in(session_view: &WeakEntity<SessionView>, why: String, cx: &mut gpui_kit::AsyncApp) {
    let _ = session_view.update(cx, |session_view, cx| session_view.notice(why, cx));
}

#[cfg(test)]
mod tests {
    use agent::model::Message;

    use super::turn_holding;

    #[test]
    fn a_search_opens_at_the_first_turn_whose_words_or_answer_hold_it() {
        let messages = [
            Message::user("what does the bridge do?"),
            Message::assistant_text("It hands calls to the runtime."),
            Message::user("and the Events?"),
            Message::assistant_text("They come back over a channel."),
            Message::user("thanks"),
            Message::assistant_text("Anything else about the channel?"),
        ];
        assert_eq!(turn_holding(&messages, "bridge"), Some(0));
        assert_eq!(
            turn_holding(&messages, "EVENTS"),
            Some(1),
            "any case, in what you said"
        );
        assert_eq!(
            turn_holding(&messages, "channel"),
            Some(1),
            "the first of two"
        );
        assert_eq!(turn_holding(&messages, "nowhere"), None);
    }

    /// A `!cmd` saved into the first message is a step above it, a turn of
    /// its own in the window; one saved into a later message is shown at the
    /// end of the turn before. A hit in a run opens on the turn that shows
    /// it, never on the message that carried it.
    #[test]
    fn a_run_saved_into_the_first_message_moves_the_turn_a_search_opens_on() {
        use agent::model::{Part, Role};

        let run = |command: &str, output: &str| {
            let run = agent::shell::ShellRun {
                block: agent::shell::local_tool_block(
                    agent::turn::LOCAL_RUN,
                    serde_json::json!({ "value": command }),
                    agent::turn::ToolStatus::Done,
                    output,
                    None,
                ),
                during_turn: false,
                printed: false,
            };
            Part::Text {
                content: run.for_model(1_000).into(),
            }
        };
        let said = |words: &str| Part::Text {
            content: words.into(),
        };
        let messages = [
            Message::new(
                Role::User,
                vec![said("what is here?"), run("echo needle", "needle")],
            ),
            Message::assistant_text("A project."),
            Message::new(
                Role::User,
                vec![said("and the bridge?"), run("ls bridge", "haystack.rs")],
            ),
            Message::assistant_text("It hands calls over."),
        ];
        assert_eq!(turn_holding(&messages, "here"), Some(1));
        assert_eq!(turn_holding(&messages, "bridge"), Some(1), "its run first");
        assert_eq!(turn_holding(&messages, "calls over"), Some(2));
        assert_eq!(turn_holding(&messages, "needle"), Some(0));
        assert_eq!(turn_holding(&messages, "haystack"), Some(1));
        assert_eq!(turn_holding(&messages, "shell command"), None);
    }
}
