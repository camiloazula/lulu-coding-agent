//! The fake agent behind the server: it keeps what the real one keeps and plays a script.

use std::collections::VecDeque;
use std::ops::ControlFlow;
use std::sync::MutexGuard;

use super::script::{Ask, Beat, Script, Turn};
use super::*;

/// The id the fake agent reserves for a new session.
pub(super) const RESERVED_ID: &str = "20260101-000000-proto-test-0000";

/// The id every later reservation gets.
pub(super) const NEXT_RESERVED_ID: &str = "20260101-000000-proto-test-0001";

/// What the fake agent saw, for the assertions.
#[derive(Default, Debug)]
pub(super) struct Seen {
    pub(super) chats: Vec<String>,
    /// `Cancel`s the agent was sent, in a turn or not.
    pub(super) cancels: usize,
    pub(super) approvals: Vec<ApprovalAnswer>,
    pub(super) loaded: Vec<String>,
    /// The sessions the adapter reset (`ResetSession`), in order.
    pub(super) resets: Vec<String>,
    /// Global boundaries (`NewSession`), which reset every session.
    pub(super) global_resets: usize,
    /// Session ids the adapter reserved.
    pub(super) reservations: usize,
    pub(super) slashes: Vec<String>,
    /// The session id each `Chat` and `Slash` named, in order.
    pub(super) chat_sessions: Vec<String>,
    pub(super) slash_sessions: Vec<String>,
    /// The session id each `Retry` named, in order.
    pub(super) retries: Vec<String>,
    /// Every `SetSessionSetting` as `session=name=value`, in order.
    pub(super) settings: Vec<String>,
    /// The session id each `SlashCommands` listing named, in order.
    pub(super) command_sessions: Vec<String>,
    /// `ReloadConfig`s: a new config the adapter handed the agent.
    pub(super) config_reloads: usize,
    /// `RefreshConfig`s: a saved default the agent takes at its next idle
    /// boundary.
    pub(super) refreshes: usize,
    /// `Cancel`s that came right after a denied approval, stopping the turn.
    pub(super) stops_after_deny: usize,
    /// The words the agent's `LoadSession` replies with for a session, as
    /// for an archived one it takes out of the archive.
    pub(super) restores: HashMap<String, String>,
    /// Prompts the script gave no turn; the harness fails a test on any.
    pub(super) unscripted: Vec<String>,
}

/// How long a denial waits for the client's stop before the turn goes on.
const STOP_AFTER_DENY: Duration = Duration::from_millis(500);

/// An agent that answers every op the way the real one would, and plays the
/// script's turn for each `Chat`. The permission decision it receives is what
/// the client answered, which is the round trip the tests are about.
///
/// It keeps each session's permission mode like the real agent: a change
/// applies to its session, `LoadSession`, `ResetSession` and `/clear` drop
/// the mode of the session they name, `NewSession` drops every session's,
/// and a session that chose nothing runs at the script's default mode. A
/// session in `bypass` runs a call without asking.
///
/// Its profile works the same way: each session lists one skill command,
/// `<profile>-skill`, for the profile it chose (`agents` until it does).
pub(super) struct FakeAgent {
    ops: mpsc::Receiver<AgentOp>,
    events: mpsc::Sender<AgentEvent>,
    script: Script,
    seen: Arc<StdMutex<Seen>>,
    modes: HashMap<String, String>,
    profiles: HashMap<String, String>,
}

impl FakeAgent {
    /// Start the agent on its channels; what it saw is returned.
    pub(super) fn spawn(
        script: Script,
        ops: mpsc::Receiver<AgentOp>,
        events: mpsc::Sender<AgentEvent>,
    ) -> Arc<StdMutex<Seen>> {
        let seen = Arc::new(StdMutex::new(Seen::default()));
        let agent = Self {
            ops,
            events,
            script,
            seen: seen.clone(),
            modes: HashMap::new(),
            profiles: HashMap::new(),
        };
        tokio::spawn(agent.serve());
        seen
    }

    async fn serve(mut self) {
        while let Some(op) = self.ops.recv().await {
            if self.answer(op).await.is_break() {
                return;
            }
        }
    }

