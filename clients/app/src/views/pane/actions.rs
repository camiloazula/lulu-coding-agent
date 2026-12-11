//! What the Changes tab asks of the agent: the io capability's record of the
//! session's writes (read once, `AgentOp::WorkingSet`, then kept by the
//! changes the agent tells, `AgentOp::WatchChanges`; `FileSides` for a
//! file's diff), a revert of one
//! file (`RevertChange`: a write of the session's, gated and recorded) and a
//! commit (`RunShell`: the shell backend, gated as a `bash` call). A revert
//! and a commit are steps of the transcript: the window adds them to the
//! conversation as they start and as they end, the way the TUI adds your own
//! `!cmd`.

use agent::capabilities_core::{ChangeEvent, ChangeKind, ChangedFile, FileSides};
use agent::{AgentOp, RevertError, ShellError};
use gpui_kit::component::input::TextareaState;
use gpui_kit::{AppContext as _, Context, Window};

use super::commit::Commit;
use super::{Asking, Compared, Tab};
use crate::review::{self, ChangeRow};
use crate::views::transcript::open_in_editor;
use crate::views::Workspace;

/// A revert or a commit asked during a model turn, held until it ends: the
/// step the window adds when one starts would join the turn it is added in
/// and be settled as failed by that turn's end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Queued {
    what: Held,
    /// The messages queued before it was confirmed that still go first: it
    /// runs ahead of the ones written after it, so a follow-up turn never runs
    /// on a file the person asked to have put back.
    ahead: usize,
}

