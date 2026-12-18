//! The record of the session's changes the Changes tab follows: asked to
//! hear of every change (`AgentOp::WatchChanges`), read once
//! (`AgentOp::WorkingSet`), and moved from then on by what the agent tells.

use agent::capabilities_core::{ChangeEvent, ChangedFile};
use agent::AgentOp;
use gpui_kit::Context;

use super::Tab;
use crate::views::SessionView;

/// The record of a session's changes the Changes tab follows: which
/// session's, and the cold reads of it in flight.
#[derive(Default)]
pub(super) struct Following {
    /// The session whose record this pane follows: it asked to hear of each
    /// change to it (`AgentOp::WatchChanges`) and read its list once.
    followed: Option<String>,
    /// Cold reads of the record in flight, and the changes heard while they
    /// are: a read answers as of when it was taken, so they are told again
    /// over it.
    reads: u32,
    heard: Vec<ChangeEvent>,
}

impl Following {
    /// Forget the session followed and what was heard over the reads.
    pub(super) fn forget(&mut self) {
        self.followed = None;
        self.heard.clear();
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

    /// One change the agent told: kept to tell again over the reads out.
    fn hear(&mut self, change: &ChangeEvent) {
        if self.reads > 0 {
            self.heard.push(change.clone());
        }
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
        if !self.pane.changes.following.follow(session_id) {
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
        self.pane.changes.following.read_asked();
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
        let heard = self.pane.changes.following.read_answered();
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
        self.pane.changes.following.hear(change);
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

    /// The Changes tab is what the pane shows.
    fn changes_on_show(&self) -> bool {
        self.pane.open && self.pane.tab == Tab::Changes
    }
}
