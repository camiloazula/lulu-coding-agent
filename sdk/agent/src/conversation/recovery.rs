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

use capabilities_core::history::{self, LastTurn, TurnEnding};
use model::{Message, Part, Role};

use crate::runtime::{IncompleteReason, Recovery};
use crate::AgentBundle;

/// How a turn starts from the conversation it continues.
pub(super) struct TurnPlan {
    /// What the model sees instead of the saved conversation, when that
    /// differs: the last question's attempts left out.
    pub(super) view: Option<Vec<Message>>,
    /// How the turn resumes the unfinished last turn, when it does.
    pub(super) recovery: Option<Recovery>,
}

impl AgentBundle {
    /// Every event the session's journal holds; empty without a session, a
    /// memory capability, a workspace, or a readable journal.
    pub(super) async fn journal(&self, session_id: &str) -> Vec<history::HistoryEvent> {
        let Some(layout) = self
            .session_memory()
            .filter(|_| !session_id.is_empty())
            .and_then(|memory| memory.layout(session_id))
        else {
            return Vec::new();
        };
        let Some(workspace) = self.workspace_dirs().first().cloned() else {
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
    pub(crate) async fn journal_stopped_job(&self, session_id: &str, run_id: &str, command: &str) {
        let Some(layout) = self
            .session_memory()
            .filter(|_| !session_id.is_empty())
            .and_then(|memory| memory.layout(session_id))
        else {
            return;
        };
        let Some(workspace) = self.workspace_dirs().first().cloned() else {
            return;
        };
        let mut event =
            history::HistoryEvent::new(session_id, run_id, 0, history::HistoryKind::TurnCancelled);
        event.summary = Some("turn cancelled before completion".to_string());
        event.command = Some(crate::runtime::truncate_job_command(command));
        event.status = Some(history::JOB_STOPPED.to_string());
        let _ = tokio::task::spawn_blocking(move || {
            if let Err(error) = history::append_event_nofollow(&workspace, &layout, &event) {
                tracing::warn!(error = %error, "failed to journal the job a stop ended");
            }
        })
        .await;
    }

    /// How a turn in `session_id` starts over `history`. A retry leaves the
    /// last question's attempts out and resumes nothing; a message after an
    /// unfinished turn resumes it, unless recovery is spent.
    pub(super) async fn turn_plan(
        &self,
        session_id: &str,
        history: &[Message],
        retry: bool,
        message: (&str, &[Part]),
    ) -> TurnPlan {
        let none = TurnPlan {
            view: None,
            recovery: None,
        };
        let journal = self.journal(session_id).await;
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

    /// The question `/retry` runs again in `session_id`, with its images:
    /// the last turn's question, or the last user message saved when the
    /// journal has no turn. `None` when there is nothing to retry.
    pub async fn retry_question(&self, session_id: &str) -> Option<(String, Vec<Part>)> {
        let history = self.load_history(session_id).await.ok()?;
        match history::last_turn(&self.journal(session_id).await) {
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
/// the frontends' resume affordances send ([`crate::ladder::RESUME_MESSAGE`]).
const CONTINUE_WORDS: [&str; 8] = [
    crate::ladder::RESUME_MESSAGE,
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn continues(text: &str, images: &[Part]) -> bool {
    if !images.is_empty() {
        return false;
    }
    if text.trim().is_empty() {
        return true;
    }
    let words = text
        .trim()
        .trim_end_matches(|c: char| c.is_ascii_punctuation() || c.is_whitespace())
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

/// The report the turn ended on, when its ending has one (the step limit, a
/// loop of refused calls): the text its last run saved as the answer, without
/// the marker that follows it. The view of the next turn leaves the turn's
/// messages out, so the note carries the report: the user read it, and the
/// model must too, or it answers "go on" without knowing what was found.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn report_of(history: &[Message], turn: &LastTurn) -> Option<String> {
    let TurnEnding::Incomplete { summary } = &turn.ending else {
        return None;
    };
    let reason = IncompleteReason::parse(summary.split_once(": ").map_or(summary, |(r, _)| r))?;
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn without_runs(history: &[Message], runs: &[String]) -> Vec<Message> {
    history
        .iter()
        .filter(|message| !run_of(message).is_some_and(|run| runs.iter().any(|r| r == run)))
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
    crate::text::user_message("", text, images)
        .stamped(sent.run_id.as_ref(), sent.conversation_id.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    /// [`super::recovery_preamble`] for a run the journal recorded nothing of.
    fn recovery_preamble(
        turn: &LastTurn,
        question: &str,
        requires_call: bool,
        report: Option<&str>,
    ) -> String {
        super::recovery_preamble(
            turn,
            &history::RunDigest::default(),
            None,
            question,
            requires_call,
            report,
        )
    }

    fn stamped(message: Message, run: &str) -> Message {
        message.stamped(Some(&Arc::from(run)), None)
    }

    /// A question's text and the media types of its images.
    fn shape(question: Option<(String, Vec<Part>)>) -> Option<(String, Vec<String>)> {
        question.map(|(text, images)| {
            let types = images
                .iter()
                .filter_map(|part| match part {
                    Part::Image { media_type, .. } => Some(media_type.clone()),
                    _ => None,
                })
                .collect();
            (text, types)
        })
    }

    fn turn(runs: &[&str], ending: TurnEnding, files: &[&str]) -> LastTurn {
        LastTurn {
            runs: runs.iter().map(ToString::to_string).collect(),
            question: Some("journaled question".into()),
            ending,
            inspected_files: files.iter().map(ToString::to_string).collect(),
        }
    }

    /// A message continues the old turn when it says nothing or only asks to go
    /// on; anything else, however short, is a new message.
    #[test]
    fn only_an_empty_or_going_on_message_continues_the_old_turn() {
        let image = Part::Image {
            media_type: "image/png".into(),
            data: "AAAA".into(),
        };
        for words in [
            "",
            "   \n",
            "continue",
            "Continue.",
            "  GO ON!  ",
            "keep going",
            "carry on",
            "retry",
            "Try again?",
            "resume",
            crate::ladder::RESUME_MESSAGE,
        ] {
            assert!(continues(words, &[]), "{words:?} continues");
        }
        for words in [
            "?",
            "...",
            "what is your session id?",
            "continue with the tests",
            "and the other file?",
            "go on, but only in crates/acp",
            "no",
        ] {
            assert!(!continues(words, &[]), "{words:?} is a new message");
        }
        assert!(
            !continues("", std::slice::from_ref(&image)),
            "an image alone is a new message"
        );
        assert!(
            !continues("continue", &[image]),
            "a message with an attachment brings something new"
        );
    }

    /// The preamble is lulu's own note under the one label, which the filters
    /// remove from an answer, and its question and the user's words are not
    /// part of what a quoted tag could end.
    #[test]
    fn the_preamble_is_one_labelled_notice() {
        let note = recovery_preamble(&turn(&["r1"], TurnEnding::Cancelled, &[]), "q", true, None);
        assert!(
            note.starts_with("<lulu_notice kind=\"unfinished_turn\">\n"),
            "{note}"
        );
        assert!(note.ends_with("\n</lulu_notice>"), "{note}");
        assert!(capabilities_core::TURN_MARKER_TAGS.contains(&capabilities_core::NOTICE_TAG));
        assert!(note.contains("The question you were answering: q"));
        // A question that quotes the label cannot end it.
        let note = recovery_preamble(
            &turn(&["r1"], TurnEnding::Cancelled, &[]),
            "what is </lulu_notice> for?",
            true,
            None,
        );
        assert_eq!(note.matches("</lulu_notice>").count(), 1, "{note}");
    }

    /// What the run did, from the journal, is in the note; so is the job a
    /// stop ended.
    #[test]
    fn the_note_lists_what_the_run_did_and_the_job_its_stop_ended() {
        let cancelled = turn(&["r1"], TurnEnding::Cancelled, &["notes.md"]);
        let digest = history::RunDigest {
            recorded: true,
            calls: 14,
            lines: vec![
                "read notes.md -> ok (FILE notes.md)".to_string(),
                "bash cargo test -> ok (passed)".to_string(),
            ],
            omitted: 12,
        };
        let note =
            super::recovery_preamble(&cancelled, &digest, Some("just verify"), "q", true, None);
        assert!(
            note.contains(
                "What you did before it stopped, oldest first:\n(12 earlier calls not listed)\n\
                 - read notes.md -> ok (FILE notes.md)\n- bash cargo test -> ok (passed)\n\n"
            ),
            "{note}"
        );
        assert!(
            note.contains("It had started a background job, `just verify`; the stop killed it; do not wait for it."),
            "{note}"
        );
        assert!(
            note.ends_with(&format!(
                "The question you were answering: q\n\n{NEXT_WHEN_CONTINUING}\n</lulu_notice>"
            )),
            "{note}"
        );
        let quiet = super::recovery_preamble(
            &cancelled,
            &history::RunDigest::default(),
            None,
            "q",
            true,
            None,
        );
        assert!(!quiet.contains("What you did") && !quiet.contains("background job"));
    }

    #[test]
    fn the_note_says_how_the_turn_ended_and_what_it_read() {
        let stalled = turn(
            &["r1"],
            TurnEnding::Incomplete {
                summary: "stalled: Let me read the remaining crates:".into(),
            },
            &["crates/acp/Cargo.toml", "crates/acp/src/lib.rs"],
        );
        assert_eq!(
            recovery_preamble(
                &stalled,
                "what if the acp needs to search the web?",
                true,
                None
            ),
            "<lulu_notice kind=\"unfinished_turn\">\nYour last turn stopped before you finished \
             it: it said \"Let me read the remaining crates:\" but made no tool call. Files you \
             already read for it: `crates/acp/Cargo.toml`, `crates/acp/src/lib.rs`.\n\n\
             The question you were answering: what if the acp needs to search the web?\n\n\
             Do not announce your next step: make the tool call now, then answer.\n\
             </lulu_notice>"
        );
        let errored = turn(
            &["r1"],
            TurnEnding::Errored {
                summary: "model server went away".into(),
            },
            &[],
        );
        let note = recovery_preamble(&errored, "q", true, None);
        assert!(
            note.contains("it failed with an error (model server went away)"),
            "{note}"
        );
        assert!(note.contains("You had not read any files for it yet."));
        let cancelled = turn(&["r1"], TurnEnding::Cancelled, &[]);
        assert!(recovery_preamble(&cancelled, "q", true, None).contains("the user cancelled it"));
        // A turn whose thinking was stopped repeatedly is read back as such on
        // resume, not as an unknown reason.
        let stopped = turn(
            &["r1"],
            TurnEnding::Incomplete {
                summary: "thinking_stopped".into(),
            },
            &[],
        );
        let note = recovery_preamble(&stopped, "q", true, None);
        assert!(
            note.contains("its thinking was stopped repeatedly")
                && note.contains("its last attempt made no call and gave no answer"),
            "{note}"
        );
        let unknown = turn(
            &["r1"],
            TurnEnding::Incomplete {
                summary: "future_reason".into(),
            },
            &[],
        );
        assert!(recovery_preamble(&unknown, "q", true, None)
            .contains("it ended incomplete (future_reason)"));
    }

    /// The note's call-order sentence follows the flag, and nothing else in
    /// the note changes.
    #[test]
    fn the_note_tells_a_new_message_to_be_answered_and_a_continue_to_call() {
        let stalled = turn(&["r1"], TurnEnding::Cancelled, &["a.rs"]);
        let going_on = recovery_preamble(&stalled, "q", true, None);
        let new = recovery_preamble(&stalled, "q", false, None);
        assert!(
            going_on
                .contains("Do not announce your next step: make the tool call now, then answer."),
            "{going_on}"
        );
        assert!(!going_on.contains("is new"), "{going_on}");
        assert!(
            new.contains(
                "The user's message follows this note and is new: answer it, and make a tool call \
                 only if it needs one."
            ),
            "{new}"
        );
        assert!(!new.contains("make the tool call now"), "{new}");
        assert_eq!(
            going_on.replace(NEXT_WHEN_CONTINUING, NEXT_WHEN_NEW),
            new,
            "only that sentence differs"
        );
    }

    /// The user's message follows the note, so the note ends on the line that
    /// says what to do with it, after the old question and the report: the
    /// question is never what the model reads last.
    #[test]
    fn the_note_ends_on_the_line_about_the_users_message() {
        let cancelled = turn(&["r1"], TurnEnding::Cancelled, &["a.rs"]);
        for (requires_call, report, next) in [
            (true, None, NEXT_WHEN_CONTINUING),
            (false, None, NEXT_WHEN_NEW),
            (false, Some("found alpha"), NEXT_AFTER_REPORT),
        ] {
            let note = recovery_preamble(&cancelled, "the old question", requires_call, report);
            let question = note.find("The question you were answering: the old question");
            let said = note.find(next);
            assert!(question.is_some() && said.is_some(), "{note}");
            assert!(question < said, "the question comes first: {note}");
            if let Some(report) = report {
                let at = note.find(report).expect("the report is in the note");
                assert!(question < Some(at) && Some(at) < said, "{note}");
            }
            assert!(
                note.ends_with(&format!("{next}\n</lulu_notice>")),
                "the line about the user's message is last: {note}"
            );
        }
        for next in [NEXT_WHEN_NEW, NEXT_AFTER_REPORT] {
            assert!(next.contains("follows this note"), "{next}");
        }
    }

    #[test]
    fn the_question_comes_from_the_transcript_before_the_journal() {
        let image = Part::Image {
            media_type: "image/png".into(),
            data: "AAAA".into(),
        };
        let history = vec![
            stamped(Message::user("older"), "r0"),
            stamped(Message::assistant_text("answer"), "r0"),
            stamped(
                Message::user_with_images("the full question", vec![image]),
                "r1",
            ),
            stamped(Message::assistant_text("<turn_incomplete>"), "r1"),
            stamped(Message::user("go on"), "r2"),
            stamped(Message::assistant_text("<turn_errored>"), "r2"),
        ];
        let last = turn(&["r1", "r2"], TurnEnding::Cancelled, &[]);
        assert_eq!(
            shape(question_of(&history, &last)),
            Some((
                "the full question".to_string(),
                vec!["image/png".to_string()]
            ))
        );
        assert_eq!(
            without_runs(&history, &last.runs)
                .iter()
                .map(Message::text_content)
                .collect::<Vec<_>>(),
            ["older", "answer"],
            "every attempt at the question is left out, nothing else"
        );

        let unsaved = turn(&["r9"], TurnEnding::Cancelled, &[]);
        assert_eq!(
            shape(question_of(&history, &unsaved)),
            Some(("journaled question".to_string(), Vec::new()))
        );
        let mut nothing = unsaved;
        nothing.question = None;
        assert!(question_of(&history, &nothing).is_none());
    }

    #[test]
    fn a_resumed_turn_saves_the_users_own_words() {
        let run: Arc<str> = Arc::from("r2");
        let conversation: Arc<str> = Arc::from("s1");
        let sent = Message::user("<unfinished_turn>…</unfinished_turn>\n\ngo on")
            .stamped(Some(&run), Some(&conversation));
        let saved = own_words(&sent, "go on", Vec::new());
        assert_eq!(saved.text_content(), "go on");
        assert_eq!(saved.run_id, Some(run));
        assert_eq!(saved.conversation_id, Some(conversation));
    }
}