    fn seen(&self) -> MutexGuard<'_, Seen> {
        self.seen.lock().unwrap()
    }

    async fn send(&self, event: AgentEvent) {
        let _ = self.events.send(event).await;
    }

    /// Drop what the agent kept for `session_id`.
    fn forget(&mut self, session_id: &str) {
        self.modes.remove(session_id);
        self.profiles.remove(session_id);
    }

    async fn answer(&mut self, op: AgentOp) -> ControlFlow<()> {
        match op {
            AgentOp::ReserveSessionId { reply, .. } => {
                let _ = reply.send(Ok(self.reserve()));
            }
            AgentOp::LoadSession { session_id, reply } => {
                self.forget(&session_id);
                let restored = {
                    let mut seen = self.seen();
                    seen.loaded.push(session_id.clone());
                    seen.restores.get(&session_id).cloned()
                };
                let _ = reply.send(Ok(restored));
            }
            AgentOp::ResetSession { session_id, reply } => {
                self.forget(&session_id);
                self.seen().resets.push(session_id);
                let _ = reply.send(());
            }
            AgentOp::NewSession => {
                self.modes.clear();
                self.profiles.clear();
                self.seen().global_resets += 1;
            }
            AgentOp::Cancel | AgentOp::CancelDenied => self.seen().cancels += 1,
            AgentOp::SlashCommands { session_id, reply } => {
                let _ = reply.send(self.commands(&session_id));
                self.seen().command_sessions.push(session_id);
            }
            AgentOp::Slash {
                session_id,
                verb,
                reply,
                ..
            } => {
                self.slash(session_id, &verb).await;
                let _ = reply.send(Ok(SlashOutcome::SysMsg(format!("{verb} done"))));
            }
            AgentOp::SetSessionSetting {
                session_id,
                name,
                value,
                reply,
            } => {
                self.set(session_id, name, value.clone()).await;
                let _ = reply.send(Ok(value));
            }
            AgentOp::SetModel { model, reply, .. } => {
                let _ = reply.send(Ok(Some(model)));
            }
            AgentOp::RefreshConfig { .. } => self.seen().refreshes += 1,
            AgentOp::ReloadConfig { reply, .. } => {
                self.seen().config_reloads += 1;
                let _ = reply.send(Ok(None));
            }
            AgentOp::Retry { session_id } => self.retry(session_id).await,
            AgentOp::Chat {
                session_id, text, ..
            } => return self.chat(session_id, text).await,
            _ => {}
        }
        ControlFlow::Continue(())
    }

    /// A new session id: a store reserves a new one each time.
    fn reserve(&self) -> String {
        let mut seen = self.seen();
        seen.reservations += 1;
        match seen.reservations {
            1 => RESERVED_ID.to_string(),
            2 => NEXT_RESERVED_ID.to_string(),
            count => format!("{NEXT_RESERVED_ID}-{count}"),
        }
    }

    fn commands(&self, session_id: &str) -> Vec<SlashCommandSpec> {
        let profile = self
            .profiles
            .get(session_id)
            .map_or("agents", String::as_str);
        vec![
            SlashCommandSpec::new("clear", "Clear the conversation"),
            SlashCommandSpec::new("compact", "Compact the conversation"),
            SlashCommandSpec::new(format!("{profile}-skill"), "A skill").model_turn(),
            // A command of the terminal UI alone: an editor never lists it.
            SlashCommandSpec::new("expand", "Open the last step in full").tui_only(),
        ]
    }

    async fn slash(&mut self, session_id: String, verb: &str) {
        if verb == "clear" {
            self.forget(&session_id);
        }
        // The real `/compact` sends its event, then its reply.
        if verb == "compact" {
            self.send(AgentEvent::Compacted {
                before: 42,
                after: 6,
                in_turn: false,
                summary: None,
            })
            .await;
        }
        let mut seen = self.seen();
        seen.slashes.push(verb.to_string());
        seen.slash_sessions.push(session_id);
    }

    async fn set(&mut self, session_id: String, name: String, value: String) {
        self.seen()
            .settings
            .push(format!("{session_id}={name}={value}"));
        if name == "mode" {
            self.modes.insert(session_id.clone(), value.clone());
        } else if name == "profile" {
            self.profiles.insert(session_id.clone(), value.clone());
        }
        self.send(AgentEvent::SessionSettingChanged {
            session_id,
            name,
            value,
            was: None,
        })
        .await;
    }

    /// The last question again: a turn that answers.
    async fn retry(&mut self, session_id: String) {
        self.seen().retries.push(session_id);
        self.send(AgentEvent::TextDelta {
            data: "Answered on the retry.".to_string(),
        })
        .await;
        self.send(AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        })
        .await;
        self.send(AgentEvent::TurnIdle).await;
    }

    async fn chat(&mut self, session_id: String, text: String) -> ControlFlow<()> {
        let mode = self
            .modes
            .get(&session_id)
            .map_or(self.script.mode(), String::as_str);
        let bypass = mode == "bypass";
        let turn = self.script.turn(&text);
        {
            let mut seen = self.seen();
            seen.chats.push(text.clone());
            seen.chat_sessions.push(session_id);
        }
        let Some(turn) = turn else {
            self.seen().unscripted.push(text.clone());
            panic!("a prompt with no turn: {text:?}");
        };
        self.play(turn, bypass).await
    }

    /// Play `turn`'s beats in order; a `Die` stops the agent.
    async fn play(&mut self, turn: Turn, bypass: bool) -> ControlFlow<()> {
        let mut beats: VecDeque<Beat> = turn.into_beats().into();
        while let Some(beat) = beats.pop_front() {
            match beat {
                Beat::Send(event) => self.send(*event).await,
                Beat::Ask(ask) => match self.ask(*ask, bypass).await {
                    Some(branch) => {
                        for beat in branch.into_beats().into_iter().rev() {
                            beats.push_front(beat);
                        }
                    }
                    None => return ControlFlow::Continue(()),
                },
                Beat::AwaitCancel => self.await_cancel().await,
                Beat::Hold(wait) => tokio::time::sleep(wait).await,
                Beat::Die => return ControlFlow::Break(()),
                Beat::Deafen => self.ops.close(),
            }
        }
        ControlFlow::Continue(())
    }

    /// Ask, and give the branch of the answer; `None` when the client
    /// followed a denial with its stop, which ended the turn.
    async fn ask(&mut self, ask: Ask, bypass: bool) -> Option<Turn> {
        if bypass {
            for event in ask.behind {
                self.send(event).await;
            }
            return Some(ask.allowed);
        }
        self.send(ask.request_event).await;
        for event in ask.behind {
            self.send(event).await;
        }
        let answer = loop {
            match self.ops.recv().await {
                Some(AgentOp::ApprovalResponse { answer, .. }) => break answer,
                Some(AgentOp::Cancel | AgentOp::CancelDenied) | None => break ApprovalAnswer::Deny,
                Some(_) => {}
            }
        };
        self.seen().approvals.push(answer);
        if answer != ApprovalAnswer::Deny {
            return Some(ask.allowed);
        }
        // A deny is followed by a stop, as the TUI sends it: the turn ends
        // cancelled, as the real agent ends it, with an error and then
        // `TurnIdle`. Without the stop the fake waits `STOP_AFTER_DENY`, then
        // plays the denied branch; a test that wants the stop counts
        // `stops_after_deny`.
        let next = tokio::time::timeout(STOP_AFTER_DENY, self.ops.recv()).await;
        if let Ok(Some(AgentOp::CancelDenied)) = next {
            self.seen().stops_after_deny += 1;
            for beat in Turn::stopped().into_beats() {
                if let Beat::Send(event) = beat {
                    self.send(*event).await;
                }
            }
            return None;
        }
        Some(ask.denied)
    }

    /// Wait for the client's stop; every other op is dropped.
    async fn await_cancel(&mut self) {
        while !matches!(
            self.ops.recv().await,
            Some(AgentOp::Cancel | AgentOp::CancelDenied) | None
        ) {}
        self.seen().cancels += 1;
    }
}
