//! What a stream that broke held, for the trace
//! (`docs/design/session-errors-plan.md`, fix 1): the calls the server
//! delivered before it broke, and its own words about the error. A reply the
//! run sends again is never recorded in the conversation, so this is the only
//! place it stays.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::AgentError;

/// The most bytes of a call's arguments kept at each end.
const ARGS_END_BYTES: usize = 1024;
/// The most calls a break keeps.
const CALLS: usize = 16;
/// The most characters of the server's message a break keeps.
const MESSAGE_CHARS: usize = 600;

/// A text kept at both ends, for a payload too long to keep whole.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ends {
    /// Its first bytes, all of it when it fits.
    pub head: String,
    /// Its last bytes; empty when `head` is the whole text.
    pub tail: String,
    /// How many bytes it had in all.
    pub bytes: usize,
}

impl Ends {
    /// `text`, redacted, kept up to [`ARGS_END_BYTES`] at each end. It is
    /// redacted whole before it is cut, so a secret the cut would split is
    /// never half kept.
    #[must_use]
    pub fn of(text: &str) -> Self {
        let mut whole = text.to_string();
        redaction::scrub_text(&mut whole);
        let bytes = whole.len();
        if bytes <= 2 * ARGS_END_BYTES {
            return Self {
                head: whole,
                tail: String::new(),
                bytes,
            };
        }
        let mut head = ARGS_END_BYTES;
        while !whole.is_char_boundary(head) {
            head -= 1;
        }
        let mut tail = bytes - ARGS_END_BYTES;
        while !whole.is_char_boundary(tail) {
            tail += 1;
        }
        Self {
            head: whole[..head].to_string(),
            tail: whole[tail..].to_string(),
            bytes,
        }
    }

    /// Whether the text was cut: [`Self::head`] and [`Self::tail`] are its
    /// two ends and the middle is gone.
    #[must_use]
    pub fn is_cut(&self) -> bool {
        !self.tail.is_empty()
    }
}

/// A tool call the server delivered before the stream broke.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrokenCall {
    /// The tool it names, as the server sent it.
    pub name: String,
    /// The arguments as they arrived, whole or not.
    pub args: Ends,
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
    /// stream broke during a tool call (`StreamErrorKind::Truncated`).
    /// `order` is the calls' ids in the order they began, `starts` their
    /// names and `args` their arguments.
    pub(super) fn of(
        result: &Result<(), AgentError>,
        order: &[String],
        starts: &HashMap<String, String>,
        args: &HashMap<String, String>,
    ) -> Option<Self> {
        let Err(AgentError::Model(model::ModelError::Stream {
            kind: model::StreamErrorKind::Truncated,
            message,
            code,
            ..
        })) = result
        else {
            return None;
        };
        let mut message = message.clone();
        redaction::scrub_text(&mut message);
        if let Some((end, _)) = message.char_indices().nth(MESSAGE_CHARS) {
            message.truncate(end);
            message.push('…');
        }
        Some(Self {
            code: code.clone(),
            message,
            calls: order
                .iter()
                .filter_map(|id| {
                    Some(BrokenCall {
                        name: starts.get(id)?.clone(),
                        args: Ends::of(args.get(id).map_or("", String::as_str)),
                    })
                })
                .take(CALLS)
                .collect(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_text_is_kept_whole_and_a_long_one_at_both_ends() {
        let short = Ends::of(r#"{"path": "no"#);
        assert_eq!(short.head, r#"{"path": "no"#);
        assert!(!short.is_cut());
        assert_eq!(short.bytes, 12);

        let long = format!("{}{}{}", "a".repeat(3000), "MIDDLE", "z".repeat(3000));
        let ends = Ends::of(&long);
        assert_eq!(ends.head, "a".repeat(ARGS_END_BYTES));
        assert_eq!(ends.tail, "z".repeat(ARGS_END_BYTES));
        assert_eq!(ends.bytes, 6006);
        assert!(ends.is_cut());
    }

    #[test]
    fn a_cut_never_splits_a_character() {
        let text = "é".repeat(ARGS_END_BYTES * 2);
        let ends = Ends::of(&text);
        assert!(ends.is_cut());
        assert!(ends.head.chars().all(|c| c == 'é'));
        assert!(ends.tail.chars().all(|c| c == 'é'));
    }

    #[test]
    fn only_a_truncated_stream_holds_a_break() {
        let order = vec!["a".to_string(), "b".to_string()];
        let starts = HashMap::from([
            ("a".to_string(), "NAME".to_string()),
            ("b".to_string(), "read".to_string()),
        ]);
        let args = HashMap::from([("a".to_string(), r#"{"KEY": "VALUE"}"#.to_string())]);
        let truncated: Result<(), AgentError> = Err(AgentError::Model(
            model::ModelError::stream(model::StreamErrorKind::Truncated, "broke", true)
                .with_code(Some("invalid_tool_call")),
        ));
        let held = StreamBreak::of(&truncated, &order, &starts, &args).expect("a break");
        assert_eq!(held.code.as_deref(), Some("invalid_tool_call"));
        assert_eq!(held.message, "broke");
        assert_eq!(held.calls.len(), 2);
        assert_eq!(held.calls[0].name, "NAME");
        assert_eq!(held.calls[0].args.head, r#"{"KEY": "VALUE"}"#);
        assert_eq!(held.calls[1].args.bytes, 0, "a call that sent no arguments");

        let provider: Result<(), AgentError> = Err(AgentError::Model(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "gone",
            false,
        )));
        assert_eq!(StreamBreak::of(&provider, &order, &starts, &args), None);
        assert_eq!(StreamBreak::of(&Ok(()), &order, &starts, &args), None);
    }
}
