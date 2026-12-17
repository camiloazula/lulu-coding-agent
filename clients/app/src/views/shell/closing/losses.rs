//! Why a session cannot just be closed, and what closing it throws away
//! besides the turn, in the close ask's words.

use crate::directory::SessionActivity;
use crate::views::SessionView;

/// Why a session in `state` cannot just be closed, if it cannot.
pub(super) fn reason(state: SessionActivity) -> Option<&'static str> {
    match state {
        SessionActivity::Waiting => {
            Some("A question is waiting on you; closing stops the turn without answering it.")
        }
        SessionActivity::Running => Some("A turn is running; closing stops it."),
        SessionActivity::Idle | SessionActivity::Stopped | SessionActivity::Done => None,
    }
}

/// What closing throws away besides the turn, as words ("2 queued messages,
/// the draft and the queued Commit 2 files"), empty when there is nothing: the
/// messages queued behind the turn, what is written in the composer, and a
/// revert or a commit held for the turn's end, and a shell running in the
/// Terminal tab (hung up with the session, and whatever it runs with it). None
/// of the rest is run or sent: the session is gone, and nothing was touched on
/// disk.
pub(super) struct Losses {
    pub(super) queued: usize,
    pub(super) drafts: usize,
    /// The sessions with a shell running in their Terminal tab.
    pub(super) terminals: usize,
    /// The held revert or commit of the one session, in words, or how many
    /// there are across a workspace's sessions.
    pub(super) held: Vec<String>,
}

impl Losses {
    pub(super) fn of(session_view: &SessionView, cx: &gpui_kit::App) -> Self {
        Self {
            queued: session_view.queued_messages().len(),
            drafts: usize::from(!session_view.draft(cx).trim().is_empty()),
            terminals: usize::from(session_view.terminal_running(cx)),
            held: session_view.queued_run().into_iter().collect(),
        }
    }

    pub(super) fn add(&mut self, other: Self) {
        self.queued += other.queued;
        self.drafts += other.drafts;
        self.terminals += other.terminals;
        self.held.extend(other.held);
    }

    /// The sentence that follows the reason (with its leading space).
    pub(super) fn words(&self, one_session: bool) -> String {
        let mut parts = Vec::new();
        match self.queued {
            0 => {}
            1 => parts.push("1 queued message".to_string()),
            n => parts.push(format!("{n} queued messages")),
        }
        match (self.drafts, one_session) {
            (0, _) => {}
            (_, true) => parts.push("the draft".to_string()),
            (1, false) => parts.push("1 draft".to_string()),
            (n, false) => parts.push(format!("{n} drafts")),
        }
        match (self.held.as_slice(), one_session) {
            ([], _) => {}
            ([held], true) => parts.push(format!("the queued {held}")),
            (held, _) if held.len() == 1 => parts.push("1 queued revert or commit".to_string()),
            (held, _) => parts.push(format!("{} queued reverts or commits", held.len())),
        }
        match (self.terminals, one_session) {
            (0, _) => {}
            (_, true) => parts.push("the running terminal".to_string()),
            (1, false) => parts.push("1 running terminal".to_string()),
            (n, false) => parts.push(format!("{n} running terminals")),
        }
        let Some(last) = parts.pop() else {
            return String::new();
        };
        if parts.is_empty() {
            format!(" It also drops {last}.")
        } else {
            format!(" It also drops {} and {last}.", parts.join(", "))
        }
    }
}

/// `n` sessions, in words.
pub(in crate::views::shell) fn sessions(n: usize) -> String {
    if n == 1 {
        "1 session".to_string()
    } else {
        format!("{n} sessions")
    }
}

/// How many sessions in use stay, in a sentence: `1 session in use stays.`
pub(in crate::views::shell) fn in_use_stay(n: usize) -> String {
    let verb = if n == 1 { "stays" } else { "stay" };
    format!("{} in use {verb}.", sessions(n))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn losses(queued: usize, drafts: usize, held: &[&str]) -> Losses {
        Losses {
            queued,
            drafts,
            terminals: 0,
            held: held.iter().map(ToString::to_string).collect(),
        }
    }

    #[test]
    fn what_closing_drops_is_said_in_words() {
        assert_eq!(losses(0, 0, &[]).words(true), "");
        assert_eq!(
            losses(1, 0, &[]).words(true),
            " It also drops 1 queued message."
        );
        assert_eq!(
            losses(2, 1, &[]).words(true),
            " It also drops 2 queued messages and the draft."
        );
        assert_eq!(
            losses(0, 0, &["Revert src/a.rs"]).words(true),
            " It also drops the queued Revert src/a.rs."
        );
        assert_eq!(
            losses(1, 1, &["Commit 2 files"]).words(true),
            " It also drops 1 queued message, the draft and the queued Commit 2 files."
        );
        // Across a workspace's sessions only the counts are said.
        assert_eq!(
            losses(3, 2, &["Commit 1 file", "Revert a"]).words(false),
            " It also drops 3 queued messages, 2 drafts and 2 queued reverts or commits."
        );
        assert_eq!(
            losses(0, 1, &["Commit 1 file"]).words(false),
            " It also drops 1 draft and 1 queued revert or commit."
        );
        let with_terminals = |terminals| Losses {
            terminals,
            ..losses(1, 0, &[])
        };
        assert_eq!(
            with_terminals(1).words(true),
            " It also drops 1 queued message and the running terminal."
        );
        assert_eq!(
            with_terminals(2).words(false),
            " It also drops 1 queued message and 2 running terminals."
        );
    }
}
