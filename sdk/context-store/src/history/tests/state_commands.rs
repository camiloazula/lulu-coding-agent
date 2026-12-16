//! The state block's commands: how each is shown, told apart, listed and cut.

use super::*;

#[test]
fn a_huge_failed_command_is_one_short_line_and_the_events_file_keeps_it_whole() {
    let long_line = "x".repeat(40_000);
    let heredoc = format!("python3 - <<'EOF'\n{long_line}\nprint(1)\nEOF");
    let events = vec![journaled(1, &heredoc, true)];
    let state = task_state_from_events(&events, &layout("s1"));
    let block = render_task_state(&state).unwrap();
    assert!(block.chars().count() < 200, "{}", block.chars().count());
    assert_eq!(
        block,
        "# Current task state (observed, not summarized)\n- Failed commands:\n  - python3 - <<'EOF'…\n- Recent tool errors: bash: exit=1"
    );
    // The journal's event keeps the command whole (the events file on disk).
    assert_eq!(events[0].command.as_deref(), Some(heredoc.as_str()));
    // A lookup shows what the event records of it for a reader: about 160
    // characters, cut with `...` (`target`), never the whole command.
    let looked_up = lookup(&events, LookupQuery::LastFailedCommand);
    assert!(
        looked_up.starts_with("bash python3 - <<'EOF'\n"),
        "{looked_up}"
    );
    assert!(looked_up.len() < 400, "{}", looked_up.len());
    assert!(looked_up.contains("..."), "{looked_up}");
    // A `search` still finds a word that only the whole command holds.
    let found = lookup(&events, LookupQuery::Search("print(1)".into()));
    assert!(found.starts_with("bash python3"), "{found}");
    // A single long line is cut at 80 characters.
    let state = state_of_commands(&[(&"y".repeat(500), true)]);
    assert_eq!(
        shown_commands(&state, "Failed commands"),
        [format!("{}…", "y".repeat(80))]
    );
    // A command of exactly 80 characters on one line is shown whole.
    let exact = "z".repeat(80);
    let state = state_of_commands(&[(&exact, false)]);
    assert_eq!(shown_commands(&state, "Passed commands"), [exact]);
}

#[test]
fn a_command_is_shown_as_it_is_on_character_boundaries_with_no_replacement() {
    let wide = "é".repeat(100);
    let state = state_of_commands(&[(&wide, false)]);
    assert_eq!(
        shown_commands(&state, "Passed commands"),
        [format!("{}…", "é".repeat(80))]
    );
    // Backticks, quotes and everything else stay.
    let state = state_of_commands(&[("echo `date` && ls 'x' \"y\"", false)]);
    assert_eq!(
        shown_commands(&state, "Passed commands"),
        ["echo `date` && ls 'x' \"y\""]
    );
    // Blank lines around the command do not matter or add a mark.
    let state = state_of_commands(&[("\n\n  cargo test\n", false)]);
    assert_eq!(shown_commands(&state, "Passed commands"), ["cargo test"]);
}

