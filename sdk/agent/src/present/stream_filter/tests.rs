use super::*;

#[test]
fn passes_plain_text() {
    let mut filter = StreamFilter::new();
    assert_eq!(filter.push("hello world"), "hello world");
    assert_eq!(filter.flush(), "");
}

#[test]
fn strips_closed_thinking_block() {
    let mut filter = StreamFilter::new();
    let out = filter.push("before <thinking>secret</thinking> after");
    assert_eq!(out, "before  after");
}

#[test]
fn strips_split_across_deltas() {
    let mut filter = StreamFilter::new();
    let first = filter.push("Hello <thi");
    assert_eq!(first, "Hello ");
    let second = filter.push("nking>secret</thinking> world");
    assert_eq!(second, " world");
}

#[test]
fn unclosed_opener_is_discarded() {
    let mut filter = StreamFilter::new();
    let first = filter.push("<thinking></thinking><tool_call>");
    assert_eq!(first, "");
    assert_eq!(filter.flush(), "");
}

#[test]
fn case_insensitive() {
    let mut filter = StreamFilter::new();
    let out = filter.push("<THINKING>x</Thinking>tail");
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
    let mut filter = StreamFilter::new();
    assert_eq!(filter.push("visible <thinking>"), "visible ");
    for _ in 0..1000 {
        // Each delta ends mid-closer (`</thi`); none may leak.
        assert_eq!(filter.push("secret reasoning </thi"), "");
    }
    // Closer completes; text after it is emitted normally.
    assert_eq!(filter.push("nking> done"), " done");
    assert_eq!(filter.flush(), "");
}

#[test]
fn keeps_leak_marker_filtering() {
    let mut filter = StreamFilter::new();
    let out = filter.push("ok [Calling tool foo] done");
    assert_eq!(out, "ok  done");
    assert!(filter.had_leaked);
}

#[test]
fn holds_partial_leak_marker() {
    let mut filter = StreamFilter::new();
    assert_eq!(filter.push("ok [Calling"), "ok ");
    assert_eq!(filter.push(" tool x] more"), " more");
}

// Regression: a weak model degenerating into a wall of bare `</thinking>`
// closers (no opener) must be stripped, not leaked to the screen.
#[test]
fn strips_orphan_closing_tags() {
    let mut filter = StreamFilter::new();
    let out = filter.push("</thinking></thinking> </thinking>");
    assert_eq!(out.trim(), "");
    assert_eq!(filter.flush(), "");
}

#[test]
fn keeps_real_text_around_orphan_closer() {
    let mut filter = StreamFilter::new();
    assert_eq!(
        filter.push("Result: 42 </thinking> done"),
        "Result: 42  done"
    );
}

#[test]
fn strips_orphan_closer_split_across_deltas() {
    let mut filter = StreamFilter::new();
    assert_eq!(filter.push("answer </think"), "answer ");
    assert_eq!(filter.push("ing> more"), " more");
    assert_eq!(filter.flush(), "");
}

#[test]
fn orphan_closer_is_case_insensitive_and_spaced() {
    let mut filter = StreamFilter::new();
    assert_eq!(filter.push("a </ Thinking > b"), "a  b");
}

// A dangling partial closer at flush time is meta — drop it.
#[test]
fn flush_drops_dangling_partial_closer() {
    let mut filter = StreamFilter::new();
    assert_eq!(filter.push("done </think"), "done ");
    assert_eq!(filter.flush(), "");
}

// A `<function=…>…</function>` text tool-call block is hidden from the screen
// (the run loop recovers it into a real call separately).
#[test]
fn strips_function_xml_tool_call_block() {
    let mut filter = StreamFilter::new();
    let out = filter.push(
        "Let me search. <function=text_search><parameter=pattern>unwrap</parameter></function> ok",
    );
    assert_eq!(out, "Let me search.  ok");
}

// Orphan `</parameter>`/`</function>` closers (no opener) are stripped, not leaked.
#[test]
fn strips_orphan_function_closers() {
    let mut filter = StreamFilter::new();
    assert_eq!(
        filter.push("answer </parameter> </function>").trim(),
        "answer"
    );
}

mod bounded;
mod code_aware;
mod sanitizer_parity;
