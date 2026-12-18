//! The messages that wait behind a turn (`app.md` §9): what is written while
//! a turn runs, or while a `/clear` waits for the agent, queues, and one
//! leaves at each end of a turn that no question holds. Also the session id
//! being reserved for the first message, which every send before the first
//! reply shares. [`Outbox`] decides what may leave and when; the session's
//! flows beside it send, queue and take back.
//!
//! `/clear` is here too, as the terminal does it through the SDK: the agent
//! is asked to reset, and the conversation is cleared by the reducer, on the
//! agent's `SessionCleared`.

use std::collections::VecDeque;
use std::sync::Arc;

use agent::typed::QUEUE_CAP;
use agent::AgentOp;
use futures::FutureExt as _;
use gpui_kit::{Context, Window};
use tokio::sync::mpsc::error::TrySendError;

use super::Reserved;
use crate::bridge::AskError;
use crate::composer_draft::Submission;
use crate::pictures::Picture;
use crate::views::{Link, SessionView, TrayFact};

/// What holds the queue: a turn that runs, a question that waits, or
/// nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::views) enum Hold {
    Nothing,
    Turn,
    Question,
}

/// The queue behind the running turn, the reservation of the session's id,
/// and the `/clear` that holds them.
#[derive(Default)]
pub(in crate::views) struct Outbox {
    /// What was written while a turn ran, sent in order when it ends.
    queue: VecDeque<Submission>,
    /// The session id being reserved, while it is.
    reserving: Option<Reserved>,
    /// A `/clear` the agent has not finished: the view is already empty, and
    /// the old turn's events are dropped and no message is sent until the
    /// agent's `SessionCleared` (`clear_now`, below).
    clearing: bool,
}

impl Outbox {
    /// `sent` waits behind the turn, unless the queue is full; whether it
    /// was taken.
    #[must_use]
    pub(in crate::views) fn push(&mut self, sent: Submission) -> bool {
        if self.is_full() {
            return false;
        }
        self.queue.push_back(sent);
        true
    }

    /// Whether as many wait as may ([`QUEUE_CAP`], the TUI's number).
    #[must_use]
    pub(in crate::views) fn is_full(&self) -> bool {
        self.queue.len() >= QUEUE_CAP
    }

    /// The next message to send, taken off the queue, when nothing holds it:
    /// no turn running, no question waiting (`hold`), no clear on its way.
    pub(in crate::views) fn next(&mut self, hold: Hold) -> Option<Submission> {
        if hold != Hold::Nothing || self.clearing {
            return None;
        }
        self.queue.pop_front()
    }

    /// Take the waiting message `at` off the queue.
    pub(in crate::views) fn take(&mut self, at: usize) -> Option<Submission> {
        self.queue.remove(at)
    }

    /// Drop everything that waits.
    pub(in crate::views) fn clear(&mut self) {
        self.queue.clear();
    }

    /// The waiting messages as they are shown, oldest first.
    pub(in crate::views) fn shown(&self) -> Vec<&str> {
        self.queue.iter().map(|sent| sent.shown.as_str()).collect()
    }

    /// A `/clear` the agent has not finished holds what waits.
    pub(in crate::views) const fn hold_for_clear(&mut self) {
        self.clearing = true;
    }

    /// The `/clear` is over, answered or given up.
    pub(in crate::views) const fn cleared(&mut self) {
        self.clearing = false;
    }

    /// Whether a `/clear` waits for the agent.
    #[must_use]
    pub(in crate::views) const fn is_clearing(&self) -> bool {
        self.clearing
    }

    /// The reservation of the session's id on its way, if one is.
    pub(in crate::views) const fn reserving(&self) -> Option<&Reserved> {
        self.reserving.as_ref()
    }

    /// `reserving` is the reservation on its way now, or none is.
    pub(in crate::views) fn reserve(&mut self, reserving: Option<Reserved>) {
        self.reserving = reserving;
    }
}

/// What the agent did with a `/clear`.
enum Asked {
    /// It took the reset and will answer with `SessionCleared`.
    Taken,
    /// It is not there to take it.
    Gone,
}

impl SessionView {
    /// The messages written behind the running turn, oldest first.
    pub fn queued_messages(&self) -> Vec<String> {
        self.composer
            .queued()
            .into_iter()
            .map(str::to_string)
            .collect()
    }

