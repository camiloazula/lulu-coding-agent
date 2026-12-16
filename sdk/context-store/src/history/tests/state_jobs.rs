//! The state block's commands that ran as jobs, in pipelines or in the background.

use super::*;

/// A `cd` into the workspace and an `echo` banner are not what a command
/// is: the line that is shown is the one that says what ran.
#[test]
fn a_command_is_shown_by_what_it_ran_not_by_its_banner_or_the_root() {
    let workspace = [PathBuf::from("/Users/me/proj")];
    let shown = |command: &str| shown_command_in(command, &workspace);
    assert_eq!(
        shown("cd /Users/me/proj && echo \"=== BUILD ===\" && cargo build 2>&1 | tail -5"),
        "cargo build 2>&1 | tail -5"
    );
    assert_eq!(
        shown("cd /Users/me/proj\necho \"=== a ===\"\ngrep -rn x src"),
        "grep -rn x src"
    );
    assert_eq!(shown("cd /Users/me/proj/\ncargo test"), "cargo test");
    // Another folder, even a sub-folder of the root, is part of the run.
    assert_eq!(
        shown("cd /Users/me/proj/web && npm test"),
        "cd /Users/me/proj/web && npm test"
    );
    // With no root known, only the banner goes.
    assert_eq!(
        shown_command("cd /Users/me/proj && echo \"=== BUILD ===\" && cargo build"),
        "cd /Users/me/proj && echo \"=== BUILD ===\" && cargo build"
    );
    assert_eq!(
        shown_command("echo \"=== BUILD ===\"\ncargo build"),
        "cargo build"
    );
    assert_eq!(
        shown_command("echo \"=== BUILD ===\" && cargo build"),
        "cargo build"
    );
    // A command that is only a banner is shown as it is.
    assert_eq!(shown_command("echo done"), "echo done");
    // The rendered block uses the roots the state was built with.
    let events = [journaled(
        1,
        "cd /Users/me/proj && echo \"=== x ===\" && cargo test",
        false,
    )];
    let state = task_state_in(&events, &layout("s1"), &workspace);
    assert_eq!(shown_commands(&state, "Passed commands"), ["cargo test"]);
}

/// A failure is old news once the same run passes, or after ten commands
/// that did something passed since; reads (`cat`, `grep`) do not age it.
#[test]
fn a_stale_failure_leaves_the_failed_list() {
    // The suite timed out; run again in the foreground, with its output
    // filtered: the same program and arguments, and it passed.
    let state = state_of_commands(&[
        ("cargo test --workspace 2>&1 | grep result | tail -60", true),
        ("cargo test --workspace > /tmp/t.log 2>&1", false),
    ]);
    assert!(shown_commands(&state, "Failed commands").is_empty());
    // Run again in the background: it only started, whatever it will do, so
    // the failure stands and the line is no pass of it.
    for background in [
        "nohup cargo test --workspace > /tmp/t.log 2>&1 &",
        "cd /app && cargo test --workspace > /tmp/t.log 2>&1 &",
        "nohup cargo test --workspace > /tmp/t.log 2>&1",
    ] {
        let state = state_of_commands(&[
            ("cargo test --workspace 2>&1 | grep result | tail -60", true),
            (background, false),
        ]);
        assert_eq!(
            shown_commands(&state, "Failed commands"),
            ["cargo test --workspace 2>&1 | grep result | tail -60"],
            "{background}"
        );
        assert!(
            shown_commands(&state, "Passed commands").is_empty(),
            "{background}"
        );
    }
    // A background line of another run is an ordinary pass.
    let state = state_of_commands(&[("cargo test --workspace", true), ("nohup sleep 5 &", false)]);
    assert_eq!(
        shown_commands(&state, "Passed commands"),
        ["nohup sleep 5 &"]
    );
    // Other arguments are another run.
    let state = state_of_commands(&[
        ("cargo test --workspace", true),
        ("cargo test -p core", false),
    ]);
    assert_eq!(
        shown_commands(&state, "Failed commands"),
        ["cargo test --workspace"]
    );
    // Two heredocs are never taken for one run.
    let state = state_of_commands(&[
        ("python3 - <<'EOF'\nprint(1)\nEOF", true),
        ("python3 - <<'EOF'\nprint(2)\nEOF", false),
    ]);
    assert_eq!(shown_commands(&state, "Failed commands").len(), 1);
    // Polling a job that never ends the failed run's way: ten polls and the
    // failure is gone; nine, and a read in between, and it is not.
    let mut commands = vec![("cargo test --workspace", true)];
    commands.extend(std::iter::repeat_n(("echo poll; sleep 1", false), 9));
    commands.push(("cat /tmp/t.log", false));
    let state = state_of_commands(&commands);
    assert_eq!(
        shown_commands(&state, "Failed commands"),
        ["cargo test --workspace"]
    );
    commands.push(("echo poll; sleep 1", false));
    let state = state_of_commands(&commands);
    assert!(shown_commands(&state, "Failed commands").is_empty());
    assert_eq!(state.totals.failed, 0);
}