#[test]
fn the_line_shown_is_the_first_that_identifies_something() {
    let shown = |command: &str| {
        let state = state_of_commands(&[(command, false)]);
        shown_commands(&state, "Passed commands")
    };
    // A shebang, comments, blank lines, setup lines are skipped.
    assert_eq!(
        shown("#!/bin/bash\n# build it\n\nset -euo pipefail\nexport A=1\nB=2\nsource env.sh\n. ./x\ncd /app\ncargo test -p core\nls"),
        ["cd /app && cargo test -p core…"]
    );
    // The directory is kept: a leading `cd <dir> &&` or `cd <dir>;` stays,
    // and is not "more", so there is no `…`.
    assert_eq!(
        shown("cd /app && pytest tests/test_a.py"),
        ["cd /app && pytest tests/test_a.py"]
    );
    assert_eq!(shown("cd /app; pytest -x"), ["cd /app; pytest -x"]);
    assert_eq!(
        shown("cd frontend && npm test"),
        ["cd frontend && npm test"]
    );
    assert_eq!(shown("cd backend && npm test"), ["cd backend && npm test"]);
    // A line that follows one that was only `cd <dir>` is shown after the
    // last such line, as `cd <dir> && <line>`.
    assert_eq!(
        shown("cd /app\npytest tests/test_a.py"),
        ["cd /app && pytest tests/test_a.py"]
    );
    assert_eq!(
        shown("cd /app\npytest tests/test_b.py"),
        ["cd /app && pytest tests/test_b.py"]
    );
    assert_eq!(shown("cd /a;\nset -e\ncd /b\nmake"), ["cd /b && make"]);
    assert_eq!(shown("cd /a\nset -e\n# note\nmake"), ["cd /a && make"]);
    assert_eq!(shown("cd /a\ncd /b && make"), ["cd /a && cd /b && make"]);
    assert_eq!(shown("make\ncd /a"), ["make"]);
    // `…` is for a later line with substance; a trailing comment, blank line
    // or setup line is not one.
    assert_eq!(shown("make all\n# done\n\ncd /app"), ["make all"]);
    assert_eq!(shown("make all\nmake test"), ["make all…"]);
    assert_eq!(
        shown("cd /app\nmake all\n# why\nmake test"),
        ["cd /app && make all…"]
    );
    // An env prefix on a command, or a setup line that goes on, does something.
    assert_eq!(shown("FOO=1 pytest"), ["FOO=1 pytest"]);
    assert_eq!(shown("set -e; make"), ["set -e; make"]);
    // Nothing identifying: the first non-blank line, as it is.
    assert_eq!(shown("\n# only a note\n# and another"), ["# only a note"]);
    assert_eq!(shown("cd /app"), ["cd /app"]);
    assert_eq!(shown("set -e\nexport X=1"), ["set -e"]);
    // The line ends at \r, U+2028, U+2029, U+0085, a vertical tab and a form
    // feed as well as \n.
    assert_eq!(shown("set -e\u{2029}make all"), ["make all"]);
    assert_eq!(shown("set -e\u{0B}make all"), ["make all"]);
    assert_eq!(shown("set -e\u{0C}make all"), ["make all"]);
    assert_eq!(shown("make a\u{2029}make b"), ["make a…"]);
    assert_eq!(shown("make a\u{0B}make b"), ["make a…"]);
    assert_eq!(shown("make a\u{0C}make b"), ["make a…"]);
    assert_eq!(shown("set -e\rmake all"), ["make all"]);
    assert_eq!(shown("set -e\u{2028}make all"), ["make all"]);
    assert_eq!(shown("set -e\u{85}make all"), ["make all"]);
    assert_eq!(shown("make a\rmake b"), ["make a…"]);
    assert_eq!(shown("make a\u{2028}make b"), ["make a…"]);
    assert_eq!(shown("make a\u{85}make b"), ["make a…"]);
    assert_eq!(shown("make all\r\n"), ["make all"]);
    // The line chosen, with its `cd`, is cut at 80 characters.
    let long = format!("cd /app\n{}", "m".repeat(200));
    assert_eq!(
        shown(&long),
        [format!(
            "cd /app && {}…",
            "m".repeat(80 - "cd /app && ".len())
        )]
    );
    // A control or other hostile character is U+FFFD, as in a path; a tab
    // and everything else stay.
    assert_eq!(
        shown("echo \u{1b}[2J\u{202e}x\ty `z`"),
        ["echo \u{FFFD}[2J\u{FFFD}x\ty `z`"]
    );
}

#[test]
fn commands_are_told_apart_by_the_whole_command_not_by_the_text_shown() {
    // The reviewer's case: a fails, b fails, c passes.
    let state = state_of_commands(&[
        ("cd /app\npytest tests/test_a.py", true),
        ("cd /app\npytest tests/test_b.py", true),
        ("cd /app\npytest tests/test_c.py", false),
    ]);
    assert_eq!(
        shown_commands(&state, "Failed commands"),
        [
            "cd /app && pytest tests/test_a.py",
            "cd /app && pytest tests/test_b.py"
        ]
    );
    assert_eq!(
        shown_commands(&state, "Passed commands"),
        ["cd /app && pytest tests/test_c.py"]
    );
    // Two different commands with the same text shown are both listed.
    let state = state_of_commands(&[
        ("python3 - <<'EOF'\nprint(1)\nEOF", true),
        ("python3 - <<'EOF'\nprint(2)\nEOF", true),
    ]);
    assert_eq!(
        shown_commands(&state, "Failed commands"),
        ["python3 - <<'EOF'…", "python3 - <<'EOF'…"]
    );
    // The same whole command twice is one entry, the newest place.
    let state = state_of_commands(&[("make a", true), ("make b", true), ("make a", true)]);
    assert_eq!(
        shown_commands(&state, "Failed commands"),
        ["make b", "make a"]
    );
}

