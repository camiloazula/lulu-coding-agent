//! The script a protocol test gives the fake agent: the turn it plays for each prompt.

use super::fake_agent::FakeAgent;
use super::*;

/// What the agent does for the prompts one test sends.
pub(super) struct Script {
    /// The turn each prompt is answered with, every time it is sent.
    turns: Vec<(String, Turn)>,
    /// The permission mode a session runs at until it chooses one.
    default_mode: &'static str,
}

impl Script {
    /// No turn at all, every session at `manual`.
    pub(super) fn new() -> Self {
        Self {
            turns: Vec::new(),
            default_mode: "manual",
        }
    }

    /// `prompt` is answered with `turn`.
    pub(super) fn on(mut self, prompt: impl Into<String>, turn: Turn) -> Self {
        self.turns.push((prompt.into(), turn));
        self
    }

    /// A session that chose no mode runs at `mode`, the configured one.
    pub(super) fn default_mode(mut self, mode: &'static str) -> Self {
        self.default_mode = mode;
        self
    }

    /// The turn for `prompt`, if the test scripted one.
    pub(super) fn turn(&self, prompt: &str) -> Option<Turn> {
        self.turns
            .iter()
            .find(|(scripted, _)| scripted == prompt)
            .map(|(_, turn)| turn.clone())
    }

    pub(super) fn mode(&self) -> &'static str {
        self.default_mode
    }
}

/// The turn most tests share: "Let me run it.", a `bash` call that starts and
/// then needs approval (a model's call starts before it is asked about), its
/// result, a draft a capability sends back, the answer, done.
pub(super) fn approval_turn() -> Turn {
    let ask = Ask::new(bash_question("echo hi", Vec::new()));
    approval_turn_with(Turn::starts(&echo_hi()), ask)
}

