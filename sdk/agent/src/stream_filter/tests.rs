use super::*;

#[test]
fn passes_plain_text() {
    let mut f = StreamFilter::new();
    assert_eq!(f.push("hello world"), "hello world");
    assert_eq!(f.flush(), "");
}

#[test]
fn strips_closed_thinking_block() {
    let mut f = StreamFilter::new();
    let out = f.push("before <thinking>secret</thinking> after");
    assert_eq!(out, "before  after");
}

#[test]
fn strips_split_across_deltas() {
    let mut f = StreamFilter::new();
    let a = f.push("Hello <thi");
    assert_eq!(a, "Hello ");
    let b = f.push("nking>secret</thinking> world");
    assert_eq!(b, " world");
}

#[test]
fn unclosed_opener_is_discarded() {
    let mut f = StreamFilter::new();
    let a = f.push("<thinking></thinking><tool_call>");
    assert_eq!(a, "");
    assert_eq!(f.flush(), "");
}

#[test]
fn case_insensitive() {
    let mut f = StreamFilter::new();
    let out = f.push("<THINKING>x</Thinking>tail");
    assert_eq!(out, "tail");
}

// A long unclosed suppress block streamed as many small deltas must stay
// fully suppressed and then release the trailing text once the closer
// finally arrives — even though each delta ends on a partial closer. This
// is the path that used to hold (and re-scan) the whole growing block every
// delta (O(n²)); it now drains incrementally, keeping only the partial-tag
// tail.
#[test]
fn long_unclosed_suppress_block_drains_incrementally_then_closes() {
    let mut f = StreamFilter::new();
    assert_eq!(f.push("visible <thinking>"), "visible ");
    for _ in 0..1000 {
        // Each delta ends mid-closer (`</thi`); none may leak.
        assert_eq!(f.push("secret reasoning </thi"), "");
    }
    // Closer completes; text after it is emitted normally.
    assert_eq!(f.push("nking> done"), " done");
    assert_eq!(f.flush(), "");
}

#[test]
fn keeps_leak_marker_filtering() {
    let mut f = StreamFilter::new();
    let out = f.push("ok [Calling tool foo] done");
    assert_eq!(out, "ok  done");
    assert!(f.had_leaked);
}

#[test]
fn holds_partial_leak_marker() {
    let mut f = StreamFilter::new();
    assert_eq!(f.push("ok [Calling"), "ok ");
    assert_eq!(f.push(" tool x] more"), " more");
}

// Regression: a weak model degenerating into a wall of bare `</thinking>`
// closers (no opener) must be stripped, not leaked to the screen.
#[test]
fn strips_orphan_closing_tags() {
    let mut f = StreamFilter::new();
    let out = f.push("</thinking></thinking> </thinking>");
    assert_eq!(out.trim(), "");
    assert_eq!(f.flush(), "");
}

#[test]
fn keeps_real_text_around_orphan_closer() {
    let mut f = StreamFilter::new();
    assert_eq!(f.push("Result: 42 </thinking> done"), "Result: 42  done");
}

#[test]
fn strips_orphan_closer_split_across_deltas() {
    let mut f = StreamFilter::new();
    assert_eq!(f.push("answer </think"), "answer ");
    assert_eq!(f.push("ing> more"), " more");
    assert_eq!(f.flush(), "");
}

#[test]
fn orphan_closer_is_case_insensitive_and_spaced() {
    let mut f = StreamFilter::new();
    assert_eq!(f.push("a </ Thinking > b"), "a  b");
}

// A dangling partial closer at flush time is meta — drop it.
#[test]
fn flush_drops_dangling_partial_closer() {
    let mut f = StreamFilter::new();
    assert_eq!(f.push("done </think"), "done ");
    assert_eq!(f.flush(), "");
}

// A `<function=…>…</function>` text tool-call block is hidden from the screen
// (the run loop recovers it into a real call separately).
#[test]
fn strips_function_xml_tool_call_block() {
    let mut f = StreamFilter::new();
    let out = f.push(
        "Let me search. <function=text_search><parameter=pattern>unwrap</parameter></function> ok",
    );
    assert_eq!(out, "Let me search.  ok");
}

// Orphan `</parameter>`/`</function>` closers (no opener) are stripped, not leaked.
#[test]
fn strips_orphan_function_closers() {
    let mut f = StreamFilter::new();
    assert_eq!(f.push("answer </parameter> </function>").trim(), "answer");
}

/// lulu's own turn markers are not the live stream's to remove: it has no
/// notion of code, so it would drop one a reply quotes from lulu's source and
/// swallow the rest of a reply at an unclosed mention. The sanitizer, which
/// skips code, removes them from the final answer.
#[test]
fn lulus_turn_markers_pass_through_the_live_stream() {
    let text =
        "The note is <turn_cancelled>stop</turn_cancelled>, and an unclosed <turn_errored goes on.";
    let mut f = StreamFilter::new();
    let out = format!("{}{}", f.push(text), f.flush());
    assert_eq!(out, text);
    assert!(!f.had_leaked);
}