    /// `enter`: send what is written, or queue it while a turn runs.
    pub(in crate::views) fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Under a question the composer is not for writing.
        if self.conversation.waiting.is_some() {
            return;
        }
        let text = self.composer.text(cx);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            // `enter` on an empty composer answers what is on screen: the
            // shell card, the aside's answer, a problem.
            self.enter_on_empty(window, cx);
            return;
        }
        // A message with an image is always a turn for the model, as in the TUI.
        let has_images = !self.composer.held.images_in(trimmed).is_empty();
        // A line that starts with a slash is a command, never a message:
        // one dispatcher for the composer, the palette and the menu bar.
        if let Some(line) = crate::slash::parse(trimmed).filter(|_| !has_images) {
            self.set_text("", window, cx);
            self.dispatch_slash(&line.verb, &line.arg, window, cx);
            return;
        }
        // Your own shell command: it runs now, with no approval, whether or
        // not a turn runs; its card asks what to do with the output.
        if trimmed.starts_with('!') && !has_images {
            let Some(sent) = self.composer.held.submit(&text) else {
                return;
            };
            self.set_text("", window, cx);
            let command = sent.text.trim().strip_prefix('!').unwrap_or_default();
            if !command.is_empty() {
                self.run_shell(command.to_string(), cx);
            }
            return;
        }
        let waits = self.conversation.running() || self.composer.outbox.is_clearing();
        if waits && self.composer.outbox.is_full() {
            // Asked before it is taken: the words, images and pastes stay.
            self.say(
                format!("The queue is full ({QUEUE_CAP} messages wait); your message stays here."),
                cx,
            );
            return;
        }
        let Some(sent) = self.composer.held.submit(&text) else {
            return;
        };
        self.set_text("", window, cx);
        if waits {
            // Queueing is sending: a shell card up is saved, and its runs go
            // with this message when it is sent.
            self.save_shell(cx);
            let taken = self.composer.outbox.push(sent);
            debug_assert!(taken, "the queue had room");
            cx.notify();
        } else {
            self.dispatch(sent, cx);
        }
    }

    /// A prompt a command gave (a skill's), as a turn of its own.
    pub(in crate::views) fn start_turn(&mut self, text: String, cx: &mut Context<Self>) {
        let sent = Submission {
            shown: text.clone(),
            text,
            images: Vec::new(),
            attached: Vec::new(),
        };
        if self.conversation.running() || self.composer.outbox.is_clearing() {
            self.queue_prompt(sent, cx);
        } else {
            self.dispatch(sent, cx);
        }
    }

    /// A prompt nobody typed waits behind the turn; at the cap it has no
    /// composer to stay in, and is not queued.
    fn queue_prompt(&mut self, sent: Submission, cx: &mut Context<Self>) {
        if !self.composer.outbox.push(sent) {
            self.say(
                format!(
                    "The queue is full ({QUEUE_CAP} messages wait); the prompt was not queued."
                ),
                cx,
            );
        }
        cx.notify();
    }

    /// Show `sent` as your message and start its turn.
    fn dispatch(&mut self, sent: Submission, cx: &mut Context<Self>) {
        // The saved `!cmd` runs go with the message, after its words. Taken
        // before the message is shown, so a run not in the conversation yet
        // lands above it.
        let shell = self.take_shell_parts(cx);
        self.conversation
            .begin_with(sent.shown.clone(), Picture::all(&sent.images));
        self.stir();
        self.transcript.touch();
        self.trace.follow_again();
        self.transcript.follow(cx);
        self.keep_ticking(cx);
        cx.notify();
        let Some(link) = self.link.clone() else {
            return;
        };
        let session = self.session(&link, cx);
        let op_tx = link.op_tx.clone();
        let Submission {
            text, mut images, ..
        } = sent;
        images.extend(shell);
        cx.spawn(async move |this, cx| {
            let outcome: Result<(), AskError> = async {
                let session_id = session.await.map_err(AskError::Session)?;
                link.bridge
                    .run(async move {
                        op_tx
                            .send(AgentOp::Chat {
                                session_id,
                                text,
                                images,
                            })
                            .await
                            .map_err(|_| AskError::Stopped)
                    })
                    .await
                    // A panic says so, with its message (the bridge logged it).
                    .map_err(AskError::Bridge)?
            }
            .await;
            if let Err(why) = outcome {
                let _ = this.update(cx, |session_view, cx| {
                    session_view.not_sent(why.to_string(), cx);
                });
            }
        })
        .detach();
    }

    /// This window's session, reserved once: every action that needs it before
    /// the first reply shares the one reservation, so a setting chosen while a
    /// message goes out lands on the session the message runs in.
    pub(super) fn session(&mut self, link: &Link, cx: &mut Context<Self>) -> Reserved {
        if let Some(id) = &self.current {
            return futures::FutureExt::shared(futures::future::ready(Ok(id.clone())).boxed());
        }
        if let Some(pending) = self.composer.outbox.reserving() {
            return pending.clone();
        }
        let op_tx = link.op_tx.clone();
        let cwd = self.folder().to_string_lossy().into_owned();
        let asked = link
            .bridge
            .run(async move { crate::views::reserve_session_id(&op_tx, cwd).await });
        let reserved = async move {
            match asked.await {
                Ok(reserved) => reserved.map_err(Arc::new),
                Err(failed) => Err(Arc::new(AskError::Bridge(failed))),
            }
        }
        .boxed();
        let shared: Reserved = futures::FutureExt::shared(reserved);
        self.composer.outbox.reserve(Some(shared.clone()));
        let watched = shared.clone();
        cx.spawn(async move |this, cx| {
            let reserved = watched.await;
            let _ = this.update(cx, |session_view, cx| {
                session_view.composer.outbox.reserve(None);
                if let Ok(id) = reserved {
                    session_view.current.get_or_insert(id);
                    session_view.follow_changes(cx);
                }
                cx.notify();
            });
        })
        .detach();
        shared
    }

    /// The turn ended: the next message written behind it goes.
    pub(in crate::views) fn send_next_queued(&mut self, cx: &mut Context<Self>) {
        let (running, waiting) = (
            self.conversation.running(),
            self.conversation.waiting.is_some(),
        );
        let hold = if running {
            Hold::Turn
        } else if waiting {
            Hold::Question
        } else {
            Hold::Nothing
        };
        if let Some(next) = self.composer.outbox.next(hold) {
            self.dispatch(next, cx);
        }
    }

    /// Take queued message `at` back into the composer to edit (`✎`).
    pub(in crate::views) fn edit_queued(
        &mut self,
        at: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.composer.text(cx).trim().is_empty() {
            if let Some(sent) = self.composer.outbox.take(at) {
                self.composer.held.restore(sent.attached);
                self.set_text(&sent.shown, window, cx);
            }
        } else if let Some(sent) = self.composer.outbox.take(at) {
            // What is being written stays; the message, images and all, is in
            // the history, where the arrows bring it back: a prompt nobody
            // typed is put there now.
            self.composer.held.keep_sent(&sent);
            self.say("Your draft is kept; the message is in your history.", cx);
        }
    }

    /// Hold `text` to be sent when the running turn ends, as `enter` does.
    pub fn queue_message(&mut self, text: String, cx: &mut Context<Self>) {
        let sent = Submission {
            shown: text.clone(),
            text,
            images: Vec::new(),
            attached: Vec::new(),
        };
        self.queue_prompt(sent, cx);
    }

    /// `/clear` drops what waited behind the turn.
    pub(in crate::views) fn clear_queue(&mut self) {
        self.composer.outbox.clear();
    }

    /// Drop queued message `at` (`×`).
    pub(in crate::views) fn remove_queued(&mut self, at: usize, cx: &mut Context<Self>) {
        self.composer.outbox.take(at);
        cx.notify();
    }

    /// `/clear`: a new conversation. Between turns it just does it; while a
    /// turn runs it asks first, since the new conversation stops the turn.
    pub(in crate::views) fn clear_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.conversation.running() {
            self.open_popover(TrayFact::Clear, window, cx);
        } else {
            self.clear_now(cx);
        }
    }

    /// Start the new conversation, as the terminal does: the agent is asked
    /// to reset (`AgentOp::NewSession`, which stops a running turn and
    /// answers with `SessionCleared`), and the view is cleared at once, the
    /// queue and the session id with it. Until the agent answers, the old
    /// turn's events are dropped and nothing is sent: a message queued
    /// behind the turn must never run under the id it had. The saved session
    /// stays as it was; the next message reserves a new one, and with it a
    /// new record of the files its tools change.
    ///
    /// When the agent has stopped there is nothing to wait for: the view is
    /// cleared all the same, and the tray says so.
    pub(in crate::views) fn clear_now(&mut self, cx: &mut Context<Self>) {
        if self.composer.outbox.is_clearing() {
            return;
        }
        // A revert or a commit held for the turn is dropped with it: it must
        // not start in the gap between the turn's end and the session's reset.
        self.drop_queued_run();
        let asked = match self.link.clone() {
            None => Asked::Gone,
            Some(link) => match link.op_tx.try_send(AgentOp::NewSession) {
                Ok(()) => Asked::Taken,
                Err(TrySendError::Closed(_)) => Asked::Gone,
                Err(TrySendError::Full(op)) => {
                    // Wait for room; if the agent stops meanwhile, say so.
                    let op_tx = link.op_tx.clone();
                    let sent = link.bridge.run(async move { op_tx.send(op).await.is_ok() });
                    cx.spawn(async move |this, cx| {
                        if !matches!(sent.await, Ok(true)) {
                            let _ = this.update(cx, |session_view, cx| {
                                session_view.composer.outbox.cleared();
                                session_view.say(agent::present::CLEARED_AGENT_GONE, cx);
                                session_view.send_next_queued(cx);
                            });
                        }
                    })
                    .detach();
                    Asked::Taken
                }
            },
        };
        // A turn that runs ends where the view is cleared.
        let mut events = vec![agent::AgentEvent::SessionCleared];
        if self.conversation.running() {
            events.insert(0, agent::AgentEvent::TurnIdle);
        }
        self.apply_events(events, cx);
        match asked {
            Asked::Taken => {
                self.composer.outbox.hold_for_clear();
                self.say(agent::present::CONVERSATION_CLEARED, cx);
            }
            Asked::Gone => self.say(agent::present::CLEARED_AGENT_GONE, cx),
        }
    }

    /// While a `/clear` waits for the agent: what the old turn still sends
    /// is dropped, up to the `SessionCleared` that answers the clear, which
    /// ends the wait (the view was cleared when it was asked) and lets the
    /// queue go.
    pub(in crate::views) fn without_cleared_turn(
        &mut self,
        events: Vec<agent::AgentEvent>,
    ) -> Vec<agent::AgentEvent> {
        if !self.composer.outbox.is_clearing() {
            return events;
        }
        match events
            .iter()
            .position(|event| matches!(event, agent::AgentEvent::SessionCleared))
        {
            Some(at) => {
                self.composer.outbox.cleared();
                events.into_iter().skip(at + 1).collect()
            }
            None => Vec::new(),
        }
    }

    /// The conversation is gone: the next message is a new session's, and
    /// nothing said about the old one stays above it.
    pub(in crate::views) fn conversation_cleared(&mut self, cx: &mut Context<Self>) {
        self.current = None;
        self.notices.clear();
        self.close_meter_card(cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{Hold, Outbox, QUEUE_CAP};
    use crate::composer_draft::Submission;

    fn sent(text: &str) -> Submission {
        Submission {
            shown: text.to_string(),
            text: text.to_string(),
            images: Vec::new(),
            attached: Vec::new(),
        }
    }

    /// A table of steps, and what waits after each.
    #[test]
    fn one_leaves_at_each_end_and_nothing_under_a_question_or_a_clear() {
        let mut outbox = Outbox::default();
        assert!(outbox.push(sent("first")));
        assert!(outbox.push(sent("second")));
        assert!(outbox.push(sent("third")));
        assert!(outbox.next(Hold::Turn).is_none(), "a turn runs");
        assert!(outbox.next(Hold::Question).is_none(), "a question waits");
        outbox.hold_for_clear();
        assert!(outbox.is_clearing() && outbox.next(Hold::Nothing).is_none());
        outbox.cleared();
        let next = outbox.next(Hold::Nothing).map(|sent| sent.shown);
        assert_eq!(next.as_deref(), Some("first"));
        assert_eq!(outbox.shown(), ["second", "third"]);
        assert_eq!(
            outbox.take(1).map(|sent| sent.shown).as_deref(),
            Some("third")
        );
        assert!(outbox.take(4).is_none());
        outbox.clear();
        assert!(outbox.shown().is_empty() && outbox.reserving().is_none());
    }

    #[test]
    fn push_refuses_at_the_cap_and_takes_again_after_next() {
        let mut outbox = Outbox::default();
        for at in 0..QUEUE_CAP {
            assert!(outbox.push(sent(&format!("message {at}"))));
        }
        assert!(outbox.is_full());
        assert!(!outbox.push(sent("one more")), "the queue is full");
        assert_eq!(outbox.shown().len(), QUEUE_CAP);
        assert!(outbox.next(Hold::Nothing).is_some());
        assert!(!outbox.is_full());
        assert!(outbox.push(sent("one more")));
        assert_eq!(outbox.shown().last(), Some(&"one more"));
    }
}