impl Queued {
    /// Whether it is a revert (else a commit).
    pub(super) fn is_revert(&self) -> bool {
        matches!(self.what, Held::Revert { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Held {
    /// Put each file back, one after the other, as the question the person
    /// confirmed said (its `kind`): one file, or every file of the list.
    Revert { files: Vec<(String, ChangeKind)> },
    /// Commit the files with `message`; each is held as the person reviewed
    /// it, and the commit does not run if one changed since.
    Commit {
        message: String,
        files: Vec<Reviewed>,
    },
}

/// A file of a held commit, as the Changes tab showed it when the commit was
/// asked: the record's counts, which any later write of the session moves.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Reviewed {
    path: String,
    added: usize,
    removed: usize,
    writes: u32,
}

impl Reviewed {
    fn of(row: &ChangeRow) -> Self {
        Self {
            path: row.path.clone(),
            added: row.added,
            removed: row.removed,
            writes: row.writes,
        }
    }

    /// Whether the record still says what the person reviewed of this file.
    fn holds(&self, files: &[ChangedFile]) -> bool {
        files.iter().any(|file| {
            file.path == self.path
                && file.added == self.added
                && file.removed == self.removed
                && file.writes == self.writes
        })
    }
}

impl Workspace {
    /// Follow the session's record, once for each session the window shows:
    /// ask to hear of every change to it, then read it, so the list is whole
    /// and nothing that happens after is missed (the agent takes the two in
    /// order). From then on the list moves by what the agent tells
    /// ([`Self::apply_change`]), never by asking again. Called wherever the
    /// window learns which session it is (the first reply, a resumed
    /// session), because a session boundary ends the watch.
    pub(in crate::views) fn follow_changes(&mut self, cx: &mut Context<Self>) {
        let (true, Some(session_id)) = (self.link.is_some(), self.current.clone()) else {
            return;
        };
        if self.pane.followed.as_ref() == Some(&session_id) {
            return;
        }
        self.pane.followed = Some(session_id);
        self.ask_changes(true, cx);
    }

    /// Read the io capability's record of what this session's tools changed,
    /// from the files as they are now: a cold read. The Changes tab does it
    /// when it opens (a file may have changed under the editor since), and
    /// `follow_changes` once to start.
    pub(in crate::views) fn read_changes(&mut self, cx: &mut Context<Self>) {
        self.ask_changes(false, cx);
    }

    /// [`Self::read_changes`], after asking to hear of the changes when
    /// `watch`: one task sends the two, so the agent takes them in that order
    /// and nothing is missed between. The changes heard until the answer
    /// arrives are told again over it.
    fn ask_changes(&mut self, watch: bool, cx: &mut Context<Self>) {
        let (Some(link), Some(session_id)) = (&self.link, self.current.clone()) else {
            return;
        };
        let op_tx = link.op_tx.clone();
        self.pane.reads += 1;
        let asked = link.bridge.run(async move {
            if watch {
                let watching = session_id.clone();
                op_tx
                    .send(AgentOp::WatchChanges {
                        session_id: watching,
                    })
                    .await
                    .ok()?;
            }
            let (reply, answer) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::WorkingSet { session_id, reply })
                .await
                .ok()?;
            answer.await.ok()
        });
        cx.spawn(async move |this, cx| {
            let files = asked.await.ok().flatten();
            let _ = this.update(cx, |ws, cx| ws.read_ended(files, cx));
        })
        .detach();
    }

    /// A cold read answered (`None`: it could not): show it, then the changes
    /// heard while it was taken, which it may predate.
    fn read_ended(&mut self, files: Option<Vec<ChangedFile>>, cx: &mut Context<Self>) {
        self.pane.reads = self.pane.reads.saturating_sub(1);
        let heard = if self.pane.reads == 0 {
            std::mem::take(&mut self.pane.heard)
        } else {
            self.pane.heard.clone()
        };
        let Some(files) = files else {
            return;
        };
        self.set_changes(files, cx);
        for change in &heard {
            self.update_rows(change);
        }
        if !heard.is_empty() {
            self.rows_moved(None, cx);
        }
    }

    /// Show `files` as the session's changes: the tab's rows, and the count
    /// the last turn's footer says. Also for a scripted window.
    pub fn set_changes(&mut self, files: Vec<ChangedFile>, cx: &mut Context<Self>) {
        self.pane.rows = files.iter().map(ChangeRow::of).collect();
        self.rows_moved(None, cx);
    }

    /// One change the agent told (`AgentEvent::WorkingSetChanged`): the row
    /// of the file is made, replaced or dropped, and its diff is read again
    /// if it is open and on show. Also for a scripted window.
    pub fn apply_change(&mut self, change: &ChangeEvent, cx: &mut Context<Self>) {
        if self.pane.reads > 0 {
            self.pane.heard.push(change.clone());
        }
        self.update_rows(change);
        self.rows_moved(Some(&change.path), cx);
    }

    /// Make, replace or drop the row `change` is about, in the record's order
    /// (by path, a folder's files together).
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn update_rows(&mut self, change: &ChangeEvent) {
        self.pane.rows.retain(|row| row.path != change.path);
        if let Some(file) = &change.file {
            self.pane.rows.push(ChangeRow::of(file));
            self.pane
                .rows
                .sort_by(|a, b| std::path::Path::new(&a.path).cmp(std::path::Path::new(&b.path)));
        }
    }

    /// The rows moved (`moved`: one file; `None`: any of them): the footer's
    /// count, the chosen file (the first, opened, when it left the list), and
    /// the diffs: an open one that moved is read again while the tab shows
    /// it; one not on show is dropped, to be read when the tab opens.
    fn rows_moved(&mut self, moved: Option<&str>, cx: &mut Context<Self>) {
        self.files_changed = self.pane.rows.len();
        self.transcript.touch();
        self.trace.touch();
        let listed: std::collections::HashSet<String> =
            self.pane.rows.iter().map(|row| row.path.clone()).collect();
        self.pane.diffs.retain(|path, _| listed.contains(path));
        self.pane.expanded.retain(|path| listed.contains(path));
        if self
            .pane
            .menu
            .as_ref()
            .is_some_and(|(path, _)| !listed.contains(path))
        {
            self.pane.menu = None;
        }
        let kept = self
            .pane
            .chosen
            .as_ref()
            .is_some_and(|path| listed.contains(path));
        let mut stale: Vec<String> = match moved {
            Some(path) => vec![path.to_string()],
            None => self.pane.expanded.iter().cloned().collect(),
        };
        if !kept {
            self.pane.chosen = self.pane.rows.first().map(|row| row.path.clone());
            // The first file opens, so the tab never shows a list of shut rows
            // the first time.
            if let Some(path) = self.pane.chosen.clone() {
                if self.pane.expanded.is_empty() {
                    self.pane.expanded.insert(path.clone());
                    stale.push(path);
                }
            }
        }
        let on_show = self.changes_on_show();
        for path in stale {
            if on_show && self.pane.expanded.contains(&path) {
                self.read_sides(path, cx);
            } else {
                self.pane.diffs.remove(&path);
            }
        }
        cx.notify();
    }

    /// The last turn ran a `bash` call, which can change a file the record
    /// did not hear of.
    pub(in crate::views) fn last_turn_ran_bash(&self) -> bool {
        self.conversation.turns().last().is_some_and(|turn| {
            turn.blocks.iter().any(
                |block| matches!(block, agent::turn::Block::ToolCall { name, .. } if name == "bash"),
            )
        })
    }

    /// The Changes tab is what the pane shows.
    fn changes_on_show(&self) -> bool {
        self.pane.open && self.pane.tab == Tab::Changes
    }

    /// The rows of the Changes tab.
    #[must_use]
    pub fn change_rows(&self) -> &[ChangeRow] {
        &self.pane.rows
    }

    /// The file the keys and the `…` menu act on.
    #[must_use]
    pub fn chosen_file(&self) -> Option<&str> {
        self.pane.chosen.as_deref()
    }

    /// Whether the diff of `path` is open under its row.
    #[must_use]
    pub fn file_expanded(&self, path: &str) -> bool {
        self.pane.expanded.contains(path)
    }

    /// Ask for the base of `path` and what it is now.
    fn read_sides(&mut self, path: String, cx: &mut Context<Self>) {
        let (Some(link), Some(session_id)) = (&self.link, self.current.clone()) else {
            return;
        };
        let op_tx = link.op_tx.clone();
        let asked = link.bridge.run(async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::FileSides {
                    session_id,
                    path,
                    reply,
                })
                .await
                .ok()?;
            answer.await.ok()
        });
        cx.spawn(async move |this, cx| {
            if let Ok(Some(Ok(sides))) = asked.await {
                let _ = this.update(cx, |ws, cx| ws.set_sides(&sides, cx));
            }
        })
        .detach();
    }

