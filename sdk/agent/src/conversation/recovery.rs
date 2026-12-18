//! The way back from an unfinished turn. When the session's last turn ended
//! incomplete, errored or cancelled, the next message resumes it, whatever
//! its words: the model no longer sees that turn's attempts (a small model
//! copies its own stalled text), but a short factual note built from the
//! journal (how it ended, the files it read) with the question restated. The
//! note tells a continuing message to make the call now and any other to be
//! answered, with a call only if it needs one. The first request requires a
//! tool call only when the message continues the old one ([`continues`]:
//! nothing, or one of a few words such as "continue", and no image); an
//! unrelated message gets the note and a free choice, since forcing a call for
//! a different question is the wrong start. A resumed turn that stops
//! incomplete again is the second strike: nothing resumes it on its own after
//! that. `/retry` runs the last question again from scratch instead.
//!
//! The journal says how the last turn ended and which runs worked on it; the
//! transcript holds the question's full text (every unfinished turn saves its
//! request with a marker).

use std::path::PathBuf;

use capabilities_core::history::{self, LastTurn, TurnEnding};
use capabilities_core::SessionLayout;
use model::{Message, Part, Role};

use crate::run::{IncompleteReason, Recovery};
use crate::AgentBundle;

/// How a turn starts from the conversation it continues.
pub(super) struct TurnPlan {
    /// What the model sees instead of the saved conversation, when that
    /// differs: the last question's attempts left out.
    pub(super) view: Option<Vec<Message>>,
    /// How the turn resumes the unfinished last turn, when it does.
    pub(super) recovery: Option<Recovery>,
}

/// A session's journal, where it is on disk.
pub(crate) struct Journal {
    workspace: PathBuf,
    layout: SessionLayout,
}

impl Journal {
    /// Where `session_id`'s journal is: `None` without a session, a memory
    /// capability or a workspace.
    fn at(bundle: &AgentBundle, session_id: &str) -> Option<Self> {
        let layout = bundle
            .session_memory()
            .filter(|_| !session_id.is_empty())
            .and_then(|memory| memory.layout(session_id))?;
        let workspace = bundle.workspace_dirs().first().cloned()?;
        Some(Self { workspace, layout })
    }

    /// Every event the session's journal holds; empty without a session, a
    /// memory capability, a workspace, or a readable journal.
    pub(super) async fn read(bundle: &AgentBundle, session_id: &str) -> Vec<history::HistoryEvent> {
        let Some(Self { workspace, layout }) = Self::at(bundle, session_id) else {
            return Vec::new();
        };
        tokio::task::spawn_blocking(move || history::read_events_nofollow(&workspace, &layout))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default()
    }

    /// Journal that the stop of `run_id` ended the background job running
    /// `command`, as the run's own teardown does when it sees the stop: a
    /// `TurnCancelled` line naming the job, which the marker and the note of
    /// the next turn read ([`history::stopped_job`]). A journal that cannot be
    /// written leaves the line out.
    pub(crate) async fn note_stopped_job(
        bundle: &AgentBundle,
        session_id: &str,
        run_id: &str,
        command: &str,
    ) {
        let Some(Self { workspace, layout }) = Self::at(bundle, session_id) else {
            return;
        };
        let mut event =
            history::HistoryEvent::new(session_id, run_id, 0, history::HistoryKind::TurnCancelled);
        event.summary = Some("turn cancelled before completion".to_string());
        event.command = Some(crate::run::truncate_job_command(command));
        event.status = Some(history::JOB_STOPPED.to_string());
        let _ = tokio::task::spawn_blocking(move || {
            if let Err(error) = history::append_event_nofollow(&workspace, &layout, &event) {
                tracing::warn!(error = %error, "failed to journal the job a stop ended");
            }
        })
        .await;
    }
}