/// [`approval_turn`] asking `ask`, with `before` sent between its text and its
/// question.
pub(super) fn approval_turn_with(before: Turn, ask: Ask) -> Turn {
    let ran = echo_hi().returning(r#"{"summary":"exit=0: hi"}"#);
    let denied = echo_hi().returning(r#"{"code":"error","error":"denied"}"#);
    let ask = ask.allowed(Turn::ends(&ran)).denied(Turn::ends(&denied));
    let rejected = AgentEvent::DraftRejected {
        capability: "grounding".to_string(),
        reason: "say what it printed\nquote the output".to_string(),
        draft_solid_bytes: None,
    };
    Turn::says("Let me ")
        .then(Turn::says("run it."))
        .then(before)
        .then(Turn::asks(ask))
        .then(Turn::says("It printed something."))
        .then(Turn::sends(rejected))
        .then(Turn::says("The command printed hi."))
        .done()
}

/// The call [`approval_turn`] runs.
pub(super) fn echo_hi() -> Call {
    Call::bash("echo hi", "call_1")
}

/// The question for `bash` running `command`, as approval 7 of `call_1`: the
/// session rule the command earns, and the gate's `findings`.
pub(super) fn bash_question(command: &str, findings: Vec<agent::model::RiskFinding>) -> AgentEvent {
    let args = json!({ "command": command });
    AgentEvent::ApprovalRequest {
        approval_id: 7,
        tool_name: "bash".to_string(),
        session_rule: SessionRule::for_call("bash", &args).map(|rule| rule.words().to_string()),
        label: agent::capabilities_core::tool_label("bash", &args),
        args,
        call_id: "call_1".to_string(),
        findings,
    }
}

/// One turn as the agent sends it: beats, played in order.
#[derive(Clone, Default)]
pub(super) struct Turn {
    beats: Vec<Beat>,
}

/// What the agent does next in a turn.
#[derive(Clone)]
pub(super) enum Beat {
    /// Send an event.
    Send(Box<AgentEvent>),
    /// Ask the client and go on with the branch of its answer.
    Ask(Box<Ask>),
    /// Wait for a `Cancel`, as a turn that works until it is stopped.
    AwaitCancel,
    /// Wait this long, as a run whose call waits on something.
    Hold(Duration),
    /// Go away: the agent's channels close.
    Die,
    /// Stop reading ops: what the server sends the agent fails, while its
    /// events still come.
    Deafen,
}

impl Turn {
    fn beat(beat: Beat) -> Self {
        Self { beats: vec![beat] }
    }

    /// Answer text.
    pub(super) fn says(text: &str) -> Self {
        Self::sends(AgentEvent::TextDelta {
            data: text.to_string(),
        })
    }

    /// A thought.
    pub(super) fn thinks(text: &str) -> Self {
        Self::sends(AgentEvent::ThinkingDelta {
            data: text.to_string(),
        })
    }

    /// Any event.
    pub(super) fn sends(event: AgentEvent) -> Self {
        Self::beat(Beat::Send(Box::new(event)))
    }

    /// A call that starts and ends.
    pub(super) fn calls(call: &Call) -> Self {
        Self::starts(call).then(Self::ends(call))
    }

    /// A call's start alone.
    pub(super) fn starts(call: &Call) -> Self {
        Self::sends(call.start())
    }

    /// A call's end alone.
    pub(super) fn ends(call: &Call) -> Self {
        Self::sends(call.end())
    }

    /// A question that waits for the client's answer.
    pub(super) fn asks(ask: Ask) -> Self {
        Self::beat(Beat::Ask(Box::new(ask)))
    }

    /// The turn stops before it finishes.
    pub(super) fn incomplete(ending: agent::TurnIncomplete) -> Self {
        Self::sends(AgentEvent::TurnIncomplete { ending })
    }

    /// The run fails from `source`.
    pub(super) fn fails(source: AgentErrorSource, message: &str) -> Self {
        Self::sends(AgentEvent::Error {
            source,
            message: message.to_string(),
        })
    }

    /// The turn was stopped: a cancel's error, then idle.
    pub(super) fn stopped() -> Self {
        Self::fails(AgentErrorSource::Cancel, "Cancelled").idle()
    }

    /// The turn waits for a `Cancel`.
    pub(super) fn awaits_cancel() -> Self {
        Self::beat(Beat::AwaitCancel)
    }

    /// The agent goes away: its channels close.
    pub(super) fn dies() -> Self {
        Self::beat(Beat::Die)
    }

    /// The agent stops reading its ops ([`Beat::Deafen`]).
    pub(super) fn deafens() -> Self {
        Self::beat(Beat::Deafen)
    }

    /// The turn waits `wait`.
    pub(super) fn holds(wait: Duration) -> Self {
        Self::beat(Beat::Hold(wait))
    }

    /// This turn, then `next`.
    pub(super) fn then(mut self, next: Turn) -> Self {
        self.beats.extend(next.beats);
        self
    }

    /// The turn's totals, then idle.
    pub(super) fn done(self) -> Self {
        self.then(Self::sends(AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        }))
        .idle()
    }

    /// The turn goes idle.
    pub(super) fn idle(self) -> Self {
        self.then(Self::sends(AgentEvent::TurnIdle))
    }

    pub(super) fn into_beats(self) -> Vec<Beat> {
        self.beats
    }
}

/// A question the run asks the client, and what it does for each answer.
///
/// The agent asks only a session not in `bypass`; in `bypass` it sends what
/// follows the question and goes on as allowed.
#[derive(Clone)]
pub(super) struct Ask {
    /// The `ApprovalRequest`.
    pub(super) request_event: AgentEvent,
    /// What reaches the client right behind the question, before it answers.
    /// No model call sends its start or a rewrite after its question now, but
    /// a frontend still reads that order (a test of it puts them here).
    pub(super) behind: Vec<AgentEvent>,
    pub(super) allowed: Turn,
    pub(super) denied: Turn,
}

impl Ask {
    /// `request_event`, with nothing behind it and nothing on either answer.
    pub(super) fn new(request_event: AgentEvent) -> Self {
        Self {
            request_event,
            behind: Vec::new(),
            allowed: Turn::default(),
            denied: Turn::default(),
        }
    }

    /// `event` reaches the client right behind the question.
    pub(super) fn behind(mut self, event: AgentEvent) -> Self {
        self.behind.push(event);
        self
    }

    /// What the run does when the call is allowed.
    pub(super) fn allowed(mut self, turn: Turn) -> Self {
        self.allowed = turn;
        self
    }

    /// What the run does when the call is denied.
    pub(super) fn denied(mut self, turn: Turn) -> Self {
        self.denied = turn;
        self
    }
}

/// A tool call in a scripted turn.
#[derive(Clone)]
pub(super) struct Call {
    tool: &'static str,
    args: serde_json::Value,
    id: String,
    result: String,
    held: Option<agent::Held>,
}

impl Call {
    /// `tool` called with `args` as `id`, ending with an empty result.
    pub(super) fn new(tool: &'static str, args: serde_json::Value, id: &str) -> Self {
        Self {
            tool,
            args,
            id: id.to_string(),
            result: "{}".to_string(),
            held: None,
        }
    }

    /// The call ends with `result`.
    pub(super) fn returning(mut self, result: &str) -> Self {
        self.result = result.to_string();
        self
    }

    /// The run held the call back.
    pub(super) fn held(mut self, held: agent::Held) -> Self {
        self.held = Some(held);
        self
    }

    /// `bash` running `command`.
    pub(super) fn bash(command: &str, id: &str) -> Self {
        Self::new("bash", json!({ "command": command }), id)
    }

    pub(super) fn start(&self) -> AgentEvent {
        AgentEvent::ToolStart {
            label: agent::capabilities_core::tool_label(self.tool, &self.args),
            name: self.tool.to_string(),
            args: self.args.clone(),
            call_id: self.id.clone(),
        }
    }

    pub(super) fn end(&self) -> AgentEvent {
        AgentEvent::ToolEnd {
            call_id: self.id.clone(),
            result: self.result.clone(),
            held: self.held,
        }
    }

    /// The question for this call, as approval `approval_id`, with no session
    /// rule and no findings.
    pub(super) fn request(&self, approval_id: u64) -> AgentEvent {
        AgentEvent::ApprovalRequest {
            approval_id,
            tool_name: self.tool.to_string(),
            label: agent::capabilities_core::tool_label(self.tool, &self.args),
            args: self.args.clone(),
            call_id: self.id.clone(),
            session_rule: None,
            findings: Vec::new(),
        }
    }
}

type Events = mpsc::Receiver<AgentEvent>;
/// A fake agent's ops, its events and what it saw.
type Fake = (mpsc::Sender<AgentOp>, Events, Arc<StdMutex<Seen>>);

/// A fake agent playing `script`, sent `prompt`.
async fn sent(script: Script, prompt: &str) -> Fake {
    let (ops, op_rx) = mpsc::channel(16);
    let (event_tx, events) = mpsc::channel(16);
    let seen = FakeAgent::spawn(script, op_rx, event_tx);
    let (session_id, text, images) = ("s".to_string(), prompt.to_string(), Vec::new());
    let chat = AgentOp::Chat {
        session_id,
        text,
        images,
    };
    ops.send(chat).await.unwrap();
    (ops, events, seen)
}

/// The next events, each named by its kind and what tells it apart, are `want`.
async fn expect(events: &mut Events, want: &str) {
    let mut named = Vec::new();
    for _ in want.split(", ") {
        named.push(match events.recv().await.expect("an event") {
            AgentEvent::TextDelta { data } => format!("says {data}"),
            AgentEvent::ThinkingDelta { data } => format!("thinks {data}"),
            AgentEvent::ToolStart { call_id, .. } => format!("start {call_id}"),
            AgentEvent::ToolEnd { call_id, .. } => format!("end {call_id}"),
            AgentEvent::ApprovalRequest { call_id, .. } => format!("asks {call_id}"),
            AgentEvent::Error { message, .. } => format!("error {message}"),
            other => format!("{other:?}").split(' ').next().unwrap().to_string(),
        });
    }
    assert_eq!(named.join(", "), want);
}

#[tokio::test]
async fn a_turn_plays_its_beats_in_order() {
    let turn = Turn::thinks("hmm").then(Turn::says("Hi"));
    let turn = turn.then(Turn::calls(&Call::bash("ls", "c1"))).done();
    let (_ops, mut events, _) = sent(Script::new().on("hi", turn), "hi").await;
    let want = "thinks hmm, says Hi, start c1, end c1, Done, TurnIdle";
    expect(&mut events, want).await;
}

#[tokio::test]
async fn an_ask_waits_and_takes_the_branch_of_the_answer() {
    use ApprovalAnswer::{AllowOnce, Deny};
    for (answer, branch) in [(AllowOnce, "says ran"), (Deny, "says no")] {
        let call = Call::bash("ls", "c1");
        let ask = Ask::new(call.request(7)).behind(call.start());
        let ask = ask.allowed(Turn::says("ran")).denied(Turn::says("no"));
        let (ops, mut events, seen) = sent(Script::new().on("run", Turn::asks(ask)), "run").await;
        expect(&mut events, "asks c1, start c1").await;
        let approval_id = 7;
        let response = AgentOp::ApprovalResponse {
            approval_id,
            answer,
        };
        ops.send(response).await.unwrap();
        expect(&mut events, branch).await;
        assert_eq!(seen.lock().unwrap().approvals, [answer]);
    }
}

#[tokio::test]
async fn a_cancel_ends_a_turn_that_waits() {
    let turn = Turn::says("Working.").then(Turn::awaits_cancel());
    let script = Script::new().on("work", turn.then(Turn::stopped()));
    let (ops, mut events, seen) = sent(script, "work").await;
    expect(&mut events, "says Working.").await;
    ops.send(AgentOp::Cancel).await.unwrap();
    expect(&mut events, "error Cancelled, TurnIdle").await;
    assert_eq!(seen.lock().unwrap().cancels, 1);
}
