use capabilities_core::budget::WindowPlan;
use capabilities_core::ToolIdentity;
use serde_json::json;

use super::{
    ago, allow_for_session, approx_tokens, context_used, duration, exact_tokens, file_change,
    footer, meta, model_fact_rows, model_fact_summary, models, output, since, size, thought_for,
    tokens, tokens_in_out, waited, with_meta, FileChange, OutputRow, Problem, Step, Way,
};

/// The outcome's words are one: the trace's status says them as a sentence
/// and a step's meta slot in lower case, and the two cannot drift apart.
#[test]
fn a_held_step_says_the_same_words_in_the_trace_and_in_its_row() {
    assert_eq!(super::HELD_META, super::STEP_HELD.to_lowercase());
}

#[test]
fn durations_read_in_milliseconds_seconds_then_minutes() {
    let cases = [
        (0, "0ms"),
        (12, "12ms"),
        (999, "999ms"),
        (1_000, "1s"),
        (1_234, "1.2s"),
        (1_299, "1.2s"),
        (6_200, "6.2s"),
        (14_000, "14s"),
        (59_999, "59.9s"),
        (60_000, "1m 00s"),
        (125_000, "2m 05s"),
        (125_999, "2m 05s"),
        (3_600_000, "60m 00s"),
    ];
    for (ms, shown) in cases {
        assert_eq!(duration(ms), shown, "{ms}ms");
    }
}

#[test]
fn token_counts_read_as_units_then_thousands_then_millions() {
    let cases = [
        (0, "0"),
        (312, "312"),
        (999, "999"),
        (1_000, "1k"),
        (1_850, "1.8k"),
        (9_999, "9.9k"),
        (10_000, "10k"),
        (38_400, "38k"),
        (999_999, "999k"),
        (1_000_000, "1M"),
        (1_250_000, "1.2M"),
        (38_000_000, "38M"),
    ];
    for (n, shown) in cases {
        assert_eq!(tokens(n), shown, "{n}");
    }
}

/// The footer is the time, then the tokens in and out (§8).
#[test]
fn the_footer_reads_time_then_tokens_in_and_out() {
    assert_eq!(footer(5_400, 1_850, 312), "5.4s · 1.8k in · 312 out");
    assert_eq!(footer(800, 0, 0), "800ms");
}

/// The footer of a turn that ran steps says them and the lines its edits
/// changed before its time and tokens, its time once; one that ran none is
/// the footer as it was.
#[test]
fn a_footer_says_the_work_before_the_time_and_the_tokens() {
    use crate::turn::Tally;
    let work = |steps, added, removed| Tally {
        steps,
        added,
        removed,
    };
    assert_eq!(
        super::work_footer(work(6, 3, 3), 24_800, 6_100, 412),
        "6 steps · +3 −3 · 24.8s · 6.1k in · 412 out"
    );
    assert_eq!(
        super::work_footer(work(1, 0, 0), 5_400, 1_850, 312),
        "1 step · 5.4s · 1.8k in · 312 out"
    );
    assert_eq!(
        super::work_footer(Tally::default(), 5_400, 1_850, 312),
        footer(5_400, 1_850, 312)
    );
    assert_eq!(
        super::work_footer(work(2, 0, 0), 800, 0, 0),
        "2 steps · 800ms"
    );
}

/// What stands for the turns a loaded session does not print, and the load's
/// notice above them.
#[test]
fn a_loaded_session_says_its_earlier_turns_in_one_line() {
    assert_eq!(super::earlier_turns(1), "… 1 earlier turn");
    assert_eq!(super::earlier_turns(12), "… 12 earlier turns");
    assert_eq!(super::session_loaded("3fa2c1"), "Session loaded: 3fa2c1.");
}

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

fn ok(data: serde_json::Value) -> String {
    json!({ "code": "ok", "data": data }).to_string()
}

