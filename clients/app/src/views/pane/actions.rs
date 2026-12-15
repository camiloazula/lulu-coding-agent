//! What the Changes tab asks of the agent: the io capability's record of the
//! session's writes (read once, `AgentOp::WorkingSet`, then kept by the
//! changes the agent tells, `AgentOp::WatchChanges`; `FileSides` for a
//! file's diff), a revert of one
//! file (`RevertChange`: a write of the session's, gated and recorded) and a
//! commit (`RunShell`: the shell backend, gated as a `bash` call). A revert
//! and a commit are steps of the transcript: the window adds them to the
//! conversation as they start and as they end, the way the TUI adds your own
//! `!cmd`.

use std::collections::{HashMap, HashSet};

use agent::capabilities_core::{ChangeEvent, ChangeKind, ChangedFile, FileSides};
use agent::{AgentOp, RevertError, ShellError};
use gpui_kit::component::input::TextareaState;
use gpui_kit::{AppContext as _, Context, Entity, Pixels, Point, Window};

use super::commit::Commit;
use super::{Asking, Compared, Tab};
use crate::review::{self, ChangeRow};
use crate::views::transcript::open_in_editor;
use crate::views::SessionView;

/// A revert or a commit asked during a model turn, held until it ends: the
/// step the window adds when one starts would join the turn it is added in
/// and be settled as failed by that turn's end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Queued {
    what: HeldAction,
    /// The messages queued before it was confirmed that still go first: it
    /// runs ahead of the ones written after it, so a follow-up turn never runs
    /// on a file the person asked to have put back.
    ahead: usize,
}

