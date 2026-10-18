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

use super::composer::Which;
use super::Workspace;
use crate::popover::Sheet;
use crate::popovers;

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

    /// `/skills [text]`: the sheet over the composer; `text` fills its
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
    /// trust is flipped in the config and the rows read again, Reload looks
    /// in the folders again and tells the agent.
    pub(super) fn skills_chosen(&mut self, id: &str, cx: &mut Context<Self>) {
        if id == skills_sheet::RELOAD_ID {
            self.reload_skills(cx);
            return;
        }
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
        self.save_default(move |cfg| change.apply(cfg), cx);
        self.show_skills(cx);
    }

    /// Reload: read the folders again and let the agent's next request list
    /// what they hold now.
    fn reload_skills(&mut self, cx: &mut Context<Self>) {
        self.show_skills(cx);
        if let Some(link) = self.link.clone() {
            let op_tx = link.op_tx.clone();
            let cfg = self.facts.config().clone();
            let session_id = self.current.clone().unwrap_or_default();
            drop(
                link.bridge.run(async move {
                    op_tx.send(AgentOp::RefreshConfig { cfg, session_id }).await
                }),
            );
        }
        self.say(skills_sheet::REFRESHED, cx);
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

    /// Start the new conversation: the agent resets (the same op the
    /// terminal sends) and answers with `SessionCleared`, which the reducer
    /// takes (the transcript, the cards, the queue). The saved session stays
    /// as it was; the next message reserves a new one, and with it a new
    /// record of the files its tools change.
    pub(super) fn clear_now(&mut self, cx: &mut Context<Self>) {
        let sent = self.link.clone().is_some_and(|link| {
            let op_tx = link.op_tx.clone();
            // The reset comes back as an event; nothing waits for the send.
            drop(
                link.bridge
                    .run(async move { op_tx.send(AgentOp::NewSession).await }),
            );
            true
        });
        if sent {
            self.say(agent::present::CONVERSATION_CLEARED, cx);
        } else {
            // No agent to reset (a scripted window, or it stopped): the view
            // is cleared all the same, as the terminal's is.
            let mut events = vec![agent::AgentEvent::SessionCleared];
            if self.conversation.running() {
                events.insert(0, agent::AgentEvent::TurnIdle);
            }
            self.apply_events(events, cx);
            self.say(agent::present::CLEARED_AGENT_GONE, cx);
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

    /// `/copy`: the last answer on the clipboard, as the reducer holds it
    /// (what the model wrote since its last tool call, across a thought or a
    /// notice), with what the terminal would not draw taken out.
    pub(super) fn copy_command(&mut self, cx: &mut Context<Self>) {
        let reply = self.conversation.last_answer();
        if reply.is_empty() {
            self.say(agent::present::NOTHING_TO_COPY, cx);
            return;
        }
        let text = agent::capabilities_core::sanitize_text(reply).into_owned();
        let chars = text.chars().count();
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        self.say(agent::present::copied_last_response(chars), cx);
    }
}
