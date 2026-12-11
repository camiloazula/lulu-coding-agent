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
//! frontend's reducer alone.

use std::future::Future;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Instant;

use capabilities_core::{SessionLayout, SessionMemory, SessionState, TraceLine};
use model::ToolLabel;
use serde_json::Value;
use tokio::sync::mpsc;
use tokio::sync::mpsc::error::SendError;

use super::events::AgentEvent;
use super::ApprovalAnswer;
use crate::turn::trace::{RecordWriter, Recorded};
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
    /// named `label`, run with `args`, with `answer`: the recorder settles
    /// it as a frontend's reducer does.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn answered(
        &self,
        call_id: &str,
        tool: &str,
        label: &ToolLabel,
        args: &Value,
        answer: ApprovalAnswer,
    ) {
        let Some(recorder) = self.followed().and_then(|f| f.recorder.clone()) else {
            return;
        };
        let mut recorder = recorder.lock().unwrap_or_else(PoisonError::into_inner);
        recorder.transcript.answer_question(
            call_id,
            answer,
            Unstarted::new(tool.to_string(), label.clone(), args.clone()),
            Instant::now(),
        );
    }

    /// Record `event`, and when it ends a turn whose conversation was saved,
    /// write the turn's record, before it is sent on.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    async fn record(&self, event: &AgentEvent) {
        let followed = self
            .followed()
            .and_then(|f| Some((f.session.clone(), f.recorder.clone()?, f.memory.clone())));
        let Some((session, recorder, Some(memory))) = followed else {
            return;
        };
        let write = recorder
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observe(event, &session);
        if write == Write::Nothing {
            return;
        }
        // The record is written before the event goes on (a frontend that
        // opens the session at once finds the turn), but never holds it back
        // longer than this: a write that takes longer finishes on its own,
        // whole or not at all.
        let written = tokio::time::timeout(
            WRITE_WAIT,
            self::write(&session, &recorder, memory.as_ref(), write),
        )
        .await;
        if written.is_err() {
            tracing::warn!(session.id = %session, "the turn's trace took too long to keep; going on");
        }
    }
}

/// How long `TurnIdle` (or a change between turns) waits for the record.
const WRITE_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

/// What an event asks of the record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Write {
    Nothing,
    /// A turn whose conversation was saved ended.
    Turn,
    /// Something happened after the last turn written.
    After,
}

/// Write to `session`'s trace record what `write` asks of `recorder`,
/// reading what the record already holds the first time a turn is written.
async fn write(
    session: &str,
    recorder: &Mutex<Recorder>,
    memory: &dyn SessionMemory,
    write: Write,
) {
    let unread = write == Write::Turn
        && !recorder
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .writer
            .knows();
    if unread {
        let read = Recorded::read(&memory.load_trace(session).await);
        recorder
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .writer
            .know(&read);
    }
    let lines = {
        let mut recorder = recorder.lock().unwrap_or_else(PoisonError::into_inner);
        match write {
            Write::Turn => recorder.take_lines(),
            Write::After => {
                let Recorder {
                    transcript, writer, ..
                } = &mut *recorder;
                writer.after_lines(transcript)
            }
            Write::Nothing => Vec::new(),
        }
    };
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
            recorder: Some(Recorder::for_session(
                &state,
                bundle
                    .session_memory()
                    .and_then(|memory| memory.layout(session_id)),
            )),
            memory: bundle.session_memory(),
        };
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn begin(&self, run: &str, message: bool) {
        if let Some(recorder) = self.followed().and_then(|f| f.recorder.clone()) {
            recorder
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .begin(run, message);
        }
    }
}

/// One session's turns as the session layer saw them, and the writer that
/// tells its trace record of them.
pub(crate) struct Recorder {
    transcript: Transcript,
    writer: RecordWriter,
    /// The run of the turn that runs now, and whether its conversation was
    /// saved.
    open: Option<(String, bool)>,
}

impl Recorder {
    const OWNER: &'static str = "agent";
    const NAME: &'static str = "trace_recorder";

    fn new(layout: Option<SessionLayout>) -> Self {
        let mut transcript = Transcript::new();
        transcript.set_taken_cap(RECORDER_BLOCKS);
        Self {
            transcript,
            writer: RecordWriter::new(layout),
            open: None,
        }
    }

    /// The recorder of the session whose state is `state`, its spills laid
    /// out as `layout`.
    pub(crate) fn for_session(
        state: &SessionState,
        layout: Option<SessionLayout>,
    ) -> Arc<Mutex<Self>> {
        state.get_or_insert_with(Self::OWNER, Self::NAME, || Mutex::new(Self::new(layout)))
    }

    fn begin(&mut self, run: &str, message: bool) {
        self.transcript.begin_recorded(message, Instant::now());
        self.open = Some((run.to_string(), false));
    }

    /// Fold `event` in; what it asks of the record now.
    fn observe(&mut self, event: &AgentEvent, session: &str) -> Write {
        self.transcript.follow(Some(session), None);
        if let (AgentEvent::SessionSaved { session_id }, Some((_, saved))) = (event, &mut self.open)
        {
            *saved |= session_id == session;
        }
        self.transcript.apply(event);
        for block in self.transcript.take_pending() {
            self.transcript.mark_taken(block);
        }
        if matches!(event, AgentEvent::TurnIdle) {
            // A turn whose conversation was not saved keeps no record: the
            // transcript has no turn to show it under.
            if self.open.as_ref().is_some_and(|(_, saved)| *saved) {
                return Write::Turn;
            }
            self.open = None;
            return Write::Nothing;
        }
        // A change between turns is written as it happens, after the turn
        // it followed, so a session closed next keeps it.
        let between = self.open.is_none()
            && self.writer.has_written()
            && matches!(
                event,
                AgentEvent::ModelChanged { .. }
                    | AgentEvent::ToolsChanged { .. }
                    | AgentEvent::SessionSettingChanged { .. }
                    | AgentEvent::SessionSettingKept { .. }
                    | AgentEvent::Compacted { .. }
            );
        if between {
            Write::After
        } else {
            Write::Nothing
        }
    }

    /// The lines of the turn that just ended.
    fn take_lines(&mut self) -> Vec<TraceLine> {
        let Some((run, _)) = self.open.take() else {
            return Vec::new();
        };
        let turn = self.transcript.turn_count().saturating_sub(1);
        self.writer.turn_lines(&self.transcript, turn, &run)
    }
}
