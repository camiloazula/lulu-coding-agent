//! Code quoted in an answer (`docs/design/weak-model-guards.md`, "Code quoted
//! in an answer").
//!
//! A model that writes `<function=NAME>` in a markdown answer makes some
//! servers (oMLX) read the quote as a tool call: the tags leave the text, a
//! whole call arrives in the middle of the answer, the answer runs to its end,
//! and then the server says the call did not parse
//! ([`model::StreamErrorKind::BrokenCall`]). A call is real only when it names
//! a tool lulu has (one dispatch would run, loaded or not), so when no call
//! the server delivered does, the reply's text is the answer: it is kept, each
//! call put back in the text where it arrived, and nothing is sent again.
//! With no call delivered the text may as well be a real call's preamble (the
//! server keeps a broken call's text back), so that reply is sent once more
//! first, and is the answer only when the resend breaks the same way.

use std::fmt::Write as _;

use serde_json::Value;

use super::open_run::OpenRun;
use super::reply::Reply;
use super::stream::{StreamOutcome, StreamedCall};
use super::tool_dispatch::resolve_tool_name;
use super::tool_recovery::recover_tool_call;
use super::{AgentError, Deps, RECOVERED_CALL_LIMIT, TRUNCATED_RESEND_LIMIT};

/// lulu's rendering of a call the server parsed, in the form the quote had
/// (`<function=NAME><parameter=KEY>VALUE</parameter></function>`, not
/// necessarily the model's own bytes): one parameter per key of the arguments,
/// in the order they arrived (which relies on `serde_json`'s `preserve_order`,
/// on through `capabilities-core`). A string value is written as it is and any
/// other value as its JSON. Arguments that are not an object have no keys to
/// name, so they are written as they arrived, between the tags; none at all
/// leave the tags empty. A `<tool_call>` the server took out without
/// delivering a call leaves nothing to put back.
fn call_text(name: &str, arguments: &str) -> String {
    let mut text = format!("<function={name}>");
    let arguments = arguments.trim();
    match serde_json::from_str::<Value>(arguments) {
        Ok(Value::Object(keys)) => {
            for (key, value) in &keys {
                let value = match value {
                    Value::String(value) => value.clone(),
                    other => other.to_string(),
                };
                let _ = write!(text, "<parameter={key}>{value}</parameter>");
            }
        }
        _ => text.push_str(arguments),
    }
    text.push_str("</function>");
    text
}

/// Put each call `stream` delivered back into its text, where it arrived,
/// in [`call_text`]'s form, and read the stream as one that ended well: the
/// calls are gone and the reply is text alone. A call that began at the same
/// place as another keeps its order.
pub(super) fn restore_quoted_calls(stream: &mut StreamOutcome) {
    let mut restored = String::with_capacity(stream.text_buf.len());
    let mut taken = 0;
    for call in &stream.calls {
        let mut at = call.text_at.clamp(taken, stream.text_buf.len());
        while !stream.text_buf.is_char_boundary(at) {
            at -= 1;
        }
        restored.push_str(stream.text_buf.get(taken..at).unwrap_or_default());
        restored.push_str(&call_text(&call.name, &call.args));
        taken = at;
    }
    restored.push_str(stream.text_buf.get(taken..).unwrap_or_default());
    stream.text_buf = restored;
    stream.calls.clear();
    stream.result = Ok(());
}

/// Whether a call to `name` is a real one: it names a tool the run has
/// (one dispatch would run, loaded or not), after the alias resolution
/// dispatch applies.
pub(super) fn names_a_real_tool<D: Deps>(run: &OpenRun<'_, D>, name: &str) -> bool {
    let name = resolve_tool_name(run.runner, name);
    run.state.valid_tool_names.contains(name) || run.state.advertised.offers(name)
}

/// Whether `stream` ended in the server's broken-call error (never a
/// stream that just ended with a call open) after the model wrote text,
/// and none of the calls the server delivered names a tool lulu has: the
/// server took text for a call, and the text is the answer. A call to a
/// registered tool may be real, even one not loaded yet (a direct call
/// still runs it), and a reply with no text has no answer: both are sent
/// again. So is a reply with no call delivered, the first time: the server
/// keeps a broken real call's text back, and a preamble with nothing after
/// it looks the same. Once the resend is spent, the text is the answer.
pub(super) fn took_text_for_a_call<D: Deps>(run: &OpenRun<'_, D>, stream: &StreamOutcome) -> bool {
    let real = |name: &str| names_a_real_tool(run, name);
    matches!(
        &stream.result,
        Err(AgentError::Model(model::ModelError::Stream {
            kind: model::StreamErrorKind::BrokenCall,
            ..
        }))
    ) && !stream.text_buf.trim().is_empty()
        && stream.calls.iter().all(|call| !real(&call.name))
        && (!stream.calls.is_empty()
            || run.state.budgets.truncated_resends >= TRUNCATED_RESEND_LIMIT)
}