#[test]
fn a_command_is_in_one_list_by_its_latest_outcome() {
    let state = state_of_commands(&[("cargo test", true), ("cargo test", false)]);
    assert_eq!(shown_commands(&state, "Passed commands"), ["cargo test"]);
    assert!(shown_commands(&state, "Failed commands").is_empty());
    assert!(!render_task_state(&state)
        .unwrap()
        .contains("Failed commands"));
    assert!(state.failed_commands.is_empty());
    let state = state_of_commands(&[("cargo test", false), ("cargo test", true)]);
    assert_eq!(shown_commands(&state, "Failed commands"), ["cargo test"]);
    assert!(shown_commands(&state, "Passed commands").is_empty());
}

/// `bash` keeps its directory between calls, so the same text after a `cd`
/// is another run: a pass there does not erase a failure here.
#[test]
fn a_pass_in_another_directory_does_not_erase_a_failure() {
    let state = state_of_commands(&[("pytest", true), ("cd ../b", false), ("pytest", false)]);
    assert_eq!(shown_commands(&state, "Failed commands"), ["pytest"]);
    assert_eq!(
        shown_commands(&state, "Passed commands"),
        ["cd ../b", "pytest"]
    );
    // And the reverse: a failure elsewhere keeps the pass.
    let state = state_of_commands(&[("pytest", false), ("cd ../b", false), ("pytest", true)]);
    assert_eq!(shown_commands(&state, "Failed commands"), ["pytest"]);
    assert_eq!(
        shown_commands(&state, "Passed commands"),
        ["pytest", "cd ../b"]
    );
}

#[test]
fn fix_and_rerun_in_one_directory_still_removes_the_failure() {
    // No call that changes the directory in between: one list, the latest.
    let state = state_of_commands(&[("pytest", true), ("echo hi", false), ("pytest", false)]);
    assert!(shown_commands(&state, "Failed commands").is_empty());
    assert_eq!(
        shown_commands(&state, "Passed commands"),
        ["echo hi", "pytest"]
    );
    // After a `cd` the run in the new directory is checked against the later
    // runs there: failing again in the same directory replaces the pass.
    let state = state_of_commands(&[
        ("cd ../b", false),
        ("pytest", false),
        ("pytest", true),
        ("pytest", false),
    ]);
    assert!(shown_commands(&state, "Failed commands").is_empty());
    // A `cd` in the middle of a longer command, a `pushd` or a `popd` count.
    for changing in ["cd x && make", "pushd x", "popd", "ls; cd ..\nmake"] {
        let state = state_of_commands(&[("pytest", true), (changing, false), ("pytest", false)]);
        assert_eq!(
            shown_commands(&state, "Failed commands"),
            ["pytest"],
            "{changing}"
        );
    }
    // A word that only contains `cd` does not.
    let state = state_of_commands(&[("pytest", true), ("echo abcd", false), ("pytest", false)]);
    assert!(shown_commands(&state, "Failed commands").is_empty());
}