    /// Keep `sides` as its file's diff, if the file is open or a revert asks
    /// about it; also for a scripted window.
    pub fn set_sides(&mut self, sides: &FileSides, cx: &mut Context<Self>) {
        let path = sides.path.as_str();
        let asked = match &self.pane.asking {
            Some(Asking::File(asked)) => asked == path,
            Some(Asking::All) => true,
            None => false,
        };
        if !self.pane.expanded.contains(path) && !asked {
            return;
        }
        self.pane.diffs.insert(
            sides.path.clone(),
            Compared {
                outside: sides.outside,
                change: review::change_of(sides),
                drawn: std::cell::RefCell::new(None),
            },
        );
        cx.notify();
    }

    /// Choose `path` for the keys and open its diff.
    pub fn choose_file(&mut self, path: &str, cx: &mut Context<Self>) {
        self.pane.chosen = Some(path.to_string());
        if self.pane.expanded.insert(path.to_string()) {
            self.read_sides(path.to_string(), cx);
        }
        cx.notify();
    }

    /// A click on a file's row: choose it, and open its diff or shut it.
    pub(super) fn toggle_file(&mut self, path: &str, cx: &mut Context<Self>) {
        self.pane.chosen = Some(path.to_string());
        if self.pane.expanded.remove(path) {
            self.pane.diffs.remove(path);
        } else {
            self.pane.expanded.insert(path.to_string());
            self.read_sides(path.to_string(), cx);
        }
        cx.notify();
    }

    /// `↑` `↓`: the previous or the next file, for the keys and the menu.
    pub(super) fn move_file(&mut self, next: bool, cx: &mut Context<Self>) {
        let rows = &self.pane.rows;
        let Some(at) = self
            .pane
            .chosen
            .as_ref()
            .and_then(|path| rows.iter().position(|row| &row.path == path))
        else {
            return;
        };
        let to = if next {
            (at + 1).min(rows.len() - 1)
        } else {
            at.saturating_sub(1)
        };
        self.pane.chosen = Some(rows[to].path.clone());
        cx.notify();
    }

