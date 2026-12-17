//! A session in a worktree of its own (`app.md` §7, §13): starting one,
//! opening a saved one, and what leaving one asks.
//!
//! The checkout, the branch and the words are `agent::worktree`'s (the
//! terminal's `lulu --worktree` is made by the same functions); what is the
//! window's is when they run (off its thread), the agent started in the
//! worktree's folder (`Fleet::start`, so its io, shell, branch and project
//! config are the worktree's), and the card. What leaving a worktree comes to
//! is `agent::worktree`'s one rule (the terminal's `/resume` delete follows it
//! too): another session in it keeps it; archiving or deleting a session whose
//! worktree has nothing uncommitted removes the worktree without a word (the
//! branch is kept, with every commit on it); with uncommitted files it asks
//! once on the Close ask's card: Keep the files / Remove. Closing a session
//! that saved something leaves the worktree alone; closing one that saved
//! nothing removes a clean worktree and its branch (`abandon_all`).

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::{Context, Window};

use super::closing::{Ask, Closing};
use super::Shell;
use crate::fleet::{Fleet, Started};

/// Why a session's agent did not start: its worktree could not be made, or
/// the agent could not be built.
#[derive(Debug, thiserror::Error)]
pub(super) enum LaunchError {
    /// The thread that made the worktree did not finish.
    #[error("{}", agent::present::worktree_failed(&.0.to_string()))]
    Worktree(tokio::task::JoinError),
    /// The SDK would not make the worktree, in its words.
    #[error(transparent)]
    Refused(agent::worktree::WorktreeRefusal),
    /// The agent did not start, in the fleet's words (its sentence alone,
    /// as `anyhow` writes it with `{}`).
    #[error(transparent)]
    Start(anyhow::Error),
}

/// Where an agent starts for a session of a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum StartFolder {
    /// The workspace's own folder.
    Folder,
    /// The worktree a saved session ran in. A worktree whose folder is gone
    /// is not started in: the agent runs in the workspace's folder and the
    /// session says so.
    Tree(PathBuf),
    /// A worktree made first, with a name of its own.
    New,
}

/// Start an agent for a session of `workspace` in the folder `place` names,
/// making the worktree first when it is new. The agent comes back with the
/// notice to give its session, if any. Runs on the bridge's runtime, off the
/// window's thread.
pub(super) async fn launch(
    fleet: Fleet,
    workspace: PathBuf,
    place: StartFolder,
) -> Result<(Started, Option<String>), LaunchError> {
    let (folder, note, made) = match place {
        StartFolder::Folder => (workspace, None, None),
        StartFolder::Tree(folder) => {
            if tokio::fs::metadata(&folder)
                .await
                .is_ok_and(|found| found.is_dir())
            {
                (folder, None, None)
            } else {
                let note = agent::present::worktree_gone(&folder.to_string_lossy());
                (workspace, Some(note), None)
            }
        }
        StartFolder::New => {
            let wanted = workspace.clone();
            let made = tokio::task::spawn_blocking(move || {
                agent::worktree::add(&wanted, &agent::worktree::fresh_name())
            })
            .await
            .map_err(LaunchError::Worktree)?
            .map_err(LaunchError::Refused)?;
            (made.folder.clone(), None, Some((workspace, made)))
        }
    };
    match fleet.start(folder).await {
        Ok(started) => Ok((started, note)),
        Err(error) => {
            // The worktree was made for a session that did not start: nobody is in
            // it, so it goes again with its branch, which has nothing on it.
            if let Some((workspace, made)) = made {
                let name = made.name;
                let _ = tokio::task::spawn_blocking(move || {
                    agent::worktree::abandon(&workspace, &name, false)
                })
                .await;
            }
            Err(LaunchError::Start(error))
        }
    }
}

/// How a session leaves for good.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Departure {
    Archive,
    Delete,
}

/// A worktree to remove as its session leaves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Removal {
    pub workspace: PathBuf,
    pub name: String,
    /// Remove it with its uncommitted files: the person said so.
    pub force: bool,
    /// The person was asked, so the removal is said; a silent one is not.
    pub asked: bool,
}

/// A worktree left by a session that closed with nothing saved, until its
/// agent is stopped and [`abandon_all`] settles it: a part of the open
/// sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Abandoned {
    pub workspace: PathBuf,
    pub name: String,
}

/// A session leaving, waiting for your word about its worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PendingLeave {
    pub id: String,
    pub how: Departure,
    pub workspace: PathBuf,
    pub name: String,
}

/// Remove a worktree as `removal` says; the words to say when something is to
/// be said (`agent::worktree::LeaveOutcome::words`).
pub(super) async fn discard(removal: Removal) -> Option<String> {
    let Removal {
        workspace,
        name,
        force,
        asked,
    } = removal;
    let done = tokio::task::spawn_blocking(move || {
        agent::worktree::discard(&workspace, &name, force, asked)
    })
    .await;
    match done {
        Ok(outcome) => outcome.words(),
        Err(failed) => Some(agent::present::worktree_failed(&failed.to_string())),
    }
}