/// Tolerant text-tool-call recovery: a weak model sometimes emits a
/// tool call as TEXT (`<tool_call>{…}</tool_call>` or a fenced `json`
/// block) instead of via the tool-call API, which would otherwise
/// dead-end the turn. If this terminal turn has no real tool calls but
/// its text carries a call to a KNOWN tool, synthesize it into the
/// stream state so `build_assistant_message` records a proper `ToolCall`
/// part (kept paired with its result) and the normal dispatch path
/// runs. Bounded by `RECOVERED_CALL_LIMIT`.
/// Not for text with a quoted call put back in it (`quoted_call`):
/// the server took that for a call and it was not one, so it is
/// not recovered into one either.
pub(super) fn recover_text_call<D: Deps>(run: &mut OpenRun<'_, D>, mut reply: Reply) -> Reply {
    if reply.calls.is_empty()
        && !run.state.text_recovery.call_text_restored
        && run.state.text_recovery.recovered_calls < RECOVERED_CALL_LIMIT
    {
        if let Some((name, args)) = recover_tool_call(&reply.text, &run.state.valid_tool_names) {
            run.state.text_recovery.recovered_calls += 1;
            let id = format!("recovered-{}", run.state.text_recovery.recovered_calls);
            reply.calls.push(StreamedCall::whole(id, name, args));
        }
    }
    reply
}

#[cfg(test)]
mod tests {
    use super::super::stream::StreamedCall;
    use super::*;

    #[test]
    fn a_call_is_written_as_the_server_parsed_it() {
        assert_eq!(
            call_text("NAME", r#"{"KEY": "VALUE"}"#),
            "<function=NAME><parameter=KEY>VALUE</parameter></function>"
        );
        assert_eq!(
            call_text(
                "edit",
                r#"{"path": "a.rs", "count": 2, "all": true, "x": {"y": [1]}}"#
            ),
            "<function=edit><parameter=path>a.rs</parameter><parameter=count>2</parameter>\
             <parameter=all>true</parameter><parameter=x>{\"y\":[1]}</parameter></function>",
            "keys in the order they arrived, other values as JSON"
        );
    }

    #[test]
    fn arguments_that_are_not_an_object_are_written_as_they_arrived() {
        assert_eq!(call_text("NAME", ""), "<function=NAME></function>");
        assert_eq!(call_text("NAME", "{}"), "<function=NAME></function>");
        assert_eq!(
            call_text("NAME", r#"{"path": "no"#),
            r#"<function=NAME>{"path": "no</function>"#,
            "half-sent arguments"
        );
        assert_eq!(
            call_text("NAME", "[1, 2]"),
            "<function=NAME>[1, 2]</function>"
        );
    }

    fn outcome(text: &str, calls: &[(usize, &str, &str)]) -> StreamOutcome {
        let mut stream = StreamOutcome {
            result: Err(AgentError::Model(model::ModelError::stream(
                model::StreamErrorKind::BrokenCall,
                "broke",
                true,
            ))),
            text_buf: text.to_string(),
            think_blocks: Vec::new(),
            calls: Vec::new(),
            saw_done: false,
            usage_reported: false,
            last_stop: None,
            usage_delta: model::Usage::default(),
            stop: None,
            first_token: None,
        };
        for (n, (at, name, args)) in calls.iter().enumerate() {
            stream.calls.push(StreamedCall {
                text_at: *at,
                ..StreamedCall::whole(format!("c{n}"), (*name).to_string(), (*args).to_string())
            });
        }
        stream
    }

    #[test]
    fn each_call_goes_back_where_it_arrived() {
        let mut stream = outcome(
            "Quote `` and `` here, then é.",
            &[
                (7, "A", r#"{"k": "v"}"#),
                (7, "B", ""),
                (14, "C", r#"{"é": "ü"}"#),
            ],
        );
        restore_quoted_calls(&mut stream);
        assert_eq!(
            stream.text_buf,
            "Quote `<function=A><parameter=k>v</parameter></function><function=B></function>` \
             and `<function=C><parameter=é>ü</parameter></function>` here, then é."
        );
        assert!(stream.calls.is_empty());
        assert!(stream.result.is_ok());
    }

    #[test]
    fn a_position_that_is_not_a_place_in_the_text_puts_the_call_at_the_end() {
        let mut stream = outcome("é", &[(99, "A", "")]);
        restore_quoted_calls(&mut stream);
        assert_eq!(stream.text_buf, "é<function=A></function>");
    }
}
