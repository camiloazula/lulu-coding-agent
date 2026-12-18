//! What the Changes tab asks of the agent: the io capability's record of the
//! session's writes (read once, `AgentOp::WorkingSet`, then kept by the
//! changes the agent tells, `AgentOp::WatchChanges`; `FileSides` for a
//! file's diff), a revert of one
//! file (`RevertChange`: a write of the session's, gated and recorded) and a
//! commit (`RunShell`: the shell backend, gated as a `bash` call). A revert
//! and a commit are steps of the transcript: the window adds them to the
//! conversation as they start and as they end, the way the TUI adds your own
//! `!cmd`.

mod held;

pub(super) use self::held::{HeldAction, Queued, Reviewed};

use std::collections::{HashMap, HashSet};

use agent::capabilities_core::{ChangeEvent, ChangeKind, ChangedFile, FileSides};
use agent::AgentOp;
use gpui_kit::component::input::TextareaState;
use gpui_kit::{Context, Entity, Pixels, Point};

use super::commit::Commit;
use super::following::Following;
use super::revert::Asking;
use super::Compared;
use crate::review::{self, ChangeRow};
use crate::views::transcript::open_in_editor;
use crate::views::SessionView;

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
    /// The record of the session's changes this pane follows.
    pub(super) following: Following,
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
        self.following.forget();
        self.asking = None;
        self.commit = None;
    }

    /// The rows are `files`.
    pub(super) fn set_rows(&mut self, files: &[ChangedFile]) {
        self.rows = files.iter().map(ChangeRow::of).collect();
    }

    /// Make, replace or drop the row `change` is about, in the record's order
    /// (by path, a folder's files together).
    pub(super) fn update_rows(&mut self, change: &ChangeEvent) {
        self.rows.retain(|row| row.path != change.path);
        if let Some(file) = &change.file {
            self.rows.push(ChangeRow::of(file));
            self.rows.sort_by(|first, second| {
                std::path::Path::new(&first.path).cmp(std::path::Path::new(&second.path))
            });
        }
    }

    /// The rows moved (`moved`: one file; `None`: any of them): what left the
    /// list leaves the diffs, the open files and the menu, and the chosen
    /// file is the first, opened, when it left. The open files whose diff is
    /// stale.
    pub(super) fn rows_moved(&mut self, moved: Option<&str>) -> Vec<String> {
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
    pub(super) fn drop_diff(&mut self, path: &str) {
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
    pub(super) fn ask(&mut self, asking: Asking) {
        self.asking = Some(asking);
    }

    /// The revert asked, taken down to be done.
    pub(super) const fn take_asking(&mut self) -> Option<Asking> {
        self.asking.take()
    }

    /// The files the revert `asked` puts back, each with what it was.
    pub(super) fn files_to_revert(&self, asked: Asking) -> Vec<(String, ChangeKind)> {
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
    pub(super) fn open_commit(&mut self, message: Entity<TextareaState>) {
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
    pub(super) fn toggle_commit_file(&mut self, n: usize) {
        if let Some((_, checked)) = self
            .commit
            .as_mut()
            .and_then(|commit| commit.files.get_mut(n))
        {
            *checked = !*checked;
        }
    }
}

impl SessionView {
    /// The last turn ran a `bash` call, which can change a file the record
    /// did not hear of.
    pub(in crate::views) fn last_turn_ran_bash(&self) -> bool {
        self.conversation.turns().last().is_some_and(|turn| {
            turn.blocks.iter().any(
                |block| matches!(block, agent::turn::Block::ToolCall { name, .. } if name == "bash"),
            )
        })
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
    pub(super) fn read_sides(&mut self, path: String, cx: &mut Context<Self>) {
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
}
