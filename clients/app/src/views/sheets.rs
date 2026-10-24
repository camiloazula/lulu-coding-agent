//! `/status`, `/clear`, `/copy` and `/skills` (`app.md` §10): what the
//! terminal does with them, reached the same way, through the SDK. `/status`
//! and `/skills` are popovers on the shared shell (§9.12), `/clear` and
//! `/copy` act and say what they did in the tray.
//!
//! The words are the SDK's: `agent::status_report` (the groups and their
//! notes), `agent::present` (what `/clear` and `/copy` say) and the skills
//! capability's sheet (`capability_skills::sheet`: the rows and the trust
//! change). The conversation is cleared by the reducer, on the agent's
//! `SessionCleared`, as the terminal's is.

use agent::config::Profile;
use agent::{AgentOp, StatusReport};
use capability_skills::sheet as skills_sheet;
use gpui_kit::{ClipboardItem, Context, Window};
use tokio::sync::mpsc::error::TrySendError;

use super::composer::Which;
use super::settings;
use super::Workspace;
use crate::popover::Sheet;
use crate::popovers;

/// What the agent did with a `/clear`.
enum Asked {
    /// It took the reset and will answer with `SessionCleared`.
    Taken,
    /// It is not there to take it.
    Gone,
}

impl Workspace {
    /// What the tray says instead of its facts now, if anything: what a
    /// command did (`Copied last response to clipboard (11 chars).`).
    #[must_use]
    pub fn saying(&self, cx: &gpui_kit::App) -> Option<String> {
        self.composer.transient(self, cx)
    }

    // -- /status ----------------------------------------------------------

