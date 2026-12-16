//! Tests of a step's row: its size, its meta, its output rows and its file change.

use capabilities_core::ToolIdentity;
use serde_json::json;

use super::{file_change, meta, output, size, with_meta, FileChange, OutputRow, StepSource};

/// The outcome's words are one: the trace's status says them as a sentence
/// and a step's meta slot in lower case, and the two cannot drift apart.
#[test]
fn a_held_step_says_the_same_words_in_the_trace_and_in_its_row() {
    assert_eq!(super::HELD_META, super::STEP_HELD.to_lowercase());
}

fn ok(data: serde_json::Value) -> String {
    json!({ "code": "ok", "data": data }).to_string()
}

fn call(tool: ToolIdentity) -> StepSource {
    StepSource::Call(Some(tool))
}

/// A step's size comes from its result's data; one of each is singular.
#[test]
fn a_steps_size_reads_its_results_data() {
    let cases = [
        (
            call(ToolIdentity::Read),
            false,
            json!({ "lines": 112 }),
            Some("112 lines"),
        ),
        (
            call(ToolIdentity::Read),
            false,
            json!({ "lines": 1 }),
            Some("1 line"),
        ),
        (
            call(ToolIdentity::TextSearch),
            false,
            json!({ "count": 4 }),
            Some("4 matches"),
        ),
        (
            call(ToolIdentity::AstSearch),
            false,
            json!({ "count": 1 }),
            Some("1 match"),
        ),
        (
            call(ToolIdentity::TextSearch),
            false,
            json!({ "count": 1, "truncated": true }),
            Some("1+ matches"),
        ),
        (
            call(ToolIdentity::Bash),
            true,
            json!({ "exit": 101 }),
            Some("exit 101"),
        ),
        (
            StepSource::Shell,
            true,
            json!({ "exit": 2 }),
            Some("exit 2"),
        ),
        (call(ToolIdentity::Bash), false, json!({ "exit": 0 }), None),
        (call(ToolIdentity::Read), true, json!({ "lines": 3 }), None),
        (StepSource::Call(None), false, json!({ "lines": 3 }), None),
    ];
    for (step, failed, data, shown) in cases {
        assert_eq!(size(step, failed, &ok(data)).as_deref(), shown, "{step:?}");
    }
    assert_eq!(size(call(ToolIdentity::Read), false, "not json"), None);
}

/// A failed run's row names the stage that failed: a search that exited 2
/// behind a last stage that passed is no `exit 0`; a broken pipe is nobody's
/// failure.
#[test]
fn a_failed_runs_row_names_the_stage_that_failed() {
    let bash = call(ToolIdentity::Bash);
    let cases = [
        (
            json!({ "exit": 0, "pipe_status": [2, 1, 1, 1, 0] }),
            Some("search failed (exit 2)"),
        ),
        // A search's 1 says it matched nothing: skipped for a real failure.
        (
            json!({ "exit": 0, "pipe_status": [1, 0, 2, 0] }),
            Some("search failed (exit 2)"),
        ),
        // The last stage failed too: the failing one is named, not the last.
        (
            json!({ "exit": 1, "pipe_status": [101, 1] }),
            Some("exit 101"),
        ),
        // Only 1s: the first of them.
        (json!({ "exit": 2, "pipe_status": [1, 2] }), Some("exit 2")),
        (
            json!({ "exit": 1, "pipe_status": [141, 1] }),
            Some("exit 1"),
        ),
        // Nothing but a broken pipe and a pass: the row stays as it was.
        (
            json!({ "exit": 0, "pipe_status": [141, 0] }),
            Some("exit 0"),
        ),
        (json!({ "exit": 101 }), Some("exit 101")),
        (json!({}), None),
    ];
    for (data, shown) in cases {
        assert_eq!(
            size(bash, true, &ok(data.clone())).as_deref(),
            shown,
            "{data}"
        );
    }
    // A run that did not fail has no size, stages or not.
    let passed = ok(json!({ "exit": 0, "pipe_status": [2, 0] }));
    assert_eq!(size(bash, false, &passed), None);
}

fn rows(texts: &[&str], error: bool) -> Vec<OutputRow> {
    texts
        .iter()
        .map(|text| OutputRow {
            text: (*text).to_string(),
            error,
        })
        .collect()
}

/// Only a failure has rows: a run's last 3 lines of output, else its error.
#[test]
fn a_failures_rows_say_why() {
    let run = json!({
        "code": "error",
        "error": "exit 101",
        "data": { "exit": 101, "output": "one\ntwo\n\nthree\nfour\n" },
    })
    .to_string();
    assert_eq!(
        output(call(ToolIdentity::Bash), true, &run),
        rows(&["two", "three", "four"], false)
    );
    assert_eq!(output(call(ToolIdentity::Bash), false, &run), []);

    let silent = json!({ "code": "error", "error": "a\nb\nc\nd" }).to_string();
    assert_eq!(
        output(call(ToolIdentity::Bash), true, &silent),
        rows(&["b", "c", "d"], true)
    );
    // Any other step shows its whole error; so does your own command.
    assert_eq!(
        output(call(ToolIdentity::Read), true, &silent),
        rows(&["a", "b", "c", "d"], true)
    );
    assert_eq!(
        output(StepSource::Shell, true, &silent),
        rows(&["a", "b", "c", "d"], true)
    );
    assert_eq!(
        output(StepSource::Call(None), true, "plain words"),
        rows(&["plain words"], true)
    );

    // Your own command keeps what it printed, blank lines too.
    let printed = json!({ "code": "ok", "summary": "x\n\ny" }).to_string();
    assert_eq!(
        output(StepSource::Shell, false, &printed),
        rows(&["x", "", "y"], false)
    );
}