/// A plan that could not be made.
fn failed(why: &str) -> agent::worktree::Plan {
    agent::worktree::Plan::Failed(agent::worktree::WorktreeRefusal::Failed(why.to_string()))
}

/// Whether the worktree is one `open` sessions work in, or a saved session
/// that is not archived does (`agent::worktree::used_elsewhere`).
async fn in_use(
    memory: &dyn agent::capabilities_core::SessionMemory,
    open: &[(PathBuf, String)],
    workspace: &std::path::Path,
    name: &str,
    except: &[String],
) -> bool {
    open.iter()
        .any(|(owner, found)| found == name && owner == workspace)
        || agent::worktree::used_elsewhere(memory, workspace, name, except).await
}

/// Leave each of `trees` as a batch does (Archive all done): a clean worktree
/// is removed, one with files not committed is kept, and so is one that
/// `open` sessions or other saved sessions work in; the line says how many
/// were kept and why, or the first thing that failed.
pub(super) async fn leave_all(
    memory: Arc<dyn agent::capabilities_core::SessionMemory>,
    trees: Vec<(PathBuf, String)>,
    open: Vec<(PathBuf, String)>,
) -> Option<String> {
    let mut outcomes = Vec::new();
    for (workspace, name) in trees {
        let used = in_use(memory.as_ref(), &open, &workspace, &name, &[]).await;
        let done = tokio::task::spawn_blocking(move || {
            agent::worktree::leave(&workspace, &name, used, agent::worktree::LeaveAnswer::Keep)
        })
        .await;
        if let Ok(outcome) = done {
            outcomes.push(outcome);
        }
    }
    agent::worktree::summary(&outcomes)
}

/// Sessions that saved nothing were closed in these worktrees: a clean one
/// goes with its branch, one the person touched by hand is kept and counted,
/// one another session works in stays (`agent::worktree::abandon`).
pub(super) async fn abandon_all(
    memory: Arc<dyn agent::capabilities_core::SessionMemory>,
    trees: Vec<Abandoned>,
    open: Vec<(PathBuf, String)>,
) -> Option<String> {
    let mut outcomes = Vec::new();
    for Abandoned { workspace, name } in trees {
        let used = in_use(memory.as_ref(), &open, &workspace, &name, &[]).await;
        let done =
            tokio::task::spawn_blocking(move || agent::worktree::abandon(&workspace, &name, used))
                .await;
        if let Ok(outcome) = done {
            // A worktree another session works in staying is nothing to say.
            if !matches!(outcome, agent::worktree::LeaveOutcome::InUse) {
                outcomes.push(outcome);
            }
        }
    }
    agent::worktree::summary(&outcomes)
}

impl Shell {
    /// The workspace and the name of the worktree the session `id` is in, when
    /// it is in one: from its open session, else its saved row.
    pub(super) fn worktree_of(&self, id: &str, cx: &gpui_kit::App) -> Option<(PathBuf, String)> {
        let open = self
            .sessions
            .open
            .iter()
            .find(|slot| slot.session_view.read(cx).current.as_deref() == Some(id))
            .and_then(|slot| slot.tree.as_ref());
        let saved = || {
            self.lists
                .groups
                .iter()
                .flat_map(|group| group.saved.iter().chain(&group.archived))
                .find(|row| row.id == id)
                .and_then(|row| row.tree.as_ref())
        };
        let tree = open.or_else(saved)?;
        agent::worktree::of_cwd(&tree.folder)
    }

    /// New session in a worktree (`⌥⌘N`, the workspace's menu, the palette):
    /// the worktree is made off the window's thread and the session starts
    /// there, listed under the workspace at `path`. Never the empty session
    /// that is there already: it has no worktree.
    pub fn new_worktree_session(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_tree_session(path, None, window, cx);
    }

    /// `⌥⌘N`: in the workspace of the session in front, else the first.
    pub(super) fn new_worktree_session_here(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.new_session_folder(cx) {
            Some(path) => self.new_worktree_session(path, window, cx),
            None => self.choose_workspace(window, cx),
        }
    }