impl TurnPlan {
    /// How a turn in `session_id` starts over `history`. A retry leaves the
    /// last question's attempts out and resumes nothing; a message after an
    /// unfinished turn resumes it, unless recovery is spent.
    pub(super) async fn of(
        bundle: &AgentBundle,
        session_id: &str,
        history: &[Message],
        retry: bool,
        message: (&str, &[Part]),
    ) -> TurnPlan {
        let none = TurnPlan {
            view: None,
            recovery: None,
        };
        let journal = Journal::read(bundle, session_id).await;
        let Some(turn) = history::last_turn(&journal) else {
            return none;
        };
        if retry {
            return TurnPlan {
                view: Some(without_runs(history, &turn.runs)),
                recovery: None,
            };
        }
        if !turn.is_unfinished() || turn.recovery_spent() {
            return none;
        }
        let Some((question, images)) = question_of(history, &turn) else {
            return none;
        };
        let Some(resumes) = turn.runs.last().cloned() else {
            return none;
        };
        // A turn that ended on a report was not cut off mid-step: the model
        // wrote what it found, and the next message goes on from that report
        // instead of being forced to start with a call.
        let report = report_of(history, &turn);
        // The stop that ended the job is the one that ended the turn: the
        // latest run's, and only a cancelled ending. An earlier run's stop
        // killed a job a later run may have started again.
        let stopped_job = if turn.ending == TurnEnding::Cancelled {
            history::stopped_job(&journal, std::slice::from_ref(&resumes))
        } else {
            None
        };
        let requires_call = continues(message.0, message.1) && report.is_none();
        TurnPlan {
            view: Some(without_runs(history, &turn.runs)),
            recovery: Some(Recovery {
                preamble: recovery_preamble(
                    &turn,
                    &history::run_digest(&journal, &turn.runs),
                    stopped_job,
                    &question,
                    requires_call,
                    report.as_deref(),
                ),
                question,
                resumes,
                runs: turn.runs.clone(),
                images,
                requires_call,
            }),
        }
    }
}

impl AgentBundle {
    /// The question `/retry` runs again in `session_id`, with its images:
    /// the last turn's question, or the last user message saved when the
    /// journal has no turn. `None` when there is nothing to retry.
    pub async fn retry_question(&self, session_id: &str) -> Option<(String, Vec<Part>)> {
        let history = self.load_history(session_id).await.ok()?;
        match history::last_turn(&Journal::read(self, session_id).await) {
            Some(turn) => question_of(&history, &turn),
            None => history
                .iter()
                .rev()
                .find(|message| message.role == Role::User)
                .map(split_message),
        }
    }
}

/// The words that only ask to go on with the unfinished turn, compared after
/// trimming, lowercasing and dropping trailing punctuation. The first is what
/// the frontends' resume affordances send ([`crate::input::ladder::RESUME_MESSAGE`]).
const CONTINUE_WORDS: [&str; 8] = [
    crate::input::ladder::RESUME_MESSAGE,
    "go on",
    "keep going",
    "carry on",
    "retry",
    "try again",
    "resume",
    "proceed",
];

/// Whether a message continues the unfinished turn rather than starting
/// another: it is empty, or it is only one of [`CONTINUE_WORDS`], and carries
/// no image. Any other message is a new one, whatever it is about.
fn continues(text: &str, images: &[Part]) -> bool {
    if !images.is_empty() {
        return false;
    }
    if text.trim().is_empty() {
        return true;
    }
    let words = text
        .trim()
        .trim_end_matches(|ch: char| ch.is_ascii_punctuation() || ch.is_whitespace())
        .to_lowercase();
    CONTINUE_WORDS.contains(&words.as_str())
}

/// The last turn's question in full, with its images: the user message its
/// first run saved, or the journal's summary when the transcript has none.
fn question_of(history: &[Message], turn: &LastTurn) -> Option<(String, Vec<Part>)> {
    let first = turn.runs.first()?;
    history
        .iter()
        .find(|message| message.role == Role::User && run_of(message) == Some(first.as_str()))
        .map(split_message)
        .or_else(|| turn.question.clone().map(|question| (question, Vec::new())))
        .filter(|(question, images)| !question.trim().is_empty() || !images.is_empty())
}

fn run_of(message: &Message) -> Option<&str> {
    message.run_id.as_deref()
}

/// A user message's text and its images.
fn split_message(message: &Message) -> (String, Vec<Part>) {
    let images = message
        .parts
        .iter()
        .filter(|part| matches!(part, Part::Image { .. }))
        .cloned()
        .collect();
    (message.text_content(), images)
}

/// The report the turn ended on, when its ending has one (the iteration limit, a
/// loop of refused calls): the text its last run saved as the answer, without
/// the marker that follows it. The view of the next turn leaves the turn's
/// messages out, so the note carries the report: the user read it, and the
/// model must too, or it answers "go on" without knowing what was found.
fn report_of(history: &[Message], turn: &LastTurn) -> Option<String> {
    let TurnEnding::Incomplete { summary } = &turn.ending else {
        return None;
    };
    let reason = IncompleteReason::parse(
        summary
            .split_once(": ")
            .map_or(summary, |(reason_word, _)| reason_word),
    )?;
    if !reason.has_report() {
        return None;
    }
    let last = turn.runs.last()?;
    let text = history
        .iter()
        .rev()
        .find(|message| message.role == Role::Assistant && run_of(message) == Some(last.as_str()))?
        .text_content();
    let report = text
        .split("<turn_incomplete")
        .next()
        .unwrap_or_default()
        .trim();
    (!report.is_empty()).then(|| report.to_string())
}

