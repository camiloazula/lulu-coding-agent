//! What a turn did, kept with the session (`docs/design/sessions.md`, "What
//! a turn did is kept beside the transcript").
//!
//! Every event the session layer sends a frontend passes an [`EventSink`],
//! which folds it into a reducer of its own for the session the turn runs in
//! (a [`Recorder`], kept in the session's state): the same
//! [`crate::turn::Transcript`] every frontend runs, so what it records is the
//! trace the frontend draws. When a turn whose conversation was saved ends,
//! its record is written through the memory capability before its
//! `TurnIdle` goes out, so a frontend that opens the session next finds it.
//! Nothing about the order or the timing of the events changes: the sink
//! sends each one as the sender it wraps would.
//!
//! What the session layer never sees is not recorded: a frontend's own
//! `!cmd`, and the window's own runs (a revert, a commit), which reach the
//! frontend's reducer alone (`docs/backlog.md`).

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use capabilities_core::{SessionMemory, SessionState, TraceLine};
use model::ToolLabel;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::SendError;

use super::events::AgentEvent;
use crate::sent::Version;
use crate::turn::trace::Recorded;
use crate::turn::{Transcript, Unstarted};
use crate::AgentBundle;

/// The most blocks a recorder keeps: far more than a turn makes.
const RECORDER_BLOCKS: usize = 20_000;

/// Where the session layer sends its events: a frontend's channel, through
/// a sink that records the turns ([`EventSink`]), or straight on (a test's
/// channel, which records nothing).
pub(crate) trait EventOut: Clone + Send + Sync + 'static {
    /// Send `event` on, as the channel does.
    fn send(
        &self,
        event: AgentEvent,
    ) -> impl Future<Output = Result<(), SendError<AgentEvent>>> + Send;

    /// This sender, as one a task can own.
    fn sink(&self) -> EventSink;

    /// The turns from here on are `session_id`'s.
    fn follow(&self, _session_id: &str, _bundle: &AgentBundle) {}

    /// A turn of run `run` begins, opened by your message or not.
    fn begin(&self, _run: &str, _message: bool) {}
}

impl EventOut for mpsc::Sender<AgentEvent> {
    fn send(
        &self,
        event: AgentEvent,
    ) -> impl Future<Output = Result<(), SendError<AgentEvent>>> + Send {
        mpsc::Sender::send(self, event)
    }

    fn sink(&self) -> EventSink {
        EventSink::from(self.clone())
    }
}

/// The session the sink records, its recorder and the memory it writes to.
#[derive(Default)]
struct Followed {
    session: String,
    recorder: Option<Arc<Mutex<Recorder>>>,
    memory: Option<Arc<dyn SessionMemory>>,
}

/// A frontend's event channel that records the turns it carries.
#[derive(Clone)]
pub(crate) struct EventSink {
    tx: mpsc::Sender<AgentEvent>,
    /// `None`: it records nothing.
    followed: Option<Arc<Mutex<Followed>>>,
}

impl From<mpsc::Sender<AgentEvent>> for EventSink {
    /// A sink that records nothing.
    fn from(tx: mpsc::Sender<AgentEvent>) -> Self {
        Self { tx, followed: None }
    }
}

impl EventSink {
    /// A sink over `tx` that records the turns of the session it follows.
    pub(crate) fn recording(tx: mpsc::Sender<AgentEvent>) -> Self {
        Self {
            tx,
            followed: Some(Arc::default()),
        }
    }

    fn followed(&self) -> Option<std::sync::MutexGuard<'_, Followed>> {
        self.followed
            .as_ref()
            .map(|followed| followed.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The person answered the question about call `call_id` of `tool`,
    /// named `label`, run with `args`: the recorder settles it as a
    /// frontend's reducer does.
    pub(crate) fn answered(
        &self,
        call_id: &str,
        tool: &str,
        label: &ToolLabel,
        args: &Value,
        allowed: bool,
    ) {
        let Some(recorder) = self.followed().and_then(|f| f.recorder.clone()) else {
            return;
        };
        let mut recorder = recorder.lock().unwrap_or_else(PoisonError::into_inner);
        recorder.transcript.answer_question(
            call_id,
            allowed,
            Unstarted::new(tool.to_string(), label.clone(), args.clone()),
            Instant::now(),
        );
    }

    /// Record `event`, and when it ends a turn whose conversation was saved,
    /// write the turn's record, before it is sent on.
    async fn record(&self, event: &AgentEvent) {
        let followed = self
            .followed()
            .and_then(|f| Some((f.session.clone(), f.recorder.clone()?, f.memory.clone())));
        if let Some((session, recorder, memory)) = followed {
            let ends = recorder
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .observe(event, &session);
            if let (true, Some(memory)) = (ends, memory) {
                write(&session, &recorder, memory.as_ref()).await;
            }
        }
    }
}

/// Write the turn `recorder` holds ended to `session`'s trace record,
/// reading what the record already holds the first time.
async fn write(session: &str, recorder: &Mutex<Recorder>, memory: &dyn SessionMemory) {
    let unread = recorder
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .written
        .is_none();
    if unread {
        let read = Recorded::read(&memory.load_trace(session).await);
        recorder
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .know(&read);
    }
    let lines = recorder
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take_lines();
    if lines.is_empty() {
        return;
    }
    if let Err(error) = memory.append_trace(session, lines).await {
        tracing::warn!(session.id = %session, %error, "could not keep the turn's trace");
    }
}

impl EventOut for EventSink {
    async fn send(&self, event: AgentEvent) -> Result<(), SendError<AgentEvent>> {
        self.record(&event).await;
        self.tx.send(event).await
    }