#[test]
fn a_blank_command_is_not_recorded_and_takes_no_slot() {
    let mut commands: Vec<(&str, bool)> = vec![("make a", true)];
    commands.extend([" ", "\n\t\n", "", "\u{2028}"].map(|blank| (blank, true)));
    let state = state_of_commands(&commands);
    assert_eq!(state.failed_commands, ["make a"]);
    // The newest five are real commands even after blank ones.
    let mut commands: Vec<(String, bool)> = (1..=5).map(|n| (format!("c{n}"), true)).collect();
    commands.push(("  ".into(), true));
    let refs: Vec<(&str, bool)> = commands
        .iter()
        .map(|(command, failed)| (command.as_str(), *failed))
        .collect();
    let state = state_of_commands(&refs);
    assert_eq!(
        shown_commands(&state, "Failed commands"),
        ["c1", "c2", "c3", "c4", "c5"]
    );
    // A hand-built state with a blank one shows nothing of it.
    let state = TaskState {
        failed_commands: vec![" ".into(), "make".into()],
        ..TaskState::default()
    };
    assert_eq!(shown_commands(&state, "Failed commands"), ["make"]);
}

#[test]
fn each_command_list_holds_the_newest_five() {
    // Fourteen distinct commands, seven in each list: the newest five of
    // each, newest last.
    let commands: Vec<(String, bool)> = (1..=14).map(|n| (format!("cmd{n}"), n % 2 == 0)).collect();
    let refs: Vec<(&str, bool)> = commands
        .iter()
        .map(|(command, failed)| (command.as_str(), *failed))
        .collect();
    let state = state_of_commands(&refs);
    assert_eq!(
        shown_commands(&state, "Passed commands"),
        ["cmd5", "cmd7", "cmd9", "cmd11", "cmd13"]
    );
    assert_eq!(
        shown_commands(&state, "Failed commands"),
        ["cmd6", "cmd8", "cmd10", "cmd12", "cmd14"]
    );
    // A hand-built state is bounded the same way.
    let state = TaskState {
        failed_commands: (1..=9).map(|n| format!("cmd{n}")).collect(),
        ..TaskState::default()
    };
    assert_eq!(
        shown_commands(&state, "Failed commands"),
        ["cmd5", "cmd6", "cmd7", "cmd8", "cmd9"]
    );
}

#[test]
fn errors_are_the_newest_four_each_on_one_cut_line() {
    let state = TaskState {
        recent_errors: vec![
            "old".into(),
            "edit: a".into(),
            "edit: b\nsecond line".into(),
            format!("bash: {}", "e".repeat(300)),
            "read: d".into(),
        ],
        ..TaskState::default()
    };
    let line = rendered_line(&state, "Recent tool errors");
    assert_eq!(
        line,
        format!(
            "edit: a, edit: b second line, bash: {}…, read: d",
            "e".repeat(120 - "bash: ".len())
        )
    );
    // From the journal: the state itself keeps four.
    let events: Vec<_> = (1..=6)
        .map(|n| failed_read_event("r1", &format!("f{n}.rs"), &format!("failure {n}")))
        .collect();
    let state = task_state_from_events(&events, &layout("s1"));
    assert_eq!(
        rendered_line(&state, "Recent tool errors"),
        "read f3.rs: failure 3, read f4.rs: failure 4, read f5.rs: failure 5, read f6.rs: failure 6"
    );
}

#[test]
fn a_turn_error_is_not_a_tool_error() {
    let oom = "model: the server ran out of memory: cannot load the model";
    let events = vec![
        event("r1", HistoryKind::UserRequest, "review the security files"),
        event("r1", HistoryKind::TurnErrored, oom),
        event("r2", HistoryKind::UserRequest, "try again"),
        recovered("r2", "review the security files", "r1"),
        read_event("r2", "src/lib.rs"),
        event("r2", HistoryKind::TurnCompleted, ""),
        event("r3", HistoryKind::UserRequest, "and now?"),
    ];
    let state = task_state_from_events(&events, &layout("s1"));
    assert!(state.recent_errors.is_empty(), "{:?}", state.recent_errors);
    assert_eq!(state.totals.errors, 0);
    let block = render_task_state(&state).expect("a block");
    assert!(!block.contains("Recent tool errors"), "{block}");
    // The journal still has it, for `history_lookup` and for the resume note.
    assert!(
        lookup(&events, LookupQuery::Search("ran out of memory".into())).contains("turn errored ("),
    );
    assert!(matches!(
        last_turn(&events[..2]).expect("a run ended").ending,
        TurnEnding::Errored { .. }
    ));
}
