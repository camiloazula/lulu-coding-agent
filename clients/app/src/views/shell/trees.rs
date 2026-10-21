//! A session in a worktree of its own (`app.md` §7, §13): starting one,
//! opening a saved one, and what leaving one asks.
//!
//! The checkout, the branch and the words are `agent::worktree`'s (the
//! terminal's `lulu --worktree` is made by the same functions); what is the
//! window's is when they run (off its thread), the agent started in the
//! worktree's folder (`Fleet::start`, so its io, shell, branch and project
//! config are the worktree's), and the card. Archiving or deleting a session
//! whose worktree has nothing uncommitted removes the worktree without a word
//! (the branch is kept, with every commit on it); with uncommitted files it
//! asks once on the Close ask's card: Keep the files / Remove. Closing a
//! session leaves the worktree alone.

use std::path::PathBuf;

use gpui_kit::{Context, Window};

use super::closing::{Ask, Closing};
use super::{Shell, Starting};
use crate::fleet::{Fleet, Started};

/// Where an agent starts for a session of a workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Place {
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
    place: Place,
) -> Result<(Started, Option<String>), String> {
    let (folder, note, made) = match place {
        Place::Folder => (workspace, None, None),
        Place::Tree(folder) => {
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
        Place::New => {
            let wanted = workspace.clone();
            let made = tokio::task::spawn_blocking(move || {
                agent::worktree::add(&wanted, &agent::worktree::fresh_name())
            })
            .await
            .map_err(|failed| agent::present::worktree_failed(&failed.to_string()))?
            .map_err(|refusal| refusal.words())?;
            (made.folder.clone(), None, Some((workspace, made)))
        }
    };
    match fleet.start(folder).await {
        Ok(started) => Ok((started, note)),
        Err(error) => {
            // The worktree was made for a session that did not start: it goes
            // again (it has nothing in it), its branch with nothing on it too.
            if let Some((workspace, made)) = made {
                let name = made.name;
                let _ = tokio::task::spawn_blocking(move || {
                    agent::worktree::remove(&workspace, &name, true)
                })
                .await;
            }
            Err(error.to_string())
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

/// A session leaving, waiting for your word about its worktree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Pending {
    pub id: String,
    pub how: Departure,
    pub workspace: PathBuf,
    pub name: String,
}

/// Remove a worktree; the words to say when something is to be said: that it
/// was removed when the person was asked, or why it was not.
pub(super) async fn remove(removal: Removal) -> Option<String> {
    let Removal {
        workspace,
        name,
        force,
        asked,
    } = removal;
    let done = tokio::task::spawn_blocking(move || {
        let branch = agent::worktree::current_branch(&workspace, &name);
        agent::worktree::remove(&workspace, &name, force).map(|()| branch)
    })
    .await;
    match done {
        Ok(Ok(branch)) => asked.then(|| agent::present::worktree_removed(branch.as_deref())),
        Ok(Err(refusal)) => Some(refusal.words()),
        Err(failed) => Some(agent::present::worktree_failed(&failed.to_string())),
    }
}

/// Remove the worktrees of `trees` that have nothing uncommitted and keep the
/// others (a batch is not asked about each); the first thing that went wrong
/// is what is said.
pub(super) async fn remove_clean(trees: Vec<(PathBuf, String)>) -> Option<String> {
    let mut trouble = None;
    for (workspace, name) in trees {
        let clean = {
            let (workspace, name) = (workspace.clone(), name.clone());
            tokio::task::spawn_blocking(move || agent::worktree::leaving(&workspace, &name)).await
        };
        if matches!(clean, Ok(Ok(agent::worktree::Leaving::Clean))) {
            let said = remove(Removal {
                workspace,
                name,
                force: false,
                asked: false,
            })
            .await;
            trouble = trouble.or(said);
        }
    }
    trouble
}

impl Shell {
    /// The workspace and the name of the worktree the session `id` is in, when
    /// it is in one: from its open session, else its saved row.
    fn worktree_of(&self, id: &str, cx: &gpui_kit::App) -> Option<(PathBuf, String)> {
        let open = self
            .open
            .iter()
            .find(|slot| slot.ws.read(cx).current.as_deref() == Some(id))
            .and_then(|slot| slot.tree.as_ref());
        let saved = || {
            self.groups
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
        let key = crate::directory::resolve(&path);
        let marker = Starting::NewTree(key.clone(), self.closes_of(&key));
        self.start(path, marker, None, Place::New, window, cx);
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

    /// The session `id` is about to be archived or deleted: its worktree, if
    /// it has one, is looked at off the window's thread, and the session goes
    /// on to leave with the worktree removed, kept, or after you say which.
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
        let (wanted, called) = (workspace.clone(), name.clone());
        let read = env.bridge.run(async move {
            tokio::task::spawn_blocking(move || agent::worktree::leaving(&wanted, &called)).await
        });
        let id = id.to_string();
        cx.spawn_in(window, async move |this, cx| {
            let failed = |why: String| Err(agent::worktree::Refusal::Failed(why));
            let verdict = match read.await {
                Ok(Ok(verdict)) => verdict,
                Ok(Err(why)) => failed(why.to_string()),
                Err(why) => failed(why.to_string()),
            };
            let _ = this.update_in(cx, |shell, window, cx| {
                let pending = Pending {
                    id,
                    how,
                    workspace,
                    name,
                };
                shell.tree_decided(pending, verdict, window, cx);
            });
        })
        .detach();
    }

    /// What `git` said about the worktree of the session `id`.
    fn tree_decided(
        &mut self,
        pending: Pending,
        verdict: Result<agent::worktree::Leaving, agent::worktree::Refusal>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use agent::worktree::Leaving;
        match verdict {
            Ok(Leaving::Gone) => self.leave_by(pending.how, &pending.id, None, window, cx),
            Ok(Leaving::Clean) => {
                let removal = Removal {
                    workspace: pending.workspace,
                    name: pending.name,
                    force: false,
                    asked: false,
                };
                self.leave_by(pending.how, &pending.id, Some(removal), window, cx);
            }
            Ok(Leaving::Uncommitted(changes)) => {
                let title = self
                    .title_of_saved(&pending.id)
                    .unwrap_or_else(|| pending.id.clone());
                let ask = Ask {
                    what: Closing::Tree(pending),
                    title: format!("Remove the worktree of “{title}”?"),
                    body: agent::present::worktree_uncommitted(&changes),
                    yes: "Remove",
                    no: "Keep the files",
                };
                self.put_up(ask, window, cx);
            }
            // Not a worktree git can read: the session goes, the folder stays.
            Err(refusal) => {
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
        pending: Pending,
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