/// A pipeline whose early stage failed behind a passing last one is a failed
/// command in the journal, as the task state and a lookup read it.
#[test]
fn a_hidden_pipeline_failure_is_a_failed_command() {
    let event = tool_event_from_result(
        "s1",
        "r1",
        1,
        "bash",
        &serde_json::json!({ "command": "cargo build 2>&1 | tail -5" }),
        r#"{"code":"ok","summary":"exit=0 (pipe: stage 1 exited 101)","data":{"exit":0,"pipe_status":[101,0],"output":"x"}}"#,
    );
    assert_eq!(event.status.as_deref(), Some("error"));
    assert!(lookup(&[event], LookupQuery::LastFailedCommand).contains("cargo build"));
    // SIGPIPE from `head` is how that pipeline works.
    let quiet = tool_event_from_result(
        "s1",
        "r1",
        1,
        "bash",
        &serde_json::json!({ "command": "yes | head -3" }),
        r#"{"code":"ok","summary":"exit=0","data":{"exit":0,"pipe_status":[141,0],"output":"y"}}"#,
    );
    assert_eq!(quiet.status.as_deref(), Some("ok"));
}

/// A command that carried on as the session's job has no exit yet: it is
/// neither a passed nor a failed command, and no lookup offers it as a
/// successful run.
#[test]
fn a_command_still_running_as_a_job_is_neither_passed_nor_failed() {
    let started = tool_event_from_result(
        "s1",
        "r1",
        1,
        "bash",
        &serde_json::json!({ "command": "cargo test --workspace", "background": true }),
        r#"{"code":"ok","summary":"still running as job 1 after 2s","data":{"job":1,"output":"","truncated":false,"total_bytes":0}}"#,
    );
    assert_eq!(started.status.as_deref(), Some("running"));
    assert_eq!(started.exit_code, None);
    let events = [started];
    assert_eq!(
        lookup(&events, LookupQuery::LastSuccessfulTest),
        "No successful command recorded."
    );
    assert_eq!(
        lookup(&events, LookupQuery::LastFailedCommand),
        "No failed command recorded."
    );
    // The same call that finished at once is a command like any other.
    let finished = tool_event_from_result(
        "s1",
        "r1",
        2,
        "bash",
        &serde_json::json!({ "command": "echo hi", "background": true }),
        r#"{"code":"ok","summary":"exit=0","data":{"exit":0,"output":"hi\n"}}"#,
    );
    assert_eq!(finished.status.as_deref(), Some("ok"));
}

/// A line sent to the background (`cargo test > log 2>&1 &`) ends its shell
/// with `exit` 0 and leaves the command running as the session's job: the 0
/// is the shell's, not a pass of the tests.
#[test]
fn a_line_sent_to_the_background_is_not_a_pass() {
    let adopted = tool_event_from_result(
        "s1",
        "r1",
        1,
        "bash",
        &serde_json::json!({ "command": "cargo test > log 2>&1 &" }),
        r#"{"code":"ok","summary":"exit=0","data":{"exit":0,"job":1,"output":"","truncated":false,"total_bytes":0}}"#,
    );
    assert_eq!(adopted.status.as_deref(), Some("running"));
    let events = [adopted];
    let state = task_state_in(&events, &layout("s1"), &[]);
    assert!(state.passed_commands.is_empty(), "{state:?}");
    assert!(state.failed_commands.is_empty(), "{state:?}");
    assert_eq!(
        lookup(&events, LookupQuery::LastSuccessfulTest),
        "No successful command recorded."
    );
}

/// A line that went on after its `&` (`./server & sleep 1 && cargo test`)
/// has the `job` the `&` adopted, but the `exit` of its last command: a check,
/// a pass or a failure of it.
#[test]
fn a_line_that_went_on_after_its_ampersand_is_a_check() {
    let line = "./server & sleep 1 && cargo test";
    let run = |result: &str| {
        let event = tool_event_from_result(
            "s1",
            "r1",
            1,
            "bash",
            &serde_json::json!({ "command": line }),
            result,
        );
        assert_ne!(event.status.as_deref(), Some("running"), "{event:?}");
        task_state_in(&[event], &layout("s1"), &[])
    };
    let passed = run(
        r#"{"code":"ok","summary":"exit=0","data":{"exit":0,"job":1,"output":"ok","truncated":false,"total_bytes":2}}"#,
    );
    assert_eq!(passed.passed_commands, vec![line], "{passed:?}");
    assert!(passed.failed_commands.is_empty(), "{passed:?}");
    let failed = run(
        r#"{"code":"error","summary":"exit=1","error":"command exited with code 1","data":{"exit":1,"job":1,"output":"boom","truncated":false,"total_bytes":4}}"#,
    );
    assert!(failed.passed_commands.is_empty(), "{failed:?}");
    assert_eq!(failed.failed_commands.len(), 1, "{failed:?}");
}