impl Queued {
    /// Whether it is a revert (else a commit).
    pub(super) fn is_revert(&self) -> bool {
        matches!(self.what, HeldAction::Revert { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum HeldAction {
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

/// The Changes tab's state: the io capability's record as rows, the file the
/// keys act on and the diffs open, its menu, question and commit dialog, and
/// the revert or commit with the agent or held for the turn.
#[derive(Default)]
pub(super) struct Changes {
    rows: Vec<ChangeRow>,
    /// The file the keys and the `…` menu act on.
    chosen: Option<String>,
    /// The files whose diff is open under their row, any number at once.
    expanded: HashSet<String>,
    /// Each file's diff as last read, by path.
    diffs: HashMap<String, Compared>,
    /// The file whose `…` menu is open, and where (window coordinates).
    menu: Option<(String, Point<Pixels>)>,
    /// The session whose record this pane follows: it asked to hear of each
    /// change to it (`AgentOp::WatchChanges`) and read its list once.
    followed: Option<String>,
    /// Cold reads of the record in flight, and the changes heard while they
    /// are: a read answers as of when it was taken, so they are told again
    /// over it.
    reads: u32,
    heard: Vec<ChangeEvent>,
    /// The revert being asked: of one file, or of every file.
    asking: Option<Asking>,
    /// The commit dialog, while it is open.
    commit: Option<Commit>,
    /// A revert or a commit is with the agent.
    busy: bool,
    /// A revert or a commit asked during a model turn, held until it ends.
    queued: Option<Queued>,
    /// Quit was asked while one was held, and said so.
    quit_asked: bool,
    /// Steps the window added itself, for their ids.
    runs: u32,
}

impl Changes {
    /// The rows of the tab.
    pub(super) fn rows(&self) -> &[ChangeRow] {
        &self.rows
    }

    /// The file the keys and the `…` menu act on.
    pub(super) fn chosen(&self) -> Option<&str> {
        self.chosen.as_deref()
    }

    /// Whether the diff of `path` is open under its row.
    pub(super) fn is_expanded(&self, path: &str) -> bool {
        self.expanded.contains(path)
    }

    /// The diff of `path` as last read.
    pub(super) fn diff(&self, path: &str) -> Option<&Compared> {
        self.diffs.get(path)
    }

    /// The file whose `…` menu is open, and where.
    pub(super) const fn menu(&self) -> Option<&(String, Point<Pixels>)> {
        self.menu.as_ref()
    }

    /// The revert being asked, if one is.
    pub(super) const fn asking(&self) -> Option<&Asking> {
        self.asking.as_ref()
    }

    /// The commit dialog, while it is open.
    pub(super) const fn commit(&self) -> Option<&Commit> {
        self.commit.as_ref()
    }

    /// The commit dialog, to say why its commit did not go.
    pub(super) const fn commit_mut(&mut self) -> Option<&mut Commit> {
        self.commit.as_mut()
    }

    /// The revert or commit held for the end of the turn.
    pub(super) const fn queued(&self) -> Option<&Queued> {
        self.queued.as_ref()
    }

    /// Whether a revert or a commit is with the agent.
    pub(super) const fn is_busy(&self) -> bool {
        self.busy
    }

    /// A revert or a commit went to the agent (`true`), or came back.
    pub(super) const fn set_busy(&mut self, busy: bool) {
        self.busy = busy;
    }

    /// The number of the next step the window adds itself.
    pub(super) const fn next_run(&mut self) -> u32 {
        self.runs += 1;
        self.runs
    }

    /// Something of the tab takes `esc` before the pane does: the commit
    /// dialog, the question or the menu.
    pub(super) const fn has_layer(&self) -> bool {
        self.commit.is_some() || self.asking.is_some() || self.menu.is_some()
    }

    /// The `…` menu closes; whether it was open.
    pub(super) fn close_menu(&mut self) -> bool {
        self.menu.take().is_some()
    }

    /// The commit dialog closes; whether it was open.
    pub(super) fn close_commit(&mut self) -> bool {
        self.commit.take().is_some()
    }

    /// The question closes; whether it was up.
    pub(super) fn close_asking(&mut self) -> bool {
        self.asking.take().is_some()
    }

    /// Forget everything about the conversation that was cleared.
    pub(super) fn reset(&mut self) {
        self.rows.clear();
        self.chosen = None;
        self.expanded.clear();
        self.diffs.clear();
        self.menu = None;
        self.followed = None;
        self.heard.clear();
        self.asking = None;
        self.commit = None;
    }

    /// Follow the record again, as a session boundary ended the watch.
    pub(super) fn unfollow(&mut self) {
        self.followed = None;
    }

    /// Follow the record of `session_id`; whether it was not followed yet.
    fn follow(&mut self, session_id: String) -> bool {
        if self.followed.as_ref() == Some(&session_id) {
            return false;
        }
        self.followed = Some(session_id);
        true
    }

    /// A cold read of the record was asked.
    const fn read_asked(&mut self) {
        self.reads += 1;
    }

    /// A cold read answered: the changes heard while it was taken, which it
    /// may predate (kept while other reads are out).
    fn read_answered(&mut self) -> Vec<ChangeEvent> {
        self.reads = self.reads.saturating_sub(1);
        if self.reads == 0 {
            std::mem::take(&mut self.heard)
        } else {
            self.heard.clone()
        }
    }

    /// The rows are `files`.
    fn set_rows(&mut self, files: &[ChangedFile]) {
        self.rows = files.iter().map(ChangeRow::of).collect();
    }

    /// One change the agent told: kept to tell again over the reads out.
    fn hear(&mut self, change: &ChangeEvent) {
        if self.reads > 0 {
            self.heard.push(change.clone());
        }
    }

    /// Make, replace or drop the row `change` is about, in the record's order
    /// (by path, a folder's files together).
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn update_rows(&mut self, change: &ChangeEvent) {
        self.rows.retain(|row| row.path != change.path);
        if let Some(file) = &change.file {
            self.rows.push(ChangeRow::of(file));
            self.rows
                .sort_by(|a, b| std::path::Path::new(&a.path).cmp(std::path::Path::new(&b.path)));
        }
    }

    /// The rows moved (`moved`: one file; `None`: any of them): what left the
    /// list leaves the diffs, the open files and the menu, and the chosen
    /// file is the first, opened, when it left. The open files whose diff is
    /// stale.
    fn rows_moved(&mut self, moved: Option<&str>) -> Vec<String> {
        let listed: HashSet<String> = self.rows.iter().map(|row| row.path.clone()).collect();
        self.diffs.retain(|path, _| listed.contains(path));
        self.expanded.retain(|path| listed.contains(path));
        if self
            .menu
            .as_ref()
            .is_some_and(|(path, _)| !listed.contains(path))
        {
            self.menu = None;
        }
        let kept = self
            .chosen
            .as_ref()
            .is_some_and(|path| listed.contains(path));
        let mut stale: Vec<String> = match moved {
            Some(path) => vec![path.to_string()],
            None => self.expanded.iter().cloned().collect(),
        };
        if !kept {
            self.chosen = self.rows.first().map(|row| row.path.clone());
            // The first file opens, so the tab never shows a list of shut rows
            // the first time.
            if let Some(path) = self.chosen.clone() {
                if self.expanded.is_empty() {
                    self.expanded.insert(path.clone());
                    stale.push(path);
                }
            }
        }
        stale
    }

    /// The diff of `path` goes, to be read when the tab opens.
    fn drop_diff(&mut self, path: &str) {
        self.diffs.remove(path);
    }

    /// Keep `sides` as its file's diff, if the file is open or a revert asks
    /// about it; whether it was kept.
    fn keep_sides(&mut self, sides: &FileSides) -> bool {
        let path = sides.path.as_str();
        let asked = match &self.asking {
            Some(Asking::File(asked)) => asked == path,
            Some(Asking::All) => true,
            None => false,
        };
        if !self.expanded.contains(path) && !asked {
            return false;
        }
        self.diffs.insert(
            sides.path.clone(),
            Compared {
                outside: sides.outside,
                change: review::change_of(sides),
                drawn: std::cell::RefCell::new(None),
            },
        );
        true
    }

    /// Choose `path` and open its diff; whether it opened now (to be read).
    fn choose(&mut self, path: &str) -> bool {
        self.chosen = Some(path.to_string());
        self.expanded.insert(path.to_string())
    }

    /// Choose `path`, and open its diff or shut it; whether it opened (to be
    /// read).
    fn toggle(&mut self, path: &str) -> bool {
        self.chosen = Some(path.to_string());
        if self.expanded.remove(path) {
            self.diffs.remove(path);
            false
        } else {
            self.expanded.insert(path.to_string());
            true
        }
    }

    /// The previous or the next file is the chosen one; whether one was.
    fn move_chosen(&mut self, next: bool) -> bool {
        let rows = &self.rows;
        let Some(at) = self
            .chosen
            .as_ref()
            .and_then(|path| rows.iter().position(|row| &row.path == path))
        else {
            return false;
        };
        let to = if next {
            (at + 1).min(rows.len() - 1)
        } else {
            at.saturating_sub(1)
        };
        self.chosen = Some(rows[to].path.clone());
        true
    }

    /// Open the `…` menu of `path` at `at`, or at a place of the window's;
    /// the file becomes the chosen one.
    fn open_menu(&mut self, path: &str, at: Option<Point<Pixels>>) {
        self.chosen = Some(path.to_string());
        let at = at.unwrap_or_else(|| gpui_kit::point(gpui_kit::px(400.), gpui_kit::px(200.)));
        self.menu = Some((path.to_string(), at));
    }

    /// Ask the person about the revert `asking`.
    fn ask(&mut self, asking: Asking) {
        self.asking = Some(asking);
    }

    /// The revert asked, taken down to be done.
    const fn take_asking(&mut self) -> Option<Asking> {
        self.asking.take()
    }

    /// The files the revert `asked` puts back, each with what it was.
    fn files_to_revert(&self, asked: Asking) -> Vec<(String, ChangeKind)> {
        let kind_of = |path: &str| {
            self.rows
                .iter()
                .find(|row| row.path == path)
                .map_or(ChangeKind::Modified, |row| row.kind)
        };
        match asked {
            Asking::File(path) => {
                let kind = kind_of(&path);
                vec![(path, kind)]
            }
            Asking::All => self
                .rows
                .iter()
                .map(|row| (row.path.clone(), row.kind))
                .collect(),
        }
    }

    /// The commit dialog opens on `message`, with every changed file checked.
    fn open_commit(&mut self, message: Entity<TextareaState>) {
        self.commit = Some(Commit {
            message,
            files: self
                .rows
                .iter()
                .map(|row| (row.path.clone(), true))
                .collect(),
            error: None,
        });
    }

    /// Check or uncheck the `n`th file of the dialog.
    fn toggle_commit_file(&mut self, n: usize) {
        if let Some((_, checked)) = self
            .commit
            .as_mut()
            .and_then(|commit| commit.files.get_mut(n))
        {
            *checked = !*checked;
        }
    }

    /// A revert or a commit cannot be asked now: another is with the agent,
    /// or waits for the turn to end.
    const fn run_blocked(&self) -> bool {
        self.busy || self.queued.is_some()
    }

    /// Why a revert or a commit cannot be asked, in words.
    const fn run_notice(&self) -> &'static str {
        if self.queued.is_some() {
            "A revert or a commit is already queued for the end of the turn"
        } else {
            "A revert or a commit is still running"
        }
    }

    /// What the held revert or commit is, in words, if one is held.
    fn queued_run(&self) -> Option<String> {
        self.queued.as_ref().map(|queued| match &queued.what {
            HeldAction::Revert { files } => match &files[..] {
                [(path, _)] => format!("Revert {path}"),
                _ => format!("Revert {} files", files.len()),
            },
            HeldAction::Commit { files, .. } => format!(
                "Commit {} file{}",
                files.len(),
                if files.len() == 1 { "" } else { "s" }
            ),
        })
    }

    /// Hold `what` for the end of the turn, ahead of the messages after the
    /// `ahead` queued now.
    fn hold(&mut self, what: HeldAction, ahead: usize) {
        self.queued = Some(Queued { what, ahead });
    }

    /// Forget the held revert or commit.
    fn drop_queued(&mut self) {
        self.queued = None;
        self.quit_asked = false;
    }

    /// Quit is asked: whether it holds, the first time, for the revert or
    /// the commit held.
    const fn hold_quit(&mut self) -> bool {
        if self.queued.is_some() && !self.quit_asked {
            self.quit_asked = true;
            return true;
        }
        false
    }

    /// One goes next with `waiting` messages queued: whether it is the held
    /// revert or commit (else a message goes, one fewer ahead of it).
    fn held_goes_next(&mut self, waiting: usize) -> bool {
        if let Some(queued) = self.queued.as_mut() {
            // A message taken back or removed leaves fewer ahead than counted.
            queued.ahead = queued.ahead.min(waiting);
            if queued.ahead == 0 {
                return true;
            }
            queued.ahead -= 1;
        }
        false
    }

    /// The held revert or commit, taken to run.
    fn take_held(&mut self) -> Option<HeldAction> {
        self.queued.take().map(|queued| queued.what)
    }
}

impl SessionView {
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
        if !self.pane.changes.follow(session_id) {
            return;
        }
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
        self.pane.changes.read_asked();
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
            let _ = this.update(cx, |session_view, cx| session_view.read_ended(files, cx));
        })
        .detach();
    }

    /// A cold read answered (`None`: it could not): show it, then the changes
    /// heard while it was taken, which it may predate.
    fn read_ended(&mut self, files: Option<Vec<ChangedFile>>, cx: &mut Context<Self>) {
        let heard = self.pane.changes.read_answered();
        let Some(files) = files else {
            return;
        };
        self.set_changes(files, cx);
        for change in &heard {
            self.pane.changes.update_rows(change);
        }
        if !heard.is_empty() {
            self.rows_moved(None, cx);
        }
    }

    /// Show `files` as the session's changes: the tab's rows, and the count
    /// the last turn's footer says. Also for a scripted window.
    pub fn set_changes(&mut self, files: Vec<ChangedFile>, cx: &mut Context<Self>) {
        self.pane.changes.set_rows(&files);
        self.rows_moved(None, cx);
    }

    /// One change the agent told (`AgentEvent::WorkingSetChanged`): the row
    /// of the file is made, replaced or dropped, and its diff is read again
    /// if it is open and on show. Also for a scripted window.
    pub fn apply_change(&mut self, change: &ChangeEvent, cx: &mut Context<Self>) {
        self.pane.changes.hear(change);
        self.pane.changes.update_rows(change);
        self.rows_moved(Some(&change.path), cx);
    }

    /// The rows moved (`moved`: one file; `None`: any of them): the footer's
    /// count, the chosen file (the first, opened, when it left the list), and
    /// the diffs: an open one that moved is read again while the tab shows
    /// it; one not on show is dropped, to be read when the tab opens.
    fn rows_moved(&mut self, moved: Option<&str>, cx: &mut Context<Self>) {
        self.files_changed = self.pane.changes.rows().len();
        self.transcript.touch();
        self.trace.touch();
        let stale = self.pane.changes.rows_moved(moved);
        let on_show = self.changes_on_show();
        for path in stale {
            if on_show && self.pane.changes.is_expanded(&path) {
                self.read_sides(path, cx);
            } else {
                self.pane.changes.drop_diff(&path);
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
        self.pane.changes.rows()
    }

    /// The file the keys and the `…` menu act on.
    #[must_use]
    pub fn chosen_file(&self) -> Option<&str> {
        self.pane.changes.chosen()
    }

    /// Whether the diff of `path` is open under its row.
    #[must_use]
    pub fn file_expanded(&self, path: &str) -> bool {
        self.pane.changes.is_expanded(path)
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
                let _ = this.update(cx, |session_view, cx| session_view.set_sides(&sides, cx));
            }
        })
        .detach();
    }