    fn sink(&self) -> EventSink {
        self.clone()
    }

    fn follow(&self, session_id: &str, bundle: &AgentBundle) {
        let Some(mut followed) = self.followed() else {
            return;
        };
        if session_id.is_empty() {
            *followed = Followed::default();
            return;
        }
        let state = bundle.session_context(session_id).session_state;
        *followed = Followed {
            session: session_id.to_string(),
            recorder: Some(Recorder::for_session(&state)),
            memory: bundle.session_memory(),
        };
    }

    fn begin(&self, run: &str, message: bool) {
        if let Some(recorder) = self.followed().and_then(|f| f.recorder.clone()) {
            recorder
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .begin(run, message);
        }
    }
}

/// One session's turns as the session layer saw them, and what of them its
/// trace record holds.
pub(crate) struct Recorder {
    transcript: Transcript,
    /// Each turn's run and lowest node id, once it is written.
    runs: Vec<Option<(String, u64)>>,
    /// The run of the turn that runs now, and whether its conversation was
    /// saved.
    open: Option<(String, bool)>,
    /// The versions the record holds; `None` until it is read.
    written: Option<HashSet<Version>>,
    /// The last turn the record held before this launch wrote any: what
    /// happens before this launch's first turn is placed after it.
    before: Option<(String, u64, u64)>,
    /// The last turn written here, and how many of the changes and asides
    /// placed after it the record holds.
    told: Option<(usize, (usize, usize))>,
}

impl Recorder {
    const OWNER: &'static str = "agent";
    const NAME: &'static str = "trace_recorder";

    fn new() -> Self {
        let mut transcript = Transcript::new();
        transcript.set_taken_cap(RECORDER_BLOCKS);
        Self {
            transcript,
            runs: Vec::new(),
            open: None,
            written: None,
            before: None,
            told: None,
        }
    }

    /// The recorder of the session whose state is `state`.
    pub(crate) fn for_session(state: &SessionState) -> Arc<Mutex<Self>> {
        state.get_or_insert_with(Self::OWNER, Self::NAME, || Mutex::new(Self::new()))
    }

    fn begin(&mut self, run: &str, message: bool) {
        self.transcript.begin_recorded(message, Instant::now());
        self.runs.push(None);
        self.open = Some((run.to_string(), false));
    }

    /// Fold `event` in; whether it ends a turn whose record is to be
    /// written now.
    fn observe(&mut self, event: &AgentEvent, session: &str) -> bool {
        self.transcript.follow(Some(session), None);
        if let (AgentEvent::SessionSaved { session_id }, Some((_, saved))) = (event, &mut self.open)
        {
            *saved |= session_id == session;
        }
        self.transcript.apply(event);
        for block in self.transcript.take_pending() {
            self.transcript.mark_taken(block);
        }
        if !matches!(event, AgentEvent::TurnIdle) {
            return false;
        }
        // A turn whose conversation was not saved keeps no record: the
        // transcript has no turn to show it under.
        if self.open.as_ref().is_some_and(|(_, saved)| *saved) {
            return true;
        }
        self.open = None;
        false
    }

    /// What the record already holds: its versions, and its last turn.
    fn know(&mut self, read: &Recorded) {
        self.written = Some(read.version_keys().collect());
        self.before = read.last_turn();
    }

    /// The lines of the turn that just ended: what happened after the turn
    /// before it, the versions it refers to that the record does not hold,
    /// and the turn.
    fn take_lines(&mut self) -> Vec<TraceLine> {
        let Some((run, _)) = self.open.take() else {
            return Vec::new();
        };
        let turn = self.transcript.turn_count().saturating_sub(1);
        let mut lines = Vec::new();
        if let Some(before) = self.before.take() {
            lines.extend(self.transcript.record_before(turn, &before));
        }
        if let Some((last, told)) = self.told {
            if let Some((run, _)) = self.runs.get(last).cloned().flatten() {
                if let Some((line, now)) = self.transcript.record_after(last, &run, told) {
                    lines.push(line);
                    self.told = Some((last, now));
                }
            }
        }
        let runs = self.runs.clone();
        let Some((line, refs, base)) = self
            .transcript
            .record_turn(turn, &run, &|at| runs.get(at).cloned().flatten())
        else {
            return lines;
        };
        let written = self.written.get_or_insert_with(HashSet::new);
        for version in refs {
            if written.insert(version) {
                lines.push(self.transcript.version_line(version));
            }
        }
        lines.push(line);
        if let Some(slot) = self.runs.get_mut(turn) {
            *slot = Some((run, base));
        }
        self.told = Some((turn, (0, 0)));
        lines
    }
}
