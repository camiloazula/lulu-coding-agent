//! What a stream that broke held, for the trace
//! (`docs/design/sessions.md`, "What a turn did is kept beside the
//! transcript"): the calls the server delivered before it broke, and its own
//! words about the error. A reply the run sends again is never recorded in the
//! conversation, so this is the only place it stays.

use serde::{Deserialize, Serialize};

use super::StreamedCall;
use crate::run::RunError;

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
/// ([`crate::run::RunEvent::RequestEnd`]).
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
    /// `calls` are the calls in the order they began. Everything is redacted
    /// and bounded here: the server's words and the model's arguments are
    /// both data.
    pub(in crate::run) fn of(
        result: &Result<(), RunError>,
        calls: &[StreamedCall],
    ) -> Option<Self> {
        let Err(RunError::Model(model::ModelError::Stream {
            kind: model::StreamErrorKind::Truncated | model::StreamErrorKind::BrokenCall,
            message,
            code,
            ..
        })) = result
        else {
            return None;
        };
        Some(Self::held(code.as_deref(), message, calls))
    }

    /// What a stream that ended for `code` (the server's own word for it, or the
    /// run's when it stopped the stream) and `message` had delivered. Bounded
    /// and redacted as a server's own words are.
    pub(super) fn held(code: Option<&str>, message: &str, calls: &[StreamedCall]) -> Self {
        let mut message = message.to_string();
        redaction::scrub_text(&mut message);
        if let Some((end, _)) = message.char_indices().nth(MESSAGE_CHARS) {
            message.truncate(end);
            message.push('…');
        }
        Self {
            code: code.map(|code| scrubbed(code, CODE_BYTES)),
            message,
            calls: calls
                .iter()
                .map(|call| BrokenCall {
                    name: scrubbed(&call.name, NAME_BYTES),
                    args: scrubbed(&call.args, ARGS_BYTES),
                    bytes: call.args.len(),
                })
                .take(CALLS)
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(id: &str, name: &str, args: &str) -> StreamedCall {
        StreamedCall::whole(id.into(), name.into(), args.into())
    }

    fn truncated(message: &str, code: Option<&str>) -> Result<(), RunError> {
        Err(RunError::Model(
            model::ModelError::stream(model::StreamErrorKind::Truncated, message, true)
                .with_code(code),
        ))
    }

    #[test]
    fn only_a_truncated_stream_holds_a_break() {
        let calls = [
            call("a", "NAME", r#"{"KEY": "VALUE"}"#),
            call("b", "read", ""),
        ];
        let held = StreamBreak::of(&truncated("broke", Some("invalid_tool_call")), &calls)
            .expect("a break");
        assert_eq!(held.code.as_deref(), Some("invalid_tool_call"));
        assert_eq!(held.message, "broke");
        assert_eq!(held.calls.len(), 2);
        assert_eq!(held.calls[0].name, "NAME");
        assert_eq!(held.calls[0].args, r#"{"KEY": "VALUE"}"#);
        assert_eq!(held.calls[0].bytes, 16);
        assert_eq!(held.calls[1].bytes, 0, "a call that sent no arguments");

        let provider: Result<(), RunError> = Err(RunError::Model(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "gone",
            false,
        )));
        assert_eq!(StreamBreak::of(&provider, &calls), None);
        assert_eq!(StreamBreak::of(&Ok(()), &calls), None);
    }

    #[test]
    fn long_arguments_are_cut_on_a_character_and_counted_whole() {
        let calls = [call("a", "write", &"é".repeat(ARGS_BYTES))];
        let held = StreamBreak::of(&truncated("broke", None), &calls).unwrap();
        assert!(held.calls[0].args.len() <= ARGS_BYTES);
        assert!(held.calls[0].args.chars().all(|ch| ch == 'é'));
        assert_eq!(held.calls[0].bytes, ARGS_BYTES * 2);
        let name = |character: &str| format!("{}{character}b", "a".repeat(NAME_BYTES - 1));
        let kept = ["é", "€", "😀"]
            .map(|character| StreamBreak::held(None, "m", &[call("a", &name(character), "")]));
        assert_eq!(
            kept.map(|held| held.calls[0].name.len()),
            [NAME_BYTES - 1; 3]
        );
    }

    /// What the model sends and what the server says are data: bounded, and
    /// redacted before they are kept (a secret in the arguments, in the
    /// message, in the server's code or in a tool's name).
    #[test]
    fn what_a_break_keeps_is_redacted_and_bounded() {
        let key = format!("sk-proj-{}", "A1b2C3d4".repeat(6));
        let calls = [call(
            "a",
            &format!("{key}{}", "n".repeat(500)),
            &format!(r#"{{"token": "{key}"}}"#),
        )];
        let held = StreamBreak::of(
            &truncated(&format!("bad call with {key}"), Some(&format!("{key}code"))),
            &calls,
        )
        .unwrap();
        let kept = serde_json::to_string(&held).unwrap();
        assert!(!kept.contains("A1b2C3d4"), "{kept}");
        assert!(held.calls[0].name.len() <= NAME_BYTES);
        assert!(held.code.as_deref().unwrap().len() <= CODE_BYTES);
        let long = "c".repeat(1000);
        let held = StreamBreak::of(&truncated("m", Some(&long)), &calls).unwrap();
        assert_eq!(held.code.unwrap().len(), CODE_BYTES);
    }
}
