//! What a stream that broke held, for the trace
//! (`docs/design/sessions.md`, "What a turn did is kept beside the
//! transcript"): the calls the server delivered before it broke, and its own
//! words about the error. A reply the run sends again is never recorded in the
//! conversation, so this is the only place it stays.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::AgentError;

/// The most bytes of a call's arguments kept (the record's bound for a
/// call's arguments).
const ARGS_BYTES: usize = 2048;
/// The most bytes of a tool's name and of the server's code kept.
const NAME_BYTES: usize = 128;
const CODE_BYTES: usize = 64;
/// The most calls a break keeps.
const CALLS: usize = 16;
/// The most characters of the server's message a break keeps.
const MESSAGE_CHARS: usize = 600;

/// `text`, redacted whole (so a secret a cut would split is never half
/// kept), then cut to at most `max` bytes on a character boundary.
fn scrubbed(text: &str, max: usize) -> String {
    let mut whole = text.to_string();
    redaction::scrub_text(&mut whole);
    if whole.len() > max {
        let mut end = max;
        while !whole.is_char_boundary(end) {
            end -= 1;
        }
        whole.truncate(end);
    }
    whole
}

/// A tool call the server delivered before the stream broke.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrokenCall {
    /// The tool it names, as the server sent it.
    pub name: String,
    /// The first bytes of the arguments as they arrived, whole or not.
    pub args: String,
    /// How many bytes of arguments arrived in all.
    pub bytes: usize,
}

/// What a broken stream held, sent with the end of its request
/// ([`super::RunEvent::RequestEnd`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StreamBreak {
    /// The server's own code for the error (oMLX's `invalid_tool_call`),
    /// when it sent one.
    pub code: Option<String>,
    /// The server's own message, or the decoder's when the stream simply
    /// ended in the middle of a call.
    pub message: String,
    /// The calls delivered before the break, in order.
    pub calls: Vec<BrokenCall>,
}

impl StreamBreak {
    /// What the stream held when it ended in `result`: `None` unless the
    /// stream broke during a tool call (`StreamErrorKind::Truncated`, or the
    /// server's `BrokenCall`).
    /// `order` is the calls' ids in the order they began, `starts` their
    /// names and `args` their arguments. Everything is redacted and bounded
    /// here: the server's words and the model's arguments are both data.
    pub(super) fn of(
        result: &Result<(), AgentError>,
        order: &[String],
        starts: &HashMap<String, String>,
        args: &HashMap<String, String>,
    ) -> Option<Self> {
        let Err(AgentError::Model(model::ModelError::Stream {
            kind: model::StreamErrorKind::Truncated | model::StreamErrorKind::BrokenCall,
            message,
            code,
            ..
        })) = result
        else {
            return None;
        };
        Some(Self::held(code.as_deref(), message, order, starts, args))
    }

    /// What a stream that ended for `code` (the server's own word for it, or the
    /// run's when it stopped the stream) and `message` had delivered. Bounded
    /// and redacted as a server's own words are.
    pub(super) fn held(
        code: Option<&str>,
        message: &str,
        order: &[String],
        starts: &HashMap<String, String>,
        args: &HashMap<String, String>,
    ) -> Self {
        let mut message = message.to_string();
        redaction::scrub_text(&mut message);
        if let Some((end, _)) = message.char_indices().nth(MESSAGE_CHARS) {
            message.truncate(end);
            message.push('…');
        }
        Self {
            code: code.map(|code| scrubbed(code, CODE_BYTES)),
            message,
            calls: order
                .iter()
                .filter_map(|id| {
                    let arguments = args.get(id).map_or("", String::as_str);
                    Some(BrokenCall {
                        name: scrubbed(starts.get(id)?, NAME_BYTES),
                        args: scrubbed(arguments, ARGS_BYTES),
                        bytes: arguments.len(),
                    })
                })
                .take(CALLS)
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    use super::*;

    fn truncated(message: &str, code: Option<&str>) -> Result<(), AgentError> {
        Err(AgentError::Model(
            model::ModelError::stream(model::StreamErrorKind::Truncated, message, true)
                .with_code(code),
        ))
    }

    #[test]
    fn only_a_truncated_stream_holds_a_break() {
        let order = vec!["a".to_string(), "b".to_string()];
        let starts = HashMap::from([
            ("a".to_string(), "NAME".to_string()),
            ("b".to_string(), "read".to_string()),
        ]);
        let args = HashMap::from([("a".to_string(), r#"{"KEY": "VALUE"}"#.to_string())]);
        let held = StreamBreak::of(
            &truncated("broke", Some("invalid_tool_call")),
            &order,
            &starts,
            &args,
        )
        .expect("a break");
        assert_eq!(held.code.as_deref(), Some("invalid_tool_call"));
        assert_eq!(held.message, "broke");
        assert_eq!(held.calls.len(), 2);
        assert_eq!(held.calls[0].name, "NAME");
        assert_eq!(held.calls[0].args, r#"{"KEY": "VALUE"}"#);
        assert_eq!(held.calls[0].bytes, 16);
        assert_eq!(held.calls[1].bytes, 0, "a call that sent no arguments");

        let provider: Result<(), AgentError> = Err(AgentError::Model(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "gone",
            false,
        )));
        assert_eq!(StreamBreak::of(&provider, &order, &starts, &args), None);
        assert_eq!(StreamBreak::of(&Ok(()), &order, &starts, &args), None);
    }

    #[test]
    fn long_arguments_are_cut_on_a_character_and_counted_whole() {
        let order = vec!["a".to_string()];
        let starts = HashMap::from([("a".to_string(), "write".to_string())]);
        let args = HashMap::from([("a".to_string(), "é".repeat(ARGS_BYTES))]);
        let held = StreamBreak::of(&truncated("broke", None), &order, &starts, &args).unwrap();
        assert!(held.calls[0].args.len() <= ARGS_BYTES);
        assert!(held.calls[0].args.chars().all(|c| c == 'é'));
        assert_eq!(held.calls[0].bytes, ARGS_BYTES * 2);
    }

    /// What the model sends and what the server says are data: bounded, and
    /// redacted before they are kept (a secret in the arguments, in the
    /// message, in the server's code or in a tool's name).
    #[test]
    fn what_a_break_keeps_is_redacted_and_bounded() {
        let key = format!("sk-proj-{}", "A1b2C3d4".repeat(6));
        let order = vec!["a".to_string()];
        let starts = HashMap::from([("a".to_string(), format!("{key}{}", "n".repeat(500)))]);
        let args = HashMap::from([("a".to_string(), format!(r#"{{"token": "{key}"}}"#))]);
        let held = StreamBreak::of(
            &truncated(&format!("bad call with {key}"), Some(&format!("{key}code"))),
            &order,
            &starts,
            &args,
        )
        .unwrap();
        let kept = serde_json::to_string(&held).unwrap();
        assert!(!kept.contains("A1b2C3d4"), "{kept}");
        assert!(held.calls[0].name.len() <= NAME_BYTES);
        assert!(held.code.as_deref().unwrap().len() <= CODE_BYTES);
        let long = "c".repeat(1000);
        let held = StreamBreak::of(&truncated("m", Some(&long)), &order, &starts, &args).unwrap();
        assert_eq!(held.code.unwrap().len(), CODE_BYTES);
    }
}
