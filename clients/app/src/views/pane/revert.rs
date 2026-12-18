//! A revert on the Changes tab: the question it asks first (one file, or
//! every file of the list), and the revert itself, `RevertChange` for each
//! file, held while a turn runs and shown as a step of the transcript.

use agent::capabilities_core::ChangeKind;
use agent::{AgentOp, RevertError};
use gpui_kit::Context;

use super::actions::HeldAction;
use crate::review;
use crate::views::SessionView;

/// The revert the Changes tab asks about before it does it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views) enum Asking {
    /// Put this file back.
    File(String),
    /// Put every file of the list back.
    All,
}

impl SessionView {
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
    pub(super) fn start_revert(
        &mut self,
        mut files: Vec<(String, ChangeKind)>,
        cx: &mut Context<Self>,
    ) {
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
}