    /// Keep `sides` as its file's diff, if the file is open or a revert asks
    /// about it; also for a scripted window.
    pub fn set_sides(&mut self, sides: &FileSides, cx: &mut Context<Self>) {
        if self.pane.changes.keep_sides(sides) {
            cx.notify();
        }
    }

    /// Choose `path` for the keys and open its diff.
    pub fn choose_file(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.pane.changes.choose(path) {
            self.read_sides(path.to_string(), cx);
        }
        cx.notify();
    }

    /// A click on a file's row: choose it, and open its diff or shut it.
    pub(super) fn toggle_file(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.pane.changes.toggle(path) {
            self.read_sides(path.to_string(), cx);
        }
        cx.notify();
    }

    /// `↑` `↓`: the previous or the next file, for the keys and the menu.
    pub(super) fn move_file(&mut self, next: bool, cx: &mut Context<Self>) {
        if self.pane.changes.move_chosen(next) {
            cx.notify();
        }
    }

    /// Open the chosen file in the editor.
    pub(super) fn open_chosen(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.pane.changes.chosen() {
            open_in_editor(self.folder(), path, cx);
        }
    }

    /// Open the `…` menu of `path`, its top right corner at `at` (window
    /// coordinates; the `…` button's corner, or the window's when a script
    /// asks). The file becomes the chosen one.
    pub fn open_file_menu(
        &mut self,
        path: &str,
        at: Option<Point<Pixels>>,
        cx: &mut Context<Self>,
    ) {
        self.pane.changes.open_menu(path, at);
        cx.notify();
    }