    /// The app is quitting: a session that saved nothing leaves its worktree
    /// nobody's, as a close does (`abandon_all`). Done here, blocking, since
    /// nothing runs after quitting; a saved session that is not in the lists
    /// read (the sidebar reads the newest fifty) is not looked for, and a
    /// worktree is only ever removed clean.
    pub(super) fn abandon_empty_trees(&self, cx: &gpui_kit::App) {
        for (at, slot) in self.sessions.open.iter().enumerate() {
            let Some((workspace, name)) = slot
                .tree
                .as_ref()
                .filter(|_| slot.session_view.read(cx).current.is_none())
                .and_then(|tree| agent::worktree::of_cwd(&tree.folder))
            else {
                continue;
            };
            let listed = self
                .lists
                .groups
                .iter()
                .flat_map(|group| group.saved.iter())
                .filter_map(|row| agent::worktree::of_cwd(&row.tree.as_ref()?.folder))
                .any(|found| found == (workspace.clone(), name.clone()));
            let used = listed
                || self
                    .sessions
                    .trees(Some(at))
                    .contains(&(workspace.clone(), name.clone()));
            let _ = agent::worktree::abandon(&workspace, &name, used);
        }
    }

    /// The session `id` is about to be archived or deleted: its worktree, if
    /// it has one, is looked at off the window's thread (`agent::worktree::
    /// plan`: another session in it keeps it, a clean one goes, one with files
    /// not committed asks), and the session goes on to leave with the worktree
    /// removed, kept, or after you say which.
    pub(super) fn decide_tree(
        &mut self,
        id: &str,
        how: Departure,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some((workspace, name)), Some(env)) = (self.worktree_of(id, cx), self.env.clone())
        else {
            self.leave_by(how, id, None, window, cx);
            return;
        };
        // The worktree is the unit: the sessions open in it other than this
        // one, and the saved ones other than this one.
        let open = self.sessions.trees(self.sessions.of_id(id, cx));
        let (memory, wanted, called, leaving) = (
            Arc::clone(&env.memory),
            workspace.clone(),
            name.clone(),
            vec![id.to_string()],
        );
        let read = env.bridge.run(async move {
            let used = in_use(memory.as_ref(), &open, &wanted, &called, &leaving).await;
            tokio::task::spawn_blocking(move || agent::worktree::plan(&wanted, &called, used)).await
        });
        let pending = PendingLeave {
            id: id.to_string(),
            how,
            workspace,
            name,
        };
        cx.spawn_in(window, async move |this, cx| {
            let planned = match read.await {
                Ok(Ok(planned)) => planned,
                Ok(Err(why)) => failed(&why.to_string()),
                Err(why) => failed(&why.to_string()),
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                shell.tree_decided(pending, planned, window, cx);
            });
        })
        .detach();
    }

    /// What `agent::worktree::plan` said about the worktree of the session
    /// `pending.id`.
    fn tree_decided(
        &mut self,
        pending: PendingLeave,
        planned: agent::worktree::Plan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use agent::worktree::{LeaveOutcome, Plan};
        let silent = |pending: PendingLeave| Removal {
            workspace: pending.workspace,
            name: pending.name,
            force: false,
            asked: false,
        };
        match planned {
            // Clean, or gone (removing it prunes git's record): without a word.
            Plan::Remove | Plan::Gone => {
                let (how, id) = (pending.how, pending.id.clone());
                self.leave_by(how, &id, Some(silent(pending)), window, cx);
            }
            Plan::Ask(changes) => {
                let title = self
                    .lists
                    .title_of_saved(&pending.id)
                    .unwrap_or_else(|| pending.id.clone());
                let ask = Ask {
                    what: Closing::Tree(pending),
                    title: format!("Remove the worktree of “{title}”?"),
                    body: agent::present::worktree_uncommitted(&changes),
                    yes: "Remove",
                    no: "Keep the files",
                };
                self.closing.put_up(ask, window, cx);
            }
            // Another session works in it: it stays, whatever it holds, and
            // that is said; the session leaves.
            Plan::InUse => {
                if let Some(words) = LeaveOutcome::InUse.words() {
                    self.say(&words, cx);
                }
                self.leave_by(pending.how, &pending.id, None, window, cx);
            }
            // Not a worktree git can read: the session goes, the folder stays.
            Plan::Failed(refusal) => {
                self.say(&refusal.words(), cx);
                self.leave_by(pending.how, &pending.id, None, window, cx);
            }
        }
    }

    /// Your word on the worktree that asked: `Remove` takes it with its
    /// uncommitted files, `Keep the files` leaves the folder; the session
    /// leaves either way.
    pub(super) fn answer_tree(
        &mut self,
        pending: PendingLeave,
        remove: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let removal = remove.then_some(Removal {
            workspace: pending.workspace,
            name: pending.name,
            force: true,
            asked: true,
        });
        self.leave_by(pending.how, &pending.id, removal, window, cx);
    }

    /// The session `id` leaves as `how` says, its worktree removed as
    /// `removal` says.
    fn leave_by(
        &mut self,
        how: Departure,
        id: &str,
        removal: Option<Removal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match how {
            Departure::Archive => self.archive_checked(id, removal, window, cx),
            Departure::Delete => self.delete_run(id, removal, window, cx),
        }
    }
}