#[test]
fn an_edit_or_a_write_reports_its_file_change() {
    let edited = ok(json!({ "path": "a.rs", "before": "1\n", "after": "2\n" }));
    assert_eq!(
        file_change(ToolIdentity::Edit, &edited),
        Some(FileChange {
            path: "a.rs".to_string(),
            before: Some("1\n".to_string()),
            after: "2\n".to_string(),
        })
    );
    let created = ok(json!({ "path": "b.rs", "created": true, "after": "new\n" }));
    assert_eq!(
        file_change(ToolIdentity::Write, &created).map(|change| change.before),
        Some(None)
    );
    let replaced = ok(json!({ "path": "b.rs", "before": "old\n", "after": "new\n" }));
    assert_eq!(
        file_change(ToolIdentity::Write, &replaced).and_then(|change| change.before),
        Some("old\n".to_string())
    );
    // A capture cut at its limit is `truncated`, so it has no diff.
    let cut = json!({
        "code": "truncated",
        "data": { "path": "a.rs", "before": "1", "after": "2", "truncated": true },
    });
    assert_eq!(file_change(ToolIdentity::Edit, &cut.to_string()), None);
    let failed =
        json!({ "code": "error", "data": { "path": "a.rs", "before": "1", "after": "2" } });
    assert_eq!(file_change(ToolIdentity::Edit, &failed.to_string()), None);
    assert_eq!(file_change(ToolIdentity::Read, &edited), None);
    // An edit without its before text has nothing to compare.
    let blind = ok(json!({ "path": "a.rs", "after": "2" }));
    assert_eq!(file_change(ToolIdentity::Edit, &blind), None);
}

/// A `write` of what the file already held is neither a diff nor a new empty
/// file, whatever its `after` leaves out: no frontend draws a change for it,
/// and its meta says `unchanged`. The value the three frontends read.
#[test]
fn a_write_that_changed_nothing_shows_as_unchanged_and_draws_no_diff() {
    let unchanged = ok(json!({
        "path": "a.rs", "bytes": 4, "line_count": 1, "created": false, "unchanged": true
    }));
    assert!(super::write_unchanged(&unchanged));
    assert_eq!(file_change(ToolIdentity::Write, &unchanged), None);
    assert_eq!(
        size(call(ToolIdentity::Write), false, &unchanged).as_deref(),
        Some("unchanged")
    );
    assert_eq!(
        meta(call(ToolIdentity::Write), false, &unchanged, Some(12)),
        "unchanged · 12ms"
    );
    // It creates nothing, so no frontend says `Create`; a write that did
    // change something, and every other tool, keep the call's own verb.
    assert_eq!(
        super::settled_verb("write", "Create", Some(&unchanged)),
        "Write"
    );
    assert_eq!(
        super::settled_verb("write", "Create", Some(&ok(json!({"path": "a.rs"})))),
        "Create"
    );
    assert_eq!(super::settled_verb("write", "Create", None), "Create");
    assert_eq!(
        super::settled_verb("read", "Read", Some(&unchanged)),
        "Read"
    );
    // Even a result that carries both texts is not a change when it says so.
    let both = ok(json!({
        "path": "a.rs", "before": "x\n", "after": "x\n", "unchanged": true
    }));
    assert_eq!(file_change(ToolIdentity::Write, &both), None);
    // A write that changed something is not it.
    let written = ok(json!({ "path": "a.rs", "created": true, "after": "new\n" }));
    assert!(!super::write_unchanged(&written));
    assert_eq!(size(call(ToolIdentity::Write), false, &written), None);
    assert!(!super::write_unchanged("not json"));
}

/// A step's meta is its size, then its time; a title carries it after the
/// step's words.
#[test]
fn a_steps_meta_is_its_size_then_its_time() {
    let read = ok(json!({ "lines": 112 }));
    assert_eq!(
        meta(call(ToolIdentity::Read), false, &read, Some(12)),
        "112 lines · 12ms"
    );
    assert_eq!(
        meta(call(ToolIdentity::Read), false, &read, None),
        "112 lines"
    );
    assert_eq!(
        meta(StepSource::Call(None), false, &read, Some(2_100)),
        "2.1s"
    );
    assert_eq!(meta(StepSource::Call(None), false, "{}", None), "");
    assert_eq!(
        with_meta("Read src/main.rs", "112 lines · 12ms"),
        "Read src/main.rs · 112 lines · 12ms"
    );
    assert_eq!(with_meta("Map project", ""), "Map project");
}