/// The `wait` that sees a job end is the end of the command the job ran: a
/// pass or a failure of it, as a `bash` result of that command would have
/// been. A `wait` that found the job still running, and a `stop`, are not.
#[test]
fn the_wait_that_sees_a_job_end_is_the_end_of_its_command() {
    let call = |step: u32, tool: &str, result: &str| {
        tool_event_from_result(
            "s1",
            "r1",
            step,
            tool,
            &serde_json::json!({ "command": "cargo test --workspace" }),
            result,
        )
    };
    let started = call(
        1,
        "bash",
        r#"{"code":"ok","summary":"still running as job 1 after 60s","data":{"job":1,"output":"","truncated":false,"total_bytes":0}}"#,
    );
    let still = call(
        2,
        "wait",
        r#"{"code":"ok","summary":"still running as job 1 after 120s","data":{"job":1,"command":"cargo test --workspace","output":"","truncated":false,"total_bytes":0}}"#,
    );
    let failed = call(
        3,
        "wait",
        r#"{"code":"error","summary":"job 1 ended after 130s, exit=101","error":"command exited with code 101","data":{"exit":101,"command":"cargo test --workspace","output":"boom","truncated":false,"total_bytes":4}}"#,
    );
    let passed = call(
        4,
        "wait",
        r#"{"code":"ok","summary":"job 2 ended after 10s, exit=0","data":{"exit":0,"command":"cargo test --workspace","output":"ok","truncated":false,"total_bytes":2}}"#,
    );
    let stopped = call(
        5,
        "stop",
        r#"{"code":"ok","summary":"stopped job 3 after 3s","data":{"command":"cargo test --workspace","output":"","truncated":false,"total_bytes":0}}"#,
    );
    assert_eq!(failed.command.as_deref(), Some("cargo test --workspace"));
    assert_eq!(failed.exit_code, Some(101));
    let layout = layout("s1");
    let state = |events: &[HistoryEvent]| task_state_in(events, &layout, &[]);
    let nothing = state(&[started.clone(), still.clone(), stopped]);
    assert!(nothing.passed_commands.is_empty(), "{nothing:?}");
    assert!(nothing.failed_commands.is_empty(), "{nothing:?}");
    let failing = state(&[started.clone(), still.clone(), failed.clone()]);
    assert_eq!(failing.failed_commands, ["cargo test --workspace"]);
    assert!(failing.passed_commands.is_empty());
    // A later pass of the same command answers the failure, as it would for
    // a `bash` call.
    let both = state(&[started, still, failed.clone(), passed.clone()]);
    assert_eq!(both.passed_commands, ["cargo test --workspace"]);
    assert!(both.failed_commands.is_empty(), "{both:?}");
    assert!(lookup(&[failed], LookupQuery::LastFailedCommand).contains("cargo test --workspace"));
    assert!(lookup(&[passed], LookupQuery::LastSuccessfulTest).contains("cargo test --workspace"));
}

#[test]
fn gaps_are_what_the_ranges_leave_out() {
    let coverage = |ranges: &[(usize, usize)], total: usize| ReadCoverage {
        ranges: ranges.to_vec(),
        total,
    };
    // A whole file has none, nor has an empty one.
    assert!(coverage(&[(1, 40)], 40).gaps().is_empty());
    assert!(coverage(&[(1, 10), (11, 40)], 40).gaps().is_empty());
    assert!(coverage(&[], 0).gaps().is_empty());
    // A head and a tail leave the middle; one middle range leaves both ends.
    let head_and_tail = coverage(&[(1, 100), (214, 263)], 263);
    assert_eq!(head_and_tail.gaps(), [(101, 213)]);
    assert_eq!(head_and_tail.gaps_text(4), "101-213");
    let middle = coverage(&[(270, 340)], 911);
    assert_eq!(middle.gaps(), [(1, 269), (341, 911)]);
    assert_eq!(middle.gaps_text(4), "1-269, 341-911");
    // Unsorted, overlapping and past-the-end ranges still add up.
    let tangled = coverage(&[(50, 60), (1, 10), (5, 20), (900, 999)], 100);
    assert_eq!(tangled.gaps(), [(21, 49), (61, 100)]);
    // A read of nothing leaves the whole file; one line is shown as one.
    assert_eq!(coverage(&[], 7).gaps(), [(1, 7)]);
    assert_eq!(coverage(&[(1, 4), (6, 7)], 7).gaps_text(4), "5");
    // The cap is the ranges' own: `max` of them and `…`.
    let many = coverage(&[(2, 2), (4, 4), (6, 6), (8, 8)], 10);
    assert_eq!(many.gaps_text(3), "1, 3, 5, …");
    assert_eq!(many.gaps_text(9), "1, 3, 5, 7, 9-10");
}
