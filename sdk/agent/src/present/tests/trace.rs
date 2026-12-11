//! Tests of a turn's work line, the trace's tokens and a delivered call's row.

use super::{thought_for, tokens_in_out, waited};

/// A turn's work says its steps, its lines and its time, each only when it
/// has some, so a turn that edited nothing never reads `+0 −0`.
#[test]
fn a_turns_work_says_its_steps_its_lines_and_its_time() {
    use super::WorkFacts;
    assert_eq!(
        WorkFacts::new(3, 0, 0, Some(8_100)).text(),
        "3 steps · 8.1s"
    );
    assert_eq!(
        WorkFacts::new(5, 4, 2, Some(24_800)).text(),
        "5 steps · +4 −2 · 24.8s"
    );
    assert_eq!(WorkFacts::new(1, 0, 0, None).text(), "1 step");
    assert_eq!(WorkFacts::new(0, 0, 0, Some(900)).text(), "900ms");
    assert_eq!(WorkFacts::new(2, 0, 3, None).text(), "2 steps · +0 −3");
    let facts = WorkFacts::new(5, 4, 2, Some(24_800));
    assert_eq!(facts.steps.as_deref(), Some("5 steps"));
    assert_eq!(facts.lines, Some((4, 2)));
    assert_eq!(facts.time.as_deref(), Some("24.8s"));
    assert!(WorkFacts::new(0, 0, 0, None).is_empty());
    assert_eq!(WorkFacts::default().text(), "");
}

/// A trace says tokens as in → out, and a request's thought by its time.
#[test]
fn a_trace_says_tokens_in_to_out_and_a_thought_by_its_time() {
    assert_eq!(tokens_in_out(41_200, 1_100), "41k → 1.1k");
    assert_eq!(tokens_in_out(9_400, 96), "9.4k → 96");
    assert_eq!(tokens_in_out(900, 0), "900 → 0");
    assert_eq!(thought_for(4_200), "thought 4.2s");
    assert_eq!(super::called_tools(1), "Called 1 tool");
    assert_eq!(super::called_tools(3), "Called 3 tools");
    assert_eq!(waited(1, 3_100), "3.1s");
    assert_eq!(waited(6, 12_400), "6 waits · 12.4s");
}

/// A call a broken stream delivered is one row: its name, the first line of
/// its arguments and their size. No arguments is said only when none arrived;
/// arguments that arrived and were not kept say so, never `no arguments`.
#[test]
fn a_delivered_call_says_no_arguments_only_when_none_arrived() {
    use super::{broken_call, reported_none, tokens_in_only};
    assert_eq!(
        broken_call("NAME", r#"{"KEY": "VALUE"}"#, 16),
        r#"NAME {"KEY": "VALUE"} · 16 bytes"#
    );
    assert_eq!(broken_call("NAME", "", 0), "NAME · no arguments");
    assert_eq!(
        broken_call("write", "", 5_000),
        "write · 5000 bytes · arguments not kept"
    );
    let long = broken_call("write", &"x".repeat(200), 200);
    assert!(long.contains('…') && long.len() < 120, "{long}");
    assert_eq!(reported_none(1), "1 request reported none");
    assert_eq!(reported_none(2), "2 requests reported none");
    assert_eq!(tokens_in_only(41_000), "41k in");
}