/// `history` without the messages any of `runs` saved.
fn without_runs(history: &[Message], runs: &[String]) -> Vec<Message> {
    history
        .iter()
        .filter(|message| !run_of(message).is_some_and(|run| runs.iter().any(|kept| kept == run)))
        .cloned()
        .collect()
}

/// What the model reads ahead of the user's message when a turn resumes the
/// unfinished one, as lulu's own note (`<lulu_notice kind="unfinished_turn">`):
/// how it ended, what it read, and the question, all inside the label. The
/// user's own words follow it, and the note says so last, after the question,
/// so the line nearest them is the one about them. A message
/// that continues the old turn (`requires_call`) is told to make the call now;
/// any other is told to answer the new message, with a call only if it needs
/// one, so the note does not push the model back into the old question.
fn recovery_preamble(
    turn: &LastTurn,
    digest: &history::RunDigest,
    stopped_job: Option<&str>,
    question: &str,
    requires_call: bool,
    report: Option<&str>,
) -> String {
    let read = if turn.inspected_files.is_empty() {
        "You had not read any files for it yet.".to_string()
    } else {
        format!(
            "Files you already read for it: {}.",
            turn.inspected_files
                .iter()
                .map(|path| format!("`{path}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let next = if report.is_some() {
        NEXT_AFTER_REPORT
    } else if requires_call {
        NEXT_WHEN_CONTINUING
    } else {
        NEXT_WHEN_NEW
    };
    let report = report.map_or_else(String::new, |report| {
        format!("The report you gave the user at the end of it (they have read it):\n{report}\n")
    });
    // What the run did before it stopped, from the journal: the aborted run
    // left no messages of its own, and this note is what the model sees of it.
    let did = if digest.lines.is_empty() {
        "\n\n".to_string()
    } else {
        format!(
            "\n\nWhat you did before it stopped, oldest first:\n{}\n\n",
            digest.list()
        )
    };
    let job = stopped_job.map_or_else(String::new, |command| {
        format!(" {}", super::stopped_job_sentence(command))
    });
    capabilities_core::lulu_notice(
        UNFINISHED_TURN_KIND,
        &format!(
            "Your last turn stopped before you finished it: {}.{job} {read}{did}\
             The question you were answering: {question}\n{report}\n{next}",
            how_it_ended(&turn.ending)
        ),
    )
}

/// The kind of the label on a resumed turn's note.
const UNFINISHED_TURN_KIND: &str = "unfinished_turn";

/// What the note tells the model to do next when the message continues the old
/// turn, and when it is a new message.
const NEXT_WHEN_CONTINUING: &str =
    "Do not announce your next step: make the tool call now, then answer.";
/// After a report: the message may ask to go on or be something else, and no
/// call is forced either way.
const NEXT_AFTER_REPORT: &str =
    "The user's message follows this note, after that report: answer it, building on what the \
     report says, and make a tool call only if it needs one.";
const NEXT_WHEN_NEW: &str =
    "The user's message follows this note and is new: answer it, and make a tool call only if it \
     needs one.";

/// How an unfinished turn ended, as a clause.
fn how_it_ended(ending: &TurnEnding) -> String {
    match ending {
        TurnEnding::Incomplete { summary } => {
            let (reason, promised) = summary.split_once(": ").unwrap_or((summary, ""));
            IncompleteReason::parse(reason).map_or_else(
                || format!("it ended incomplete ({summary})"),
                |reason| reason.detail(promised),
            )
        }
        TurnEnding::Errored { summary } => format!("it failed with an error ({summary})"),
        TurnEnding::Cancelled => "the user cancelled it".to_string(),
        TurnEnding::Completed | TurnEnding::Deferred => "it ended early".to_string(),
    }
}

/// The durable user message of a resumed turn: the user's own words and
/// images, under the ids the run stamped on the message it sent.
pub(super) fn own_words(sent: &Message, text: &str, images: Vec<Part>) -> Message {
    crate::present::text::user_message("", text, images)
        .stamped(sent.run_id.as_ref(), sent.conversation_id.as_ref())
}

#[cfg(test)]
mod tests;