fn call(tool: ToolIdentity) -> Step {
    Step::Call(Some(tool))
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
        (Step::Shell, true, json!({ "exit": 2 }), Some("exit 2")),
        (call(ToolIdentity::Bash), false, json!({ "exit": 0 }), None),
        (call(ToolIdentity::Read), true, json!({ "lines": 3 }), None),
        (Step::Call(None), false, json!({ "lines": 3 }), None),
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
        output(Step::Shell, true, &silent),
        rows(&["a", "b", "c", "d"], true)
    );
    assert_eq!(
        output(Step::Call(None), true, "plain words"),
        rows(&["plain words"], true)
    );

    // Your own command keeps what it printed, blank lines too.
    let printed = json!({ "code": "ok", "summary": "x\n\ny" }).to_string();
    assert_eq!(
        output(Step::Shell, false, &printed),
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

/// The problem titles and their commands (§9.10), pinned: every frontend
/// says these words.
#[test]
fn each_problem_has_its_title_and_commands() {
    let shown: Vec<(&str, Vec<String>)> = Problem::ALL
        .iter()
        .map(|problem| {
            let hints = problem
                .hints()
                .iter()
                .map(|hint| format!("{} {}", hint.command, hint.words))
                .collect();
            (problem.title(), hints)
        })
        .collect();
    let hints = |words: &[&str]| words.iter().map(ToString::to_string).collect::<Vec<_>>();
    assert_eq!(
        shown,
        [
            (
                "Stopped before finishing",
                hints(&["/retry start over", "/model try another model"])
            ),
            (
                "Stopped again before finishing",
                hints(&["/retry start over", "/model try another model"])
            ),
            ("The turn failed", hints(&["/model change provider"])),
            (
                "The server ran out of memory",
                hints(&[
                    "/compact shrink the conversation",
                    "/model cap the context window"
                ])
            ),
            (
                "Lulu could not run the turn",
                hints(&["/model change provider"])
            ),
            ("The agent stopped unexpectedly", hints(&["/exit quit"])),
        ]
    );
}

/// An incomplete turn's problem is its strike, with the title its notice
/// starts with.
#[test]
fn an_incomplete_turn_is_its_strike() {
    for recovery_spent in [false, true] {
        let ending = crate::TurnIncomplete {
            reason: crate::IncompleteReason::Stalled,
            promised: String::new(),
            recovery_spent,
        };
        let problem = Problem::incomplete(&ending);
        assert_eq!(
            problem,
            Problem::Incomplete {
                again: recovery_spent
            }
        );
        assert_eq!(problem.title(), ending.title());
        assert!(ending.notice().starts_with(problem.title()));
    }
}

/// An approval's choices read as the question card's (§9.11).
#[test]
fn an_approvals_choices_are_the_question_cards_words() {
    assert_eq!(super::ALLOW_ONCE, "Allow once");
    assert_eq!(
        allow_for_session("cargo test"),
        "Allow cargo test for this session"
    );
    assert_eq!(super::DENY_AND_SAY_WHY, "Deny, and tell Lulu why");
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
    assert_eq!(meta(Step::Call(None), false, &read, Some(2_100)), "2.1s");
    assert_eq!(meta(Step::Call(None), false, "{}", None), "");
    assert_eq!(
        with_meta("Read src/main.rs", "112 lines · 12ms"),
        "Read src/main.rs · 112 lines · 12ms"
    );
    assert_eq!(with_meta("Map project", ""), "Map project");
}

/// A problem as plain text (§9.10): glyph and title, the cause as a
/// sentence, the way forward in commands; no resume on a second strike.
#[test]
fn a_problem_reads_as_glyph_title_cause_and_the_way_forward() {
    assert_eq!(
        Problem::Incomplete { again: false }
            .text("it said \"Let me read:\" but made no tool call", true),
        "▲ Stopped before finishing\nIt said \"Let me read:\" but made no tool call.\n\
         send a message to resume · /retry start over · /model try another model"
    );
    assert_eq!(
        Problem::Incomplete { again: true }.text("the reply was cut off", true),
        "▲ Stopped again before finishing\nThe reply was cut off.\n\
         /retry start over · /model try another model"
    );
    assert_eq!(
        Problem::Failed.text("model   unreachable", true),
        "✗ The turn failed\nModel unreachable.\n/retry try again · /model change provider"
    );
    assert_eq!(
        Problem::NotRun.text("no conversation", true),
        "✗ Lulu could not run the turn\nNo conversation.\n/model change provider"
    );
    assert_eq!(
        Problem::AgentGone.text("Restart it.", false),
        "✗ The agent stopped unexpectedly\nRestart it."
    );
    assert_eq!(Problem::Failed.text("", false), "✗ The turn failed");
}

#[test]
fn a_sentence_starts_upper_case_and_ends_with_a_stop() {
    assert_eq!(super::sentence("  it  broke "), "It broke.");
    assert_eq!(super::sentence("Done!"), "Done!");
    assert_eq!(super::sentence(" "), "");
}

/// A thinking cut-off's notice names what was thought and the limit applied, in
/// the shared token style.
#[test]
fn a_thinking_cut_off_reads_in_tokens() {
    assert_eq!(
        super::thinking_cut(2_500, 2_000, crate::ThinkingRecovery::ReasoningOff),
        "The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest \
         of this turn"
    );
    assert_eq!(
        super::thinking_cut(
            2_500,
            2_000,
            crate::ThinkingRecovery::SteppedDown { to: "high" }
        ),
        "The model thought for 2.5k tokens, past its 2k limit; lowered the effort to high for \
         the rest of this turn"
    );
}

/// Where there is no off switch to ask again with, the notice says the model
/// was told instead.
#[test]
fn a_thinking_stop_says_what_the_run_did_about_it() {
    use crate::ThinkingRecovery::{ReasoningOff, Told};
    assert_eq!(
        super::thinking_cut(2_500, 2_000, Told),
        "The model thought for 2.5k tokens, past its 2k limit; stopped it and told the model \
         to act or answer"
    );
    assert_eq!(
        super::thinking_repeat(1_200, 300, ReasoningOff),
        "The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the \
         loop; asked again without thinking"
    );
    // A loop-guard stop lowers the next request only, and says so.
    assert_eq!(
        super::thinking_repeat(
            1_200,
            300,
            crate::ThinkingRecovery::SteppedDown { to: "medium" }
        ),
        "The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the \
         loop; asked again at the medium effort"
    );
    assert_eq!(
        super::thinking_cut(2_500, 2_000, crate::ThinkingRecovery::Ended),
        "The model thought for 2.5k tokens, past its 2k limit; stopped it and ended the turn"
    );
    assert_eq!(
        super::thinking_repeat(1_200, 300, crate::ThinkingRecovery::Again),
        "The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the \
         loop; stopped it and asked again"
    );
    assert_eq!(
        super::thinking_repeat(1_200, 300, Told),
        "The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the \
         loop; stopped it and told the model to act or answer"
    );
}

/// The tail of a held reply is cut back to a character boundary, and more
/// than the text holds empties it.
#[test]
fn the_tail_of_a_held_reply_is_cut_on_a_character_boundary() {
    let mut text = String::from("abcdé");
    super::drop_tail(&mut text, 1);
    assert_eq!(text, "abcd", "the cut falls inside é, so é goes");
    super::drop_tail(&mut text, 2);
    assert_eq!(text, "ab");
    super::drop_tail(&mut text, 99);
    assert_eq!(text, "");
}

/// The draft is found by the text that is not whitespace, counted from the
/// end, so a frontend that trimmed blank lines (or lost none) lands on the
/// same place; the whitespace between the parts stays with the earlier one.
#[test]
fn a_draft_is_taken_off_the_end_by_its_solid_bytes() {
    assert_eq!(super::solid_bytes(" a\nbé\t"), 4, "é is two bytes");
    let mut text = String::from("Hello wor ld draft");
    let draft = super::take_draft(&mut text, super::solid_bytes("ld draft"));
    assert_eq!((text.as_str(), draft.as_str()), ("Hello wor ", "ld draft"));
    // The blank lines the frontend trimmed from the draft change nothing.
    let mut trimmed = String::from("First.\n\nSecond draft");
    let draft = super::take_draft(&mut trimmed, super::solid_bytes("\n\n\n\nSecond draft"));
    assert_eq!(
        (trimmed.as_str(), draft.as_str()),
        ("First.\n\n", "Second draft")
    );
    // A count that falls inside a character takes the whole character.
    let mut accented = String::from("ab éé");
    let draft = super::take_draft(&mut accented, 3);
    assert_eq!((accented.as_str(), draft.as_str()), ("ab ", "éé"));
}

/// A count the text cannot meet takes all of it; none takes none.
#[test]
fn a_draft_count_the_text_cannot_meet_takes_all_of_it() {
    let mut text = String::from("abc");
    assert_eq!(super::take_draft(&mut text, 0), "");
    assert_eq!(text, "abc");
    assert_eq!(super::take_draft(&mut text, 99), "abc");
    assert_eq!(text, "");
}

/// A repeating reply's notice words name how much of the loop was dropped,
/// in the shared token style.
#[test]
fn a_repeat_cut_reads_in_tokens() {
    assert_eq!(
        super::repeat_cut(600),
        "The reply began to repeat itself; it was stopped and about 600 tokens of the loop dropped"
    );
    assert_eq!(
        super::repeat_cut(2_500),
        "The reply began to repeat itself; it was stopped and about 2.5k tokens of the loop dropped"
    );
}

/// The notice words a compaction and a notice read as (§9.9).
#[test]
fn a_compaction_reads_as_its_notice() {
    assert_eq!(super::compacted(42, 6), "Compacted 42 messages → 6");
    assert_eq!(
        super::notice(&super::compacted(42, 6)),
        "→ Compacted 42 messages → 6"
    );
}

/// A setting's notices read as the TUI's (§9.9).
#[test]
fn a_settings_notices_say_where_the_change_goes() {
    use super::{for_this_session_only, saved_as_default, Setting};
    assert_eq!(
        for_this_session_only(Setting::Mode, "bypass", "model change"),
        "Permission mode is bypass for this session; not saved while waiting for model change"
    );
    assert_eq!(
        saved_as_default(Setting::Effort, "high", Some("openai")),
        "Saved as default: effort high for openai"
    );
    assert_eq!(
        saved_as_default(Setting::Mode, "auto", None),
        "Saved as default: permission mode auto"
    );
    assert_eq!(super::delete_session("3fa2c1"), "Delete session 3fa2c1");
}

/// A session another lulu process holds is said in one set of words, which
/// every memory failure of that kind takes; any other reads as it is.
#[test]
fn a_session_open_elsewhere_has_one_set_of_words() {
    use capabilities_core::MemoryError;
    assert_eq!(
        super::session_open_elsewhere(),
        "This session is open in another lulu window or editor."
    );
    assert_eq!(
        super::memory_failure(&MemoryError::Busy("s".into())),
        super::session_open_elsewhere()
    );
    assert_eq!(
        super::memory_failure(&MemoryError::NotFound("s".into())),
        "session not found: s"
    );
}

/// The aside's notice is its title and the question (§9.17).
#[test]
fn an_asides_notice_is_its_title_and_the_question() {
    assert_eq!(super::aside_notice("why?"), "Aside · why?");
    assert_eq!(
        super::notice(&super::aside_notice("why?")),
        "→ Aside · why?"
    );
}

/// Each error source is its problem; a cancel is a stop, not a problem.
#[test]
fn each_error_source_is_its_problem() {
    use crate::AgentErrorSource;
    assert_eq!(
        Problem::of_error(AgentErrorSource::Run),
        Some(Problem::Failed)
    );
    assert_eq!(
        Problem::of_error(AgentErrorSource::OutOfMemory),
        Some(Problem::OutOfMemory)
    );
    assert_eq!(
        Problem::of_error(AgentErrorSource::Agent),
        Some(Problem::NotRun)
    );
    assert_eq!(Problem::of_error(AgentErrorSource::Cancel), None);
}

#[test]
fn exact_tokens_group_their_thousands() {
    assert_eq!(exact_tokens(0), "0");
    assert_eq!(exact_tokens(999), "999");
    assert_eq!(exact_tokens(1_000), "1,000");
    assert_eq!(exact_tokens(262_144), "262,144");
    assert_eq!(exact_tokens(1_050_000), "1,050,000");
}

/// The facts read the same everywhere: the engine and how it was known,
/// each limit with its source, the budget, and the engine's own knob only
/// beside a window it reports.
#[test]
fn model_facts_read_as_rows() {
    use crate::model_facts::{EngineFound, ModelFacts};
    use model::{Engine, Limit, LimitSource, ModelLimits};
    let limits = ModelLimits {
        output_cap: Some(Limit::new(4_096, LimitSource::Configured)),
        ..ModelLimits::with_window(32_768, LimitSource::Engine)
    };
    let facts = ModelFacts {
        engine: EngineFound::Detected(Engine::Ollama),
        limits,
        input_budget: Some(26_214),
        plan: WindowPlan::compute(&limits, &model::EngineProfile::UNKNOWN),
        knob: Some("num_ctx"),
    };
    let rows: Vec<(String, String)> = model_fact_rows(&facts)
        .into_iter()
        .map(|row| (row.field, row.value))
        .collect();
    let row = |field: &str, value: &str| (field.to_string(), value.to_string());
    assert_eq!(
        rows,
        vec![
            row("Engine", "Ollama, detected"),
            row("Window", "32,768 tokens, reported by the engine"),
            row("Input limit", "unknown"),
            row("Output cap", "4,096 tokens, set in config"),
            row("Input budget", "26,214 tokens"),
            row("Reply room", "4,096 tokens"),
            row("Thinking allowance", "none beyond the reply room"),
            row(
                "Tool result cap",
                "4,000 characters each, more goes to a file"
            ),
            row("To raise the window", "num_ctx"),
        ]
    );
    let unknown = ModelFacts {
        engine: EngineFound::NotDetected,
        limits: ModelLimits::UNKNOWN,
        input_budget: None,
        plan: WindowPlan::compute(&ModelLimits::UNKNOWN, &model::EngineProfile::UNKNOWN),
        knob: None,
    };
    // Where the engine names the model's training maximum it has a row of
    // its own, before the knob, which keeps its words.
    let below = ModelLimits {
        training_max: Some(262_144),
        ..ModelLimits::with_window(32_768, LimitSource::Engine)
    };
    let facts_below = ModelFacts {
        limits: below,
        plan: WindowPlan::compute(&below, &model::EngineProfile::UNKNOWN),
        ..facts
    };
    let rows = model_fact_rows(&facts_below);
    let at = rows
        .iter()
        .position(|row| row.field == "Training maximum")
        .expect("a training maximum row");
    assert_eq!(rows[at].value, "262,144 tokens, named by the engine");
    assert_eq!(rows[at + 1].field, "To raise the window");
    assert_eq!(rows[at + 1].value, "num_ctx");
    let rows = model_fact_rows(&unknown);
    assert_eq!(rows.len(), 8, "no knob without an engine window");
    assert_eq!(rows[0].value, "not detected yet");
    assert_eq!(rows[4].value, "no limit while the window is unknown");
    assert_eq!(rows[5].field, "Reply room");
    assert_eq!(model_fact_summary(&facts), "Ollama · 32,768 tokens");
    assert_eq!(model_fact_summary(&unknown), "not detected yet · unknown");
}

/// A limit learned from a refusal for memory reads as the input limit with
/// its source, and the problem's cause says what lulu does with it.
#[test]
fn a_learned_memory_limit_reads_as_the_input_limit() {
    use crate::model_facts::{EngineFound, ModelFacts};
    use model::{Engine, Limit, LimitSource, ModelLimits};
    let limits = ModelLimits {
        input: Some(Limit::new(13_000, LimitSource::Memory)),
        ..ModelLimits::with_window(24_576, LimitSource::Configured)
    };
    let facts = ModelFacts {
        engine: EngineFound::Detected(Engine::Omlx),
        limits,
        input_budget: Some(13_000),
        plan: WindowPlan::compute(&limits, &model::EngineProfile::UNKNOWN),
        knob: None,
    };
    let input = model_fact_rows(&facts)
        .into_iter()
        .find(|row| row.field == "Input limit")
        .map(|row| row.value);
    assert_eq!(
        input.as_deref(),
        Some("13,000 tokens, learned from an out-of-memory refusal")
    );
    assert_eq!(
        super::memory_limit_learned(13_000),
        "lulu will keep requests under about 13k tokens for this model; set context_window in /model settings to keep it"
    );
}

/// `/mode`, `/effort` and `/profile` answer a value they do not know in one
/// sentence, the same in both clients.
#[test]
fn an_unknown_setting_names_its_choices() {
    assert_eq!(
        super::unknown_setting(
            super::Setting::Effort,
            "max",
            Some("openai"),
            &["low", "medium", "high"]
        ),
        "Unknown effort 'max' for openai. Use one of: low, medium, high"
    );
    assert_eq!(
        super::unknown_setting(super::Setting::Profile, "x", None, &["agents", "claude"]),
        "Unknown profile 'x'. Use one of: agents, claude"
    );
}

/// A folder under the home starts with `~`, a sandbox elsewhere is whole, and
/// an empty or relative "home" (`HOME=""`) shortens nothing.
#[test]
fn a_folder_is_named_with_a_tilde_under_the_real_home() {
    use std::path::Path;
    let home = Path::new("/Users/me");
    assert_eq!(
        super::folder(Path::new("/Users/me/.lulu"), Some(home)),
        "~/.lulu"
    );
    assert_eq!(super::folder(home, Some(home)), "~");
    assert_eq!(
        super::folder(Path::new("/tmp/agent-1"), Some(home)),
        "/tmp/agent-1"
    );
    assert_eq!(
        super::folder(Path::new("/tmp/agent-1"), None),
        "/tmp/agent-1"
    );
    assert_eq!(
        super::folder(Path::new(".lulu"), Some(Path::new(""))),
        ".lulu",
        "an empty home is no home"
    );
}

/// The Providers list and ACP's `/provider` say where a key comes from in the
/// same words: `API key from $NAME` while the variable is the key, the plain
/// words otherwise.
#[test]
fn a_summary_names_the_variable_its_key_comes_from() {
    use super::{ProviderKey, ProviderSummary};
    let summary = |key, key_variable: Option<&str>| ProviderSummary {
        name: model::ProviderName::new("Groq").unwrap(),
        protocol: "openai-compatible".to_string(),
        endpoint: "https://x.example/v1".to_string(),
        engine: "auto".to_string(),
        key,
        key_variable: key_variable.map(str::to_string),
    };
    assert_eq!(
        summary(ProviderKey::FromVariable, Some("GROQ_KEY")).key_words(),
        "API key from $GROQ_KEY"
    );
    assert_eq!(summary(ProviderKey::Set, None).key_words(), "API key set");
    assert_eq!(summary(ProviderKey::NotSet, None).key_words(), "no API key");
    assert_eq!(
        summary(ProviderKey::KeyringUnavailable, None).key_words(),
        "keyring unavailable"
    );
}

/// A provider whose `api_key_env` names a variable that is not set reads as it
/// does without one (the keyring or nothing), never as `from $NAME`.
#[test]
fn an_unset_variable_is_not_a_key_source_in_the_summary() {
    let mut cfg = config::Config::default();
    cfg.providers.insert(
        model::ProviderName::new("Groq").unwrap(),
        config::schema::ProviderConfig {
            protocol: Some(model::BackendProtocol::OpenAi),
            api_key_env: Some("LULU_TEST_VARIABLE_THAT_IS_NEVER_SET".to_string()),
            ..config::schema::ProviderConfig::default()
        },
    );
    let summaries = super::provider_summaries(&cfg);
    assert_eq!(summaries[0].key, super::ProviderKey::NotSet);
    assert_eq!(summaries[0].key_words(), "no API key");
    assert_eq!(summaries[0].key_variable, None);
}

/// A key that exists and is not used is named in the Providers list, the Model
/// tab's note and ACP's `/provider` alike (#310), whichever way it came about.
#[test]
fn a_summary_names_why_a_key_is_not_used() {
    use super::{KeyNotUsed, ProviderKey};
    let groq = model::ProviderName::new("Groq").unwrap();
    let mut cfg = config::Config::default();
    cfg.providers.insert(
        groq.clone(),
        config::schema::ProviderConfig {
            protocol: Some(model::BackendProtocol::OpenAi),
            ..config::schema::ProviderConfig::default()
        },
    );
    let words = |cfg: &config::Config| super::provider_summaries(cfg)[0].key_words();
    assert_eq!(words(&cfg), "no API key");
    assert_eq!(super::provider_key_words(&cfg, &groq), "no API key");

    cfg.refused_keys
        .insert(groq.clone(), config::credentials::KeyRefusal::OtherAddress);
    assert_eq!(
        super::provider_summaries(&cfg)[0].key,
        ProviderKey::NotUsed(KeyNotUsed::OtherAddress)
    );
    assert_eq!(words(&cfg), "key not used (entered for another address)");
    assert_eq!(
        super::provider_key_words(&cfg, &groq),
        "key not used (entered for another address)"
    );

    cfg.refused_keys.clear();
    cfg.set_resolved_key(&groq, Some("sk-fake".to_string().into()));
    cfg.providers.get_mut(&groq).unwrap().key_withheld = Some(config::schema::WithheldKey {
        file: "/work/.lulu/config.yaml".into(),
        changed: vec!["base_url"],
        had_key: true,
    });
    assert_eq!(words(&cfg), "key not used (project config)");
}

/// The connection test counts a server's models in the singular too.
#[test]
fn models_are_counted_in_the_singular_and_the_plural() {
    assert_eq!(models(0), "0 models");
    assert_eq!(models(1), "1 model");
    assert_eq!(models(12), "12 models");
}

#[test]
fn ages_round_down_to_the_unit_a_person_says() {
    assert_eq!(ago(0), "just now");
    assert_eq!(ago(59), "just now");
    assert_eq!(ago(60), "1m ago");
    assert_eq!(ago(3_599), "59m ago");
    assert_eq!(ago(2 * 3_600 + 59), "2h ago");
    assert_eq!(ago(86_400), "yesterday");
    assert_eq!(ago(3 * 86_400 + 5), "3 days ago");
}

#[test]
fn a_saved_timestamp_reads_as_an_age() {
    let now = chrono::DateTime::parse_from_rfc3339("2026-09-29T12:00:00Z")
        .unwrap()
        .with_timezone(&chrono::Utc);
    assert_eq!(
        since("2026-09-29T10:00:00Z", now).as_deref(),
        Some("2h ago")
    );
    assert_eq!(
        since("2026-09-28T11:00:00+00:00", now).as_deref(),
        Some("yesterday")
    );
    assert_eq!(
        since("2026-09-29T13:00:00Z", now).as_deref(),
        Some("just now"),
        "a clock ahead is not the future"
    );
    assert_eq!(since("not a time", now), None);
}

/// Both frontends' words, walked: every sentence starts with the reason, the
/// TUI's are exactly the words its screens were blessed with, and the app's
/// name no terminal key.
#[test]
fn a_key_not_used_has_its_words_for_each_frontend() {
    use super::{names_a_terminal_key, Frontend, KeyNotUsed};
    let reasons = [
        (
            KeyNotUsed::ProjectConfig,
            "No API key used: a project config changed where its key goes. ctrl+e for details.",
            "No API key used: a project config changed where its key goes.",
        ),
        (
            KeyNotUsed::OtherAddress,
            "No API key used: the saved key was entered for another address. ctrl+e to enter it again.",
            "No API key used: the saved key was entered for another address.",
        ),
        (
            KeyNotUsed::Unreadable,
            "No API key used: the saved key could not be read. ctrl+e to enter it again.",
            "No API key used: the saved key could not be read.",
        ),
        (
            KeyNotUsed::NewerLulu,
            "No API key used: the saved key was written by a newer lulu. Update lulu first.",
            "No API key used: the saved key was written by a newer lulu. Update lulu first.",
        ),
    ];
    // A reason added to `ALL` needs its words here, for both frontends.
    assert_eq!(reasons.len(), KeyNotUsed::ALL.len());
    for (reason, tui, app) in reasons {
        assert!(KeyNotUsed::ALL.contains(&reason), "{reason:?}");
        assert!(reason.line(Frontend::Tui).starts_with(reason.reason()));
        assert!(!names_a_terminal_key(reason.reason()), "{reason:?}");
        assert_eq!(reason.line(Frontend::Tui), tui, "{reason:?}");
        assert_eq!(reason.line(Frontend::App), app, "{reason:?}");
        assert!(
            !names_a_terminal_key(&reason.line(Frontend::App)),
            "{reason:?}"
        );
    }
    assert_eq!(Frontend::Tui.no_api_key(), "No API key: ctrl+e to add one.");
    assert_eq!(Frontend::App.no_api_key(), "No API key.");
}

/// The places a notice sends someone to: the TUI's tabs, and the app's popover
/// and Settings section. The TUI's words are the ones its tests pin.
#[test]
fn a_place_has_its_name_in_each_frontend() {
    use super::{names_a_terminal_key, Frontend};
    assert_eq!(Frontend::Tui.model_place(), "the Model tab");
    assert_eq!(Frontend::App.model_place(), "the Model popover");
    // A tab is a place, not a key, but the app has none: its words name neither.
    let words = Frontend::App.model_place();
    assert!(
        !names_a_terminal_key(words) && !words.contains("tab"),
        "{words}"
    );
}

#[test]
fn a_title_row_says_where_a_setting_is_kept() {
    assert_eq!(
        super::saved_scope("~/.lulu", false),
        "saved to ~/.lulu/config.yaml"
    );
    assert_eq!(
        super::saved_scope("~/.lulu", true),
        "saved to ~/.lulu/config.yaml · API keys in the OS keyring"
    );
}

#[test]
fn something_that_waits_for_the_turn_says_so() {
    assert_eq!(
        super::finish_turn_first("reloading MCP servers"),
        "Finish or cancel the current turn before reloading MCP servers."
    );
}

/// A button for every way the TUI offers: the redo where there is one, then
/// one for each command that is an action. The first is the one to press, so
/// it is the redo's whenever the problem has one, and the words cannot drift
/// from `redo()` and `hints()`.
#[test]
fn every_way_the_tui_offers_is_a_button() {
    for problem in Problem::ALL {
        let ways = problem.ways();
        let redo = ways
            .first()
            .filter(|way| matches!(way, Way::Resume | Way::TryAgain));
        assert_eq!(redo.is_some(), problem.redo().is_some(), "{problem:?}");
        let commands: Vec<&str> = ways.iter().filter_map(|way| way.command()).collect();
        let offered: Vec<&str> = problem
            .hints()
            .iter()
            .map(|hint| hint.command)
            .filter(|command| *command != "/exit")
            .collect();
        let mut wanted = commands.clone();
        // `/retry` as the redo of a failed run is not one of the hints.
        if matches!(redo, Some(Way::TryAgain)) {
            wanted.remove(0);
        }
        assert_eq!(wanted, offered, "{problem:?}");
    }
    assert_eq!(
        Problem::OutOfMemory
            .ways()
            .iter()
            .map(|way| way.label())
            .collect::<Vec<_>>(),
        [
            "Try again",
            "Compact the conversation",
            "Cap the context window…"
        ]
    );
    assert_eq!(
        Problem::Incomplete { again: false }
            .ways()
            .iter()
            .map(|way| way.label())
            .collect::<Vec<_>>(),
        ["Resume", "Start over", "Try another model…"]
    );
    assert!(Problem::AgentGone.ways().is_empty(), "nothing to press");
}

#[test]
fn copy_and_clear_say_the_same_words_in_every_frontend() {
    use crate::present::{
        copied_last_response, copy_failed, CLEARED_AGENT_GONE, CONVERSATION_CLEARED,
        NOTHING_TO_COPY,
    };
    assert_eq!(NOTHING_TO_COPY, "Nothing to copy yet.");
    assert_eq!(
        copied_last_response(12),
        "Copied last response to clipboard (12 chars)."
    );
    assert_eq!(copy_failed("no display"), "Copy failed: no display");
    assert_eq!(CONVERSATION_CLEARED, "Conversation cleared.");
    assert_eq!(
        CLEARED_AGENT_GONE,
        "The local view was cleared, but the agent is unavailable."
    );
}

#[test]
fn the_websearch_command_words() {
    assert_eq!(
        super::web_search_chosen("lulu-tavily"),
        "Web search uses lulu-tavily from the next turn."
    );
    assert_eq!(
        super::web_search_already("DuckDuckGo"),
        "Web search already uses DuckDuckGo."
    );
    assert_eq!(
        super::unknown_web_search(" brave ", &[]),
        "No web search choice is named brave: there is none."
    );
}

/// The context meter's card: one decimal below a hundred of a unit, `~` on
/// an estimate, the window after a slash, the used count alone when the
/// window is unknown.
#[test]
fn the_meter_card_reads_approximate_counts_of_the_window() {
    for (n, shown) in [
        (840, "~840"),
        (1_400, "~1.4K"),
        (7_000, "~7K"),
        (39_149, "~39.1K"),
        (99_999, "~99.9K"),
        (262_144, "~262K"),
        (1_250_000, "~1.2M"),
    ] {
        assert_eq!(approx_tokens(n), shown, "{n}");
    }
    assert_eq!(context_used(39_100, 262_144), "~39.1K / 262K");
    assert_eq!(context_used(39_100, 0), "~39.1K");
}

/// The context page's words: where a conversation compacts itself, what
/// compacting now does, the notes under the parts, and what each limit's
/// hint says blank gives.
#[test]
fn the_context_page_words_say_where_it_compacts_and_what_blank_gives() {
    use crate::model_facts::{EngineFound, ModelFacts};
    use crate::model_ops::settings::Field;
    use capabilities_core::CompactionEstimate;
    use model::{Limit, LimitSource, ModelLimits};

    let plan = WindowPlan::compute(
        &ModelLimits::with_window(262_144, LimitSource::Engine),
        &model::EngineProfile::UNKNOWN,
    );
    assert_eq!(
        super::compaction_trigger(&plan),
        format!(
            "Compacts itself at ~{}, {}% of the window",
            super::meter_tokens(plan.compact_trigger),
            plan.compact_trigger * 100 / 262_144
        )
    );
    let unknown = WindowPlan::compute(&ModelLimits::UNKNOWN, &model::EngineProfile::UNKNOWN);
    assert_eq!(
        super::compaction_trigger(&unknown),
        "Compacts itself once the window is known"
    );
    assert_eq!(
        super::compaction_preview(&CompactionEstimate {
            folded_messages: 9,
            folded_turns: 4,
            folded_tokens: 12_300,
            summary_tokens: 1_200,
        }),
        "Folds 4 turns (~12.3K) into a summary of ~1.2K and frees ~11.1K"
    );
    assert_eq!(super::turns_carried(1), "1 turn");
    assert_eq!(super::turns_carried(3), "3 turns");
    assert_eq!(
        super::workspace_share(300),
        "~300 of it is the project and skills"
    );
    assert_eq!(
        super::limit_words(Some(Limit::new(32_768, LimitSource::Engine))),
        "32,768 tokens, reported by the engine"
    );
    assert_eq!(super::limit_words(None), "unknown");

    // One name for each setting, in every frontend and the plan's rows.
    assert_eq!(Field::ContextWindow.label(), "Context window");
    assert_eq!(Field::MaxTokens.label(), "Reply room");
    assert_eq!(Field::ReasoningBudget.label(), "Thinking budget");
    assert_eq!(
        super::window_line(Some(Limit::new(32_768, LimitSource::Configured))),
        "Window: 32,768 tokens, set in config"
    );

    let facts = ModelFacts {
        engine: EngineFound::NotDetected,
        limits: ModelLimits::with_window(32_768, LimitSource::Engine),
        input_budget: None,
        plan: WindowPlan::compute(
            &ModelLimits::with_window(32_768, LimitSource::Engine),
            &model::EngineProfile::UNKNOWN,
        ),
        knob: None,
    };
    assert_eq!(
        super::limit_hint(Field::ContextWindow, &facts),
        "Tokens the model reads at most. Blank is automatic: 32,768 tokens, reported by the engine."
    );
    assert_eq!(
        super::limit_hint(Field::MaxTokens, &facts),
        format!(
            "The room held for one reply's answer. Blank is automatic: {} tokens.",
            exact_tokens(facts.plan.reply)
        )
    );
    assert!(
        super::limit_hint(Field::ReasoningBudget, &facts).contains("Blank is automatic: "),
        "{}",
        super::limit_hint(Field::ReasoningBudget, &facts)
    );
    let none = ModelFacts {
        limits: ModelLimits::UNKNOWN,
        plan: unknown,
        ..facts
    };
    assert_eq!(
        super::limit_hint(Field::ContextWindow, &none),
        "Tokens the model reads at most. Blank is automatic, and nothing says the window yet."
    );
}

/// A limit's box says what automatic is, and what a save or a refusal says.
#[test]
fn a_limit_box_says_what_automatic_is_and_what_saving_says() {
    use crate::model_facts::{EngineFound, ModelFacts};
    use crate::model_ops::settings::{Field, Refusal};
    use model::{LimitSource, ModelLimits};

    let limits = ModelLimits::with_window(32_768, LimitSource::Engine);
    let facts = ModelFacts {
        engine: EngineFound::NotDetected,
        limits,
        input_budget: None,
        plan: WindowPlan::compute(&limits, &model::EngineProfile::UNKNOWN),
        knob: None,
    };
    assert_eq!(
        super::limit_placeholder(Field::ContextWindow, &facts),
        "automatic · 32,768"
    );
    assert_eq!(
        super::limit_placeholder(Field::MaxTokens, &facts),
        format!("automatic · {}", exact_tokens(facts.plan.reply))
    );
    let unknown = ModelFacts {
        limits: ModelLimits::UNKNOWN,
        plan: WindowPlan::compute(&ModelLimits::UNKNOWN, &model::EngineProfile::UNKNOWN),
        ..facts
    };
    assert_eq!(
        super::limit_placeholder(Field::ContextWindow, &unknown),
        "automatic"
    );
    assert_eq!(
        super::limits_note("local:qwen", true),
        "Set for local:qwen, the model of the session in front. A blank box is automatic."
    );
    assert_eq!(
        super::limits_note("local:qwen", false),
        "Set for local:qwen, the default model. A blank box is automatic."
    );
    assert_eq!(
        super::setting_refused(Field::MaxTokens, Refusal::NotANumber),
        "Reply room takes a whole number of tokens, or nothing for automatic."
    );
    assert_eq!(
        super::setting_refused(Field::MaxTokens, Refusal::Zero),
        "A reply room of 0 is ignored: use a number above 0, or nothing for automatic."
    );
    assert!(
        super::setting_refused(Field::ReasoningBudget, Refusal::Zero).ends_with("Thinking switch.")
    );
    assert_eq!(
        super::setting_refused(Field::ContextWindow, Refusal::ImplausibleWindow),
        "Context window must be between 1 and 100,000,000 tokens; a window outside that is ignored. Leave it blank for automatic."
    );
    assert_eq!(
        super::limit_saved(Field::ContextWindow, "local:qwen", "32768"),
        "Context window for local:qwen is 32768 tokens."
    );
    assert_eq!(
        super::limit_saved(Field::ReasoningBudget, "local:qwen", " "),
        "Thinking budget for local:qwen is automatic again."
    );
    assert_eq!(
        super::setting_overridden(Field::Temperature, "local:qwen", "0.9"),
        "Temperature for local:qwen is saved in your config, but this project's config sets it to 0.9, which wins here."
    );
    assert_eq!(
        super::setting_refused(Field::Temperature, Refusal::NotANumber),
        "Temperature takes a number, or nothing for the default."
    );
}

#[test]
fn the_short_model_name_is_the_ids_first_word() {
    use super::short_model_name;
    assert_eq!(short_model_name("nemotron-3.5-lightning"), "nemotron");
    assert_eq!(short_model_name("mlx-community/Qwen3-30B"), "Qwen3");
    assert_eq!(short_model_name("llama3:8b"), "llama3");
    assert_eq!(short_model_name("o3"), "o3");
    assert_eq!(short_model_name("-odd"), "odd");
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
