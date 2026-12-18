//! A revert or a commit asked while a model turn runs: held until the turn
//! ends, behind the messages queued before it, and started as a step after
//! the turn's own.

use agent::capabilities_core::{ChangeKind, ChangedFile};
use gpui_kit::Context;

use super::Changes;
use crate::review::ChangeRow;
use crate::views::SessionView;

/// A revert or a commit asked during a model turn, held until it ends: the
/// step the window adds when one starts would join the turn it is added in
/// and be settled as failed by that turn's end.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views::pane) struct Queued {
    what: HeldAction,
    /// The messages queued before it was confirmed that still go first: it
    /// runs ahead of the ones written after it, so a follow-up turn never runs
    /// on a file the person asked to have put back.
    ahead: usize,
}

impl Queued {
    /// Whether it is a revert (else a commit).
    pub(in crate::views::pane) fn is_revert(&self) -> bool {
        matches!(self.what, HeldAction::Revert { .. })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views::pane) enum HeldAction {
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
pub(in crate::views::pane) struct Reviewed {
    pub(in crate::views::pane) path: String,
    added: usize,
    removed: usize,
    writes: u32,
}

impl Reviewed {
    pub(in crate::views::pane) fn of(row: &ChangeRow) -> Self {
        Self {
            path: row.path.clone(),
            added: row.added,
            removed: row.removed,
            writes: row.writes,
        }
    }

    /// Whether the record still says what the person reviewed of this file.
    pub(in crate::views::pane) fn holds(&self, files: &[ChangedFile]) -> bool {
        files.iter().any(|file| {
            file.path == self.path
                && file.added == self.added
                && file.removed == self.removed
                && file.writes == self.writes
        })
    }
}

impl Changes {
    /// A revert or a commit cannot be asked now: another is with the agent,
    /// or waits for the turn to end.
    const fn run_blocked(&self) -> bool {
        self.busy || self.queued.is_some()
    }

    /// Why a revert or a commit cannot be asked, in words.
    pub(in crate::views::pane) const fn run_notice(&self) -> &'static str {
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
    pub(in crate::views::pane) fn turn_in_the_way(&self) -> bool {
        self.conversation.running() || self.conversation.waiting.is_some()
    }

    /// Hold `what` for the end of the turn: it goes ahead of the messages
    /// queued after this moment.
    pub(in crate::views::pane) fn hold(&mut self, what: HeldAction, cx: &mut Context<Self>) {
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