    /// Shut the `…` menu.
    pub(super) fn close_file_menu(&mut self, cx: &mut Context<Self>) {
        if self.pane.changes.close_menu() {
            cx.notify();
        }
    }

    /// Copy the path of the chosen file.
    pub(super) fn copy_chosen_path(&mut self, cx: &mut Context<Self>) {
        if let Some(path) = self.pane.changes.chosen().map(str::to_string) {
            cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(path));
            self.notice("Copied the path".to_string(), cx);
        }
    }

    /// A revert or a commit cannot be asked now: another of the pane's is with
    /// the agent, or waits for the turn to end. While a model turn runs, one
    /// can be asked: it is held until the turn ends ([`Queued`]).
    pub(in crate::views) fn pane_run_blocked(&self) -> bool {
        self.pane.changes.run_blocked()
    }

    /// What the pane's held revert or commit is, in words, if one is held for
    /// the turn: `Revert src/a.rs`, `Commit 2 files`.
    #[must_use]
    pub fn queued_run(&self) -> Option<String> {
        self.pane.changes.queued_run()
    }

    /// A model turn is running, or a question of it waits: a revert or a
    /// commit asked now is held.
    fn turn_in_the_way(&self) -> bool {
        self.conversation.running() || self.conversation.waiting.is_some()
    }

    /// Hold `what` for the end of the turn: it goes ahead of the messages
    /// queued after this moment.
    fn hold(&mut self, what: HeldAction, cx: &mut Context<Self>) {
        let words = match &what {
            HeldAction::Revert { .. } => "Revert queued: it runs when the turn ends",
            HeldAction::Commit { .. } => "Commit queued: it runs when the turn ends",
        };
        self.pane.changes.hold(what, self.composer.queued().len());
        self.notice(words.to_string(), cx);
    }

    /// Forget the held revert or commit: the conversation was cleared, or the
    /// window is going. Nothing was touched on disk.
    pub(in crate::views) fn drop_queued_run(&mut self) {
        self.pane.changes.drop_queued();
    }

    /// Quit the app. A held revert or commit would be lost with it: the first
    /// quit says so and holds, the second quits.
    pub(in crate::views) fn quit(&mut self, cx: &mut Context<Self>) {
        if self.pane.changes.hold_quit() {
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
        if self.turn_in_the_way() || self.pane.changes.is_busy() {
            return;
        }
        let waiting = self.composer.queued().len();
        if self.pane.changes.held_goes_next(waiting) {
            self.run_queued(cx);
            return;
        }
        self.send_next_queued(cx);
    }

    /// Start the held revert or commit, as a step after the turn's own.
    fn run_queued(&mut self, cx: &mut Context<Self>) {
        match self.pane.changes.take_held() {
            Some(HeldAction::Revert { files }) => self.start_revert(files, cx),
            Some(HeldAction::Commit { message, files }) => self.verify_commit(message, files, cx),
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
        self.pane.changes.set_busy(true);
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
            let _ = this.update(cx, |session_view, cx| {
                session_view.pane.changes.set_busy(false);
                let Some(record) = record else {
                    session_view.notice(
                        "Commit dropped: the changes could not be read to check them".to_string(),
                        cx,
                    );
                    session_view.send_next(cx);
                    return;
                };
                let moved = files.iter().find(|file| !file.holds(&record));
                if let Some(file) = moved {
                    let words = format!(
                        "Commit dropped: {} changed after you asked. Review it and commit again",
                        file.path
                    );
                    session_view.set_changes(record, cx);
                    session_view.notice(words, cx);
                    session_view.send_next(cx);
                } else {
                    let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
                    session_view.set_changes(record, cx);
                    session_view.start_commit(&message, &paths, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// Revert file, from the file's `…` menu: ask first. The question shows
    /// at the top of the tab; `enter` or its button does it.
    pub(super) fn ask_revert(&mut self, cx: &mut Context<Self>) {
        self.pane.changes.close_menu();
        if self.pane_run_blocked() {
            self.notice(self.pane.changes.run_notice().to_string(), cx);
            return;
        }
        let Some(path) = self.pane.changes.chosen().map(str::to_string) else {
            return;
        };
        self.pane.changes.ask(Asking::File(path.clone()));
        // What the revert would discard is read as of now.
        self.read_sides(path, cx);
        cx.notify();
    }

    /// Revert all, from the toolbar: ask first, as for one file.
    pub(super) fn ask_revert_all(&mut self, cx: &mut Context<Self>) {
        self.pane.changes.close_menu();
        if self.pane_run_blocked() {
            self.notice(self.pane.changes.run_notice().to_string(), cx);
            return;
        }
        if self.pane.changes.rows().is_empty() {
            return;
        }
        self.pane.changes.ask(Asking::All);
        // What each revert would discard is read as of now.
        let paths: Vec<String> = self
            .pane
            .changes
            .rows()
            .iter()
            .map(|row| row.path.clone())
            .collect();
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
        let Some(asked) = self.pane.changes.take_asking() else {
            return;
        };
        if self.pane_run_blocked() {
            self.notice(self.pane.changes.run_notice().to_string(), cx);
            return;
        }
        let files: Vec<(String, ChangeKind)> = self.pane.changes.files_to_revert(asked);
        if files.is_empty() {
            return;
        }
        if self.turn_in_the_way() {
            self.hold(HeldAction::Revert { files }, cx);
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
        let call_id = format!("revert-{}", self.pane.changes.next_run());
        let ask_id = call_id.clone();
        self.pane.changes.set_busy(true);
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
            let _ = this.update(cx, |session_view, cx| {
                session_view.pane.changes.set_busy(false);
                // A revert denied stops the ones after it: the person said no.
                let go_on = outcome.is_ok();
                session_view.apply_events(vec![review::revert_ended(&call_id, kind, &outcome)], cx);
                if go_on {
                    session_view.start_revert(files, cx);
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// `⌘⏎` and Commit N files…: the dialog, with every changed file checked.
    pub(super) fn open_commit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane.changes.rows().is_empty() {
            self.notice("No files changed to commit".to_string(), cx);
            return;
        }
        if self.pane.changes.commit().is_some() {
            return;
        }
        if self.pane_run_blocked() {
            self.notice(self.pane.changes.run_notice().to_string(), cx);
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
        self.pane.changes.open_commit(message);
        cx.notify();
    }

    /// `⌘⏎`: in the dialog it commits; elsewhere it opens the dialog.
    pub(in crate::views) fn commit_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pane.changes.commit().is_some() {
            self.submit_commit(cx);
            return;
        }
        self.pane.open = true;
        self.pane.tab = Tab::Changes;
        self.open_commit(window, cx);
    }

    /// Check or uncheck the `n`th file of the dialog.
    pub(super) fn toggle_commit_file(&mut self, n: usize, cx: &mut Context<Self>) {
        self.pane.changes.toggle_commit_file(n);
        cx.notify();
    }

    /// Commit the files checked with the message typed, through the shell
    /// backend: the dialog closes, the transcript shows a `Run` step. During a
    /// model turn the commit is held until the turn ends.
    pub(super) fn submit_commit(&mut self, cx: &mut Context<Self>) {
        let (blocked, why) = (self.pane_run_blocked(), self.pane.changes.run_notice());
        let has_agent = self.link.is_some();
        let Some(commit) = self.pane.changes.commit_mut() else {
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
        self.pane.changes.close_commit();
        if self.turn_in_the_way() {
            let files = paths
                .iter()
                .filter_map(|path| {
                    self.pane
                        .changes
                        .rows()
                        .iter()
                        .find(|row| &row.path == path)
                })
                .map(Reviewed::of)
                .collect();
            self.hold(HeldAction::Commit { message, files }, cx);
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
        let command = review::commit_command(self.folder(), message, paths);
        let shown = review::commit_target(message, paths.len());
        let session_id = self.current.clone().unwrap_or_default();
        let call_id = format!("shell-{}", self.pane.changes.next_run());
        let ask_id = call_id.clone();
        self.pane.changes.set_busy(true);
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
            let _ = this.update(cx, |session_view, cx| {
                session_view.pane.changes.set_busy(false);
                session_view.apply_events(vec![review::shell_ended(&call_id, outcome)], cx);
            });
            // The commit moved the folder's state (files committed, a commit
            // not pushed): the sidebar reads it again. Told once the session is
            // no longer being updated, which the shell reads; it finds the
            // folder by which session this is.
            let told = this.read_with(cx, |session_view, _| session_view.shell());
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

    /// The first file is chosen and opened when nothing chosen is listed,
    /// and the keys and a click move the choice and open or shut a diff.
    #[test]
    fn the_first_file_is_chosen_and_opened_and_the_choice_moves() {
        let mut changes = Changes::default();
        changes.set_rows(&[file("a.rs", 1, 0, 1), file("b.rs", 2, 0, 1)]);
        assert_eq!(changes.rows_moved(None), vec!["a.rs".to_string()]);
        assert_eq!(changes.chosen(), Some("a.rs"));
        assert!(changes.is_expanded("a.rs"));
        assert!(changes.move_chosen(true));
        assert_eq!(changes.chosen(), Some("b.rs"));
        assert!(changes.toggle("b.rs"), "opened, to be read");
        assert!(!changes.toggle("b.rs"), "shut");
        assert!(!changes.is_expanded("b.rs"));
    }

    /// A held revert waits for the messages queued before it, and the first
    /// quit holds for it once.
    #[test]
    fn a_held_revert_goes_after_the_messages_ahead_of_it() {
        let mut changes = Changes::default();
        assert!(!changes.hold_quit(), "nothing held");
        changes.hold(
            HeldAction::Revert {
                files: vec![("a.rs".to_string(), ChangeKind::Modified)],
            },
            2,
        );
        assert_eq!(changes.queued_run().as_deref(), Some("Revert a.rs"));
        assert!(changes.run_blocked());
        assert!(!changes.held_goes_next(2), "a message goes first");
        assert!(
            changes.held_goes_next(0),
            "the one left ahead was taken back"
        );
        assert!(changes.hold_quit());
        assert!(!changes.hold_quit(), "the second quit quits");
        assert!(changes.take_held().is_some());
        assert!(!changes.run_blocked());
    }
}