    /// Open the chosen file in the editor.
    pub(super) fn open_chosen(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = &self.pane.chosen {
            open_in_editor(&self.workspace, path, cx);
        }
    }

    /// Open the `…` menu of `path`, its top right corner at `at` (window
    /// coordinates; the `…` button's corner, or the window's when a script
    /// asks). The file becomes the chosen one.
    pub fn open_file_menu(
        &mut self,
        path: &str,
        at: Option<gpui_kit::Point<gpui_kit::Pixels>>,
        cx: &mut Context<Self>,
    ) {
        self.pane.chosen = Some(path.to_string());
        let at = at.unwrap_or_else(|| gpui_kit::point(gpui_kit::px(400.), gpui_kit::px(200.)));
        self.pane.menu = Some((path.to_string(), at));
        cx.notify();
    }

    /// Shut the `…` menu.
    pub(super) fn close_file_menu(&mut self, cx: &mut Context<Self>) {
        if self.pane.menu.take().is_some() {
            cx.notify();
        }
    }

    /// Copy the path of the chosen file.
    pub(super) fn copy_chosen_path(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.pane.chosen.clone() {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(path));
            self.notice("Copied the path".to_string(), cx);
        }
    }

    /// A revert or a commit cannot be asked now: another of the pane's is with
    /// the agent, or waits for the turn to end. While a model turn runs, one
    /// can be asked: it is held until the turn ends ([`Queued`]).
    pub(in crate::views) fn pane_run_blocked(&self) -> bool {
        self.pane.busy || self.pane.queued.is_some()
    }

    /// What the pane's held revert or commit is, in words, if one is held for
    /// the turn: `Revert src/a.rs`, `Commit 2 files`.
    #[must_use]
    pub fn queued_run(&self) -> Option<String> {
        self.pane.queued.as_ref().map(|queued| match &queued.what {
            Held::Revert { files } => match &files[..] {
                [(path, _)] => format!("Revert {path}"),
                _ => format!("Revert {} files", files.len()),
            },
            Held::Commit { files, .. } => format!(
                "Commit {} file{}",
                files.len(),
                if files.len() == 1 { "" } else { "s" }
            ),
        })
    }

    /// A model turn is running, or a question of it waits: a revert or a
    /// commit asked now is held.
    fn turn_in_the_way(&self) -> bool {
        self.conversation.running() || self.conversation.waiting.is_some()
    }

    /// Why a revert or a commit cannot be asked, in words.
    fn pane_run_notice(&self) -> &'static str {
        if self.pane.queued.is_some() {
            "A revert or a commit is already queued for the end of the turn"
        } else {
            "A revert or a commit is still running"
        }
    }

    /// Hold `what` for the end of the turn: it goes ahead of the messages
    /// queued after this moment.
    fn hold(&mut self, what: Held, cx: &mut Context<Self>) {
        let words = match &what {
            Held::Revert { .. } => "Revert queued: it runs when the turn ends",
            Held::Commit { .. } => "Commit queued: it runs when the turn ends",
        };
        self.pane.queued = Some(Queued {
            what,
            ahead: self.composer.queued().len(),
        });
        self.notice(words.to_string(), cx);
    }

    /// Forget the held revert or commit: the conversation was cleared, or the
    /// window is going. Nothing was touched on disk.
    pub(in crate::views) fn drop_queued_run(&mut self) {
        self.pane.queued = None;
        self.pane.quit_asked = false;
    }

    /// Quit the app. A held revert or commit would be lost with it: the first
    /// quit says so and holds, the second quits.
    pub(in crate::views) fn quit(&mut self, cx: &mut Context<Self>) {
        if self.pane.queued.is_some() && !self.pane.quit_asked {
            self.pane.quit_asked = true;
            self.notice(
                "A revert or a commit is queued for the end of the turn and quitting drops it: quit again to quit"
                    .to_string(),
                cx,
            );
            return;
        }
        cx.quit();
    }

    /// The turn ended or the pane's own run did: what goes next. The held
    /// revert or commit runs ahead of the messages written after it, the
    /// messages queued before it go first, one turn each; nothing starts while
    /// a turn runs or the pane's own run is with the agent (its step would
    /// join the turn).
    pub(in crate::views) fn send_next(&mut self, cx: &mut Context<Self>) {
        if self.turn_in_the_way() || self.pane.busy {
            return;
        }
        let waiting = self.composer.queued().len();
        if let Some(queued) = self.pane.queued.as_mut() {
            // A message taken back or removed leaves fewer ahead than counted.
            queued.ahead = queued.ahead.min(waiting);
            if queued.ahead == 0 {
                self.run_queued(cx);
                return;
            }
            queued.ahead -= 1;
        }
        self.send_next_queued(cx);
    }

    /// Start the held revert or commit, as a step after the turn's own.
    fn run_queued(&mut self, cx: &mut Context<Self>) {
        match self.pane.queued.take().map(|queued| queued.what) {
            Some(Held::Revert { files }) => self.start_revert(files, cx),
            Some(Held::Commit { message, files }) => self.verify_commit(message, files, cx),
            None => {}
        }
    }

    /// A held commit commits what the person reviewed: the record is read
    /// again first, and a file the session wrote since drops the commit, which
    /// says so, rather than committing what nobody saw.
    fn verify_commit(&mut self, message: String, files: Vec<Reviewed>, cx: &mut Context<Self>) {
        let (Some(link), Some(session_id)) = (self.link.clone(), self.current.clone()) else {
            self.notice(
                "Commit dropped: there is no agent to run it".to_string(),
                cx,
            );
            return;
        };
        self.pane.busy = true;
        let op_tx = link.op_tx.clone();
        let asked = link.bridge.run(async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::WorkingSet { session_id, reply })
                .await
                .ok()?;
            answer.await.ok()
        });
        cx.spawn(async move |this, cx| {
            let record = asked.await.ok().flatten();
            let _ = this.update(cx, |ws, cx| {
                ws.pane.busy = false;
                let Some(record) = record else {
                    ws.notice(
                        "Commit dropped: the changes could not be read to check them".to_string(),
                        cx,
                    );
                    ws.send_next(cx);
                    return;
                };
                let moved = files.iter().find(|file| !file.holds(&record));
                if let Some(file) = moved {
                    let words = format!(
                        "Commit dropped: {} changed after you asked. Review it and commit again",
                        file.path
                    );
                    ws.set_changes(record, cx);
                    ws.notice(words, cx);
                    ws.send_next(cx);
                } else {
                    let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
                    ws.set_changes(record, cx);
                    ws.start_commit(&message, &paths, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Revert file, from the file's `…` menu: ask first. The question shows
    /// at the top of the tab; `enter` or its button does it.
    pub(super) fn ask_revert(&mut self, cx: &mut Context<Self>) {
        self.pane.menu = None;
        if self.pane_run_blocked() {
            self.notice(self.pane_run_notice().to_string(), cx);
            return;
        }
        let Some(path) = self.pane.chosen.clone() else {
            return;
        };
        self.pane.asking = Some(Asking::File(path.clone()));
        // What the revert would discard is read as of now.
        self.read_sides(path, cx);
        cx.notify();
    }

    /// Revert all, from the toolbar: ask first, as for one file.
    pub(super) fn ask_revert_all(&mut self, cx: &mut Context<Self>) {
        self.pane.menu = None;
        if self.pane_run_blocked() {
            self.notice(self.pane_run_notice().to_string(), cx);
            return;
        }
        if self.pane.rows.is_empty() {
            return;
        }
        self.pane.asking = Some(Asking::All);
        // What each revert would discard is read as of now.
        let paths: Vec<String> = self.pane.rows.iter().map(|row| row.path.clone()).collect();
        for path in paths {
            self.read_sides(path, cx);
        }
        cx.notify();
    }

    /// The revert was asked and confirmed: put the file, or every file, back
    /// to what the session first saw. The agent asks the permission gate like
    /// for a write, once for each file; the transcript shows a step for each.
    /// During a model turn it is held until the turn ends.
    pub(super) fn revert_asked(&mut self, cx: &mut Context<Self>) {
        let Some(asked) = self.pane.asking.take() else {
            return;
        };
        if self.pane_run_blocked() {
            self.notice(self.pane_run_notice().to_string(), cx);
            return;
        }
        let kind_of = |path: &str| {
            self.pane
                .rows
                .iter()
                .find(|row| row.path == path)
                .map_or(ChangeKind::Modified, |row| row.kind)
        };
        let files: Vec<(String, ChangeKind)> = match asked {
            Asking::File(path) => {
                let kind = kind_of(&path);
                vec![(path, kind)]
            }
            Asking::All => self
                .pane
                .rows
                .iter()
                .map(|row| (row.path.clone(), row.kind))
                .collect(),
        };
        if files.is_empty() {
            return;
        }
        if self.turn_in_the_way() {
            self.hold(Held::Revert { files }, cx);
            return;
        }
        self.start_revert(files, cx);
    }

    /// Send the revert of the first of `files` to the agent and show its
    /// step; when it ends, the next goes, one at a time.
    fn start_revert(&mut self, mut files: Vec<(String, ChangeKind)>, cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        let (path, kind) = files.remove(0);
        let Some(link) = self.link.clone() else {
            cx.notify();
            return;
        };
        let session_id = self.current.clone().unwrap_or_default();
        self.pane.runs += 1;
        let call_id = format!("revert-{}", self.pane.runs);
        let ask_id = call_id.clone();
        self.pane.busy = true;
        self.conversation.window_run(&call_id);
        self.apply_events(vec![review::revert_started(&call_id, &path)], cx);
        let op_tx = link.op_tx.clone();
        let asked = link.bridge.run(async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::RevertChange {
                    session_id,
                    path,
                    call_id: ask_id,
                    reply,
                })
                .await
                .map_err(|_| RevertError::Denied("the agent stopped".to_string()))?;
            answer
                .await
                .map_err(|_| RevertError::Denied("the agent dropped the reply".to_string()))?
        });
        cx.spawn(async move |this, cx| {
            let outcome = asked
                .await
                .unwrap_or_else(|failed| Err(RevertError::Denied(failed.to_string())));
            let _ = this.update(cx, |ws, cx| {
                ws.pane.busy = false;
                // A revert denied stops the ones after it: the person said no.
                let go_on = outcome.is_ok();
                ws.apply_events(vec![review::revert_ended(&call_id, kind, &outcome)], cx);
                if go_on {
                    ws.start_revert(files, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// `⌘⏎` and Commit N files…: the dialog, with every changed file checked.
    pub(super) fn open_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane.rows.is_empty() {
            self.notice("No files changed to commit".to_string(), cx);
            return;
        }
        if self.pane.commit.is_some() {
            return;
        }
        if self.pane_run_blocked() {
            self.notice(self.pane_run_notice().to_string(), cx);
            return;
        }
        // `⌘⏎` is bound in the workspace, so it reaches here with an overlay
        // open: the overlay closes before the dialog takes the keyboard. It
        // stays put when the dialog does not open (the guards above).
        self.close_popover_keeping_focus(cx);
        let message = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(4)
                .placeholder("Commit message")
        });
        message.update(cx, |state, cx| state.focus(window, cx));
        self.pane.commit = Some(Commit {
            message,
            files: self
                .pane
                .rows
                .iter()
                .map(|row| (row.path.clone(), true))
                .collect(),
            error: None,
        });
        cx.notify();
    }

    /// `⌘⏎`: in the dialog it commits; elsewhere it opens the dialog.
    pub(in crate::views) fn commit_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane.commit.is_some() {
            self.submit_commit(cx);
            return;
        }
        self.pane.open = true;
        self.pane.tab = Tab::Changes;
        self.open_commit(window, cx);
    }

    /// Check or uncheck the `n`th file of the dialog.
    pub(super) fn toggle_commit_file(&mut self, n: usize, cx: &mut Context<Self>) {
        if let Some((_, checked)) = self
            .pane
            .commit
            .as_mut()
            .and_then(|commit| commit.files.get_mut(n))
        {
            *checked = !*checked;
        }
        cx.notify();
    }

    /// Commit the files checked with the message typed, through the shell
    /// backend: the dialog closes, the transcript shows a `Run` step. During a
    /// model turn the commit is held until the turn ends.
    pub(super) fn submit_commit(&mut self, cx: &mut Context<Self>) {
        let (blocked, why) = (self.pane_run_blocked(), self.pane_run_notice());
        let has_agent = self.link.is_some();
        let Some(commit) = self.pane.commit.as_mut() else {
            return;
        };
        let message = commit.message.read(cx).value().to_string();
        let paths: Vec<String> = commit
            .files
            .iter()
            .filter(|(_, checked)| *checked)
            .map(|(path, _)| path.clone())
            .collect();
        if message.trim().is_empty() {
            commit.error = Some("Write a commit message".to_string());
            cx.notify();
            return;
        }
        if paths.is_empty() {
            commit.error = Some("Check at least one file".to_string());
            cx.notify();
            return;
        }
        if blocked {
            commit.error = Some(why.to_string());
            cx.notify();
            return;
        }
        if !has_agent {
            commit.error = Some("There is no agent to run it".to_string());
            cx.notify();
            return;
        }
        self.pane.commit = None;
        if self.turn_in_the_way() {
            let files = paths
                .iter()
                .filter_map(|path| self.pane.rows.iter().find(|row| &row.path == path))
                .map(Reviewed::of)
                .collect();
            self.hold(Held::Commit { message, files }, cx);
            return;
        }
        self.start_commit(&message, &paths, cx);
    }

    /// Send the commit of `paths` to the shell backend and show its step.
    fn start_commit(&mut self, message: &str, paths: &[String], cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            cx.notify();
            return;
        };
        let command = review::commit_command(&self.workspace, message, paths);
        let shown = review::commit_target(message, paths.len());
        let session_id = self.current.clone().unwrap_or_default();
        self.pane.runs += 1;
        let call_id = format!("shell-{}", self.pane.runs);
        let ask_id = call_id.clone();
        self.pane.busy = true;
        self.conversation.window_run(&call_id);
        self.apply_events(vec![review::shell_started(&call_id, &command, &shown)], cx);
        let op_tx = link.op_tx.clone();
        let asked = link.bridge.run(async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::RunShell {
                    session_id,
                    command,
                    timeout_secs: review::COMMIT_SECONDS,
                    call_id: ask_id,
                    reply,
                })
                .await
                .map_err(|_| ShellError::Denied("the agent stopped".to_string()))?;
            answer
                .await
                .map_err(|_| ShellError::Denied("the agent dropped the reply".to_string()))?
        });
        cx.spawn(async move |this, cx| {
            let outcome = asked
                .await
                .unwrap_or_else(|failed| Err(ShellError::Denied(failed.to_string())));
            let _ = this.update(cx, |ws, cx| {
                ws.pane.busy = false;
                ws.apply_events(vec![review::shell_ended(&call_id, outcome)], cx);
            });
            // The commit moved the folder's state (files committed, a commit
            // not pushed): the sidebar reads it again. Told once the session is
            // no longer being updated, which the shell reads; it finds the
            // folder by which session this is.
            let told = this.read_with(cx, |ws, _| ws.shell());
            if let Ok(Some(shell)) = told {
                let session = this.entity_id();
                shell.update(cx, |shell, cx| shell.refresh_git_of_session(session, cx));
            }
        })
        .detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(path: &str, added: usize, removed: usize, writes: u32) -> ChangedFile {
        ChangedFile {
            path: path.to_string(),
            kind: ChangeKind::Modified,
            added,
            removed,
            writes,
        }
    }

    /// A held commit commits what was reviewed: the file must be as the
    /// record showed it, in its counts and in how often the session wrote it
    /// (a rewrite that keeps the counts still moves the second).
    #[test]
    fn a_reviewed_file_holds_only_while_the_record_still_says_the_same() {
        let reviewed = Reviewed::of(&ChangeRow::of(&file("a.rs", 3, 1, 2)));
        assert!(reviewed.holds(&[file("b.rs", 9, 9, 9), file("a.rs", 3, 1, 2)]));
        assert!(
            !reviewed.holds(&[file("a.rs", 4, 1, 2)]),
            "more lines added"
        );
        assert!(!reviewed.holds(&[file("a.rs", 3, 1, 3)]), "written again");
        assert!(
            !reviewed.holds(&[file("b.rs", 3, 1, 2)]),
            "no longer changed"
        );
        assert!(!reviewed.holds(&[]));
    }
}
