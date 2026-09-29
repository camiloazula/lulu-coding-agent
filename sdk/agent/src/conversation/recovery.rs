//! The way back from an unfinished turn. When the session's last turn ended
//! incomplete, errored or cancelled, the next message resumes it, whatever
//! its words: the model no longer sees that turn's attempts (a small model
//! copies its own stalled text), but a short factual note built from the
//! journal (how it ended, the files it read) with the question restated, and
//! its first request requires a tool call, unless the user stopped the turn
//! on a call they denied: then the note names that call, and the model owes
//! the user's reason an answer, not a call. A resumed turn that stops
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

    /// Journal that the user denied `tool(args)` and stopped run `run_id` on
    /// it, so the next message's resume names the call. Skipped where the
    /// journal is (no session, memory capability or workspace).
    pub(crate) async fn record_denied_call(
        &self,
        session_id: &str,
        run_id: &str,
        tool: &str,
        args: &serde_json::Value,
    ) {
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
        let event = history::denied_call_event(session_id, run_id, tool, args);
        let written = tokio::task::spawn_blocking(move || {
            history::append_event_nofollow(&workspace, &layout, &event)
        })
        .await;
        if let Ok(Err(error)) = written {
            tracing::warn!(error = %error, "failed to journal a denied call");
        }
    }

    /// How a turn in `session_id` starts over `history`. A retry leaves the
    /// last question's attempts out and resumes nothing; a message after an
    /// unfinished turn resumes it, unless recovery is spent.
    pub(super) async fn turn_plan(
        &self,
        session_id: &str,
        history: &[Message],
        retry: bool,
    ) -> TurnPlan {
        let none = TurnPlan {
            view: None,
            recovery: None,
        };
        let Some(turn) = history::last_turn(&self.journal(session_id).await) else {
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
        TurnPlan {
            view: Some(without_runs(history, &turn.runs)),
            recovery: Some(Recovery {
                preamble: recovery_preamble(&turn, &question),
                question,
                resumes,
                images,
                require_tool_call: turn.denied.is_none(),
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

/// `history` without the messages any of `runs` saved.
fn without_runs(history: &[Message], runs: &[String]) -> Vec<Message> {
    history
        .iter()
        .filter(|message| !run_of(message).is_some_and(|run| runs.iter().any(|r| r == run)))
        .cloned()
        .collect()
}

/// What the model reads ahead of the user's message when a turn resumes the
/// unfinished one: how it ended, what it read, and the question.
fn recovery_preamble(turn: &LastTurn, question: &str) -> String {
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
    // A turn the user stopped on a denied call waits on their reason: it
    // owes no tool call, and must not repeat the call.
    let (ended, next) = match &turn.denied {
        Some(call) => (
            format!("the user denied your {call} and stopped the turn to tell you why"),
            "Do not make that call again unless the user asks for it: do what they say \
             next, or answer.",
        ),
        None => (
            how_it_ended(&turn.ending),
            "Do not announce your next step: make the tool call now, then answer.",
        ),
    };
    format!(
        "<unfinished_turn>\nYour last turn stopped before you finished it: {ended}. {read} \
         {next}\n</unfinished_turn>\n\nThe question you were answering: {question}\n\nThe \
         user now says:"
    )
}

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
    Message::user_with_images(text.to_string(), images)
        .stamped(sent.run_id.as_ref(), sent.conversation_id.as_ref())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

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
            denied: None,
        }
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
            recovery_preamble(&stalled, "what if the acp needs to search the web?"),
            "<unfinished_turn>\nYour last turn stopped before you finished it: it said \
             \"Let me read the remaining crates:\" but made no tool call. Files you already \
             read for it: `crates/acp/Cargo.toml`, `crates/acp/src/lib.rs`. Do not announce \
             your next step: make the tool call now, then answer.\n</unfinished_turn>\n\n\
             The question you were answering: what if the acp needs to search the web?\n\n\
             The user now says:"
        );
        let errored = turn(
            &["r1"],
            TurnEnding::Errored {
                summary: "model server went away".into(),
            },
            &[],
        );
        let note = recovery_preamble(&errored, "q");
        assert!(
            note.contains("it failed with an error (model server went away)"),
            "{note}"
        );
        assert!(note.contains("You had not read any files for it yet."));
        let cancelled = turn(&["r1"], TurnEnding::Cancelled, &[]);
        assert!(recovery_preamble(&cancelled, "q").contains("the user cancelled it"));
        let unknown = turn(
            &["r1"],
            TurnEnding::Incomplete {
                summary: "future_reason".into(),
            },
            &[],
        );
        assert!(recovery_preamble(&unknown, "q").contains("it ended incomplete (future_reason)"));
    }

    /// A turn the user stopped on a denied call names the call and asks for no
    /// tool call: the user's reason comes first.
    #[test]
    fn the_note_names_a_denied_call_and_asks_for_no_call() {
        let mut denied = turn(&["r1"], TurnEnding::Cancelled, &[]);
        denied.denied = Some("`bash` call `rm -rf target`".into());
        let note = recovery_preamble(&denied, "clean up");
        assert!(
            note.contains(
                "the user denied your `bash` call `rm -rf target` and stopped the turn to tell \
                 you why"
            ),
            "{note}"
        );
        assert!(note.contains("Do not make that call again"), "{note}");
        assert!(!note.contains("make the tool call now"), "{note}");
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