    /// `/status`: the popover opens on a line saying it is reading, and the
    /// agent's report fills it. The report is the SDK's, the one the
    /// terminal's sheet shows: `changed files` among the capabilities'
    /// rows, and the `Limits` group.
    pub(super) fn open_status(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_popover(Which::Status, window, cx);
        let Some(link) = self.link.clone() else {
            return;
        };
        let session_id = self.current.clone().unwrap_or_default();
        let op_tx = link.op_tx.clone();
        let asked = link.bridge.run(async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::StatusSnapshot { session_id, reply })
                .await
                .map_err(|_| agent::status_report::AGENT_STOPPED)?;
            answer
                .await
                .map_err(|_| agent::status_report::AGENT_NOT_ANSWERING)
        });
        cx.spawn(async move |this, cx| {
            let outcome = asked
                .await
                .unwrap_or(Err(agent::status_report::AGENT_STOPPED));
            let _ = this.update(cx, |ws, cx| match outcome {
                Ok(report) => ws.show_status_report(&report, cx),
                Err(why) => ws.fill_status(popovers::status_unavailable(why), cx),
            });
        })
        .detach();
    }

    /// The agent's report arrived: the popover, if it is open, shows it; for
    /// a scripted window too, which has no agent to ask.
    pub fn show_status_report(&mut self, report: &StatusReport, cx: &mut Context<Self>) {
        self.fill_status(popovers::status(report), cx);
    }

    fn fill_status(&mut self, sheet: Sheet, cx: &mut Context<Self>) {
        if let Some(open) = self
            .composer
            .open
            .as_mut()
            .filter(|open| open.which == Which::Status)
        {
            open.sheet = sheet;
            cx.notify();
        }
    }

    // -- /skills ----------------------------------------------------------

    /// `/skills [text]`: the sheet over the session; `text` fills its
    /// filter, so `/skills reload` lands on Reload.
    pub(super) fn open_skills(
        &mut self,
        filter: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_popover(Which::Skills, window, cx);
        if let Some(open) = self.composer.open.as_mut() {
            filter
                .trim()
                .chars()
                .for_each(|ch| open.sheet.type_char(ch));
        }
    }

    /// The Skills sheet as it reads now: the skills the session's profile
    /// finds in its folder, each with its trust under the config in use.
    pub(super) fn skills_sheet(&self) -> Sheet {
        let profile = Profile::parse(self.facts.profile()).unwrap_or_default();
        let found = skills_sheet::entries(
            self.facts.config(),
            profile,
            std::slice::from_ref(&self.workspace),
        );
        popovers::skills(&found)
    }

    /// A row of the Skills sheet was chosen. The sheet stays open: a skill's
    /// trust is flipped in the config (written to the user's file) and the rows
    /// read again, Reload looks in the folders again. Either way the agent
    /// rebuilds from the config, and the tray says `Skills refreshed.` when it
    /// has, as the terminal does.
    pub(super) fn skills_chosen(&mut self, id: &str, cx: &mut Context<Self>) {
        if id != skills_sheet::RELOAD_ID {
            let profile = Profile::parse(self.facts.profile()).unwrap_or_default();
            let found = skills_sheet::entries(
                self.facts.config(),
                profile,
                std::slice::from_ref(&self.workspace),
            );
            let Some(change) = found
                .iter()
                .find(|entry| entry.id() == id)
                .and_then(skills_sheet::Entry::toggle)
            else {
                return;
            };
            match self.link.clone() {
                Some(link) => {
                    let config = link.saver.change(move |cfg| change.apply(cfg));
                    self.facts.set_config(config);
                }
                None => self.facts.change_config(|cfg| change.apply(cfg)),
            }
        }
        self.show_skills(cx);
        self.rebuild_agent(cx);
    }

    /// Hand the agent the config as it is (written first) and say, once it has
    /// taken it, that skills are refreshed: the words and the rebuild are the
    /// terminal's (`ReloadConfig`), so a turn in flight, or an agent that is
    /// not there, says why instead.
    fn rebuild_agent(&mut self, cx: &mut Context<Self>) {
        let Some(link) = self.link.clone() else {
            return;
        };
        let session_id = self.current.clone().unwrap_or_default();
        let work = link.bridge.run(settings::jobs::reload_agent(
            link.saver.clone(),
            Some(link.op_tx.clone()),
            session_id,
            Vec::new(),
        ));
        cx.spawn(async move |this, cx| {
            let outcome = work.await;
            let _ = this.update(cx, |ws, cx| match outcome {
                Err(failed) => ws.say(failed.to_string(), cx),
                Ok(reloaded) => match (&reloaded.flushed, &reloaded.agent) {
                    (Err(why), _) => ws.say(format!("Could not save the config: {why}"), cx),
                    (_, Some(Err(why))) => {
                        ws.say(format!("The agent could not use it: {why}"), cx);
                    }
                    (_, Some(Ok(model))) => {
                        ws.facts.reloaded(
                            reloaded.config.clone(),
                            &reloaded.renames,
                            model.clone(),
                        );
                        ws.say(skills_sheet::REFRESHED, cx);
                    }
                    (_, None) => {}
                },
            });
        })
        .detach();
    }

    /// The open Skills sheet reads its rows again, its filter and focus kept.
    fn show_skills(&mut self, cx: &mut Context<Self>) {
        let rows = self.skills_sheet().rows().to_vec();
        if let Some(open) = self
            .composer
            .open
            .as_mut()
            .filter(|open| open.which == Which::Skills)
        {
            open.sheet.set_rows(rows);
            cx.notify();
        }
    }

    // -- /clear -----------------------------------------------------------

    /// `/clear`: a new conversation. Between turns it just does it; while a
    /// turn runs it asks first, since the new conversation stops the turn.
    pub(super) fn clear_command(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.conversation.running() {
            self.open_popover(Which::Clear, window, cx);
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
    pub(super) fn clear_now(&mut self, cx: &mut Context<Self>) {
        if self.clearing {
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
                            let _ = this.update(cx, |ws, cx| {
                                ws.clearing = false;
                                ws.say(agent::present::CLEARED_AGENT_GONE, cx);
                                ws.send_next_queued(cx);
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
                self.clearing = true;
                self.say(agent::present::CONVERSATION_CLEARED, cx);
            }
            Asked::Gone => self.say(agent::present::CLEARED_AGENT_GONE, cx),
        }
    }

    /// While a `/clear` waits for the agent: what the old turn still sends
    /// is dropped, up to the `SessionCleared` that answers the clear, which
    /// ends the wait (the view was cleared when it was asked) and lets the
    /// queue go.
    pub(super) fn without_cleared_turn(
        &mut self,
        events: Vec<agent::AgentEvent>,
    ) -> Vec<agent::AgentEvent> {
        if !self.clearing {
            return events;
        }
        match events
            .iter()
            .position(|event| matches!(event, agent::AgentEvent::SessionCleared))
        {
            Some(at) => {
                self.clearing = false;
                events.into_iter().skip(at + 1).collect()
            }
            None => Vec::new(),
        }
    }

    /// The conversation is gone: the next message is a new session's, and
    /// nothing said about the old one stays above it.
    pub(super) fn conversation_cleared(&mut self, cx: &mut Context<Self>) {
        self.current = None;
        self.notices.clear();
        self.close_inspector_keeping_focus(cx);
    }

    // -- /copy ------------------------------------------------------------

    /// `/copy` and `/copy N`: an answer on the clipboard, as the SDK picks it
    /// (`/copy` the last, what the model wrote since its last tool call;
    /// `/copy 2` the one before), with what a terminal would not draw taken
    /// out.
    pub(super) fn copy_command(&mut self, arg: &str, cx: &mut Context<Self>) {
        match agent::commands::plan::copy(arg, self.conversation.transcript()) {
            agent::commands::plan::CopyAsk::Text { text, copied } => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.say(copied, cx);
            }
            agent::commands::plan::CopyAsk::Notice(words)
            | agent::commands::plan::CopyAsk::Usage(words) => self.say(words, cx),
        }
    }
}
