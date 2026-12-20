//! A call quoted in an answer: written as parsed, put back where it arrived or at the end.

use super::*;
use crate::run::stream::StreamedCall;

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
        result: Err(RunError::Model(model::ModelError::stream(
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
        watch: None,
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

/// A call that arrived inside a character's bytes goes back before it.
#[test]
fn a_call_inside_a_character_goes_back_before_it() {
    for (at, text) in [
        (2, "a<function=A></function>é b"),
        (3, "aé<function=A></function> b"),
    ] {
        let mut stream = outcome("aé b", &[(at, "A", "")]);
        restore_quoted_calls(&mut stream);
        assert_eq!(stream.text_buf, text, "{at}");
    }
    let mut stream = outcome("a😀 b", &[(3, "A", "")]);
    restore_quoted_calls(&mut stream);
    assert_eq!(stream.text_buf, "a<function=A></function>😀 b");
}
