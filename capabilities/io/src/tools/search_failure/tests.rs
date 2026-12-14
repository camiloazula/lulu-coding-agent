//! The search failure's tests: a failed stage's own words, its fix, its probe and its explanation.

use super::*;

fn words(line: &str) -> Vec<String> {
    stage_of(line, 1).expect("one stage").words
}

#[test]
fn a_search_says_its_own_words_and_a_warning_is_the_last_choice() {
    let stderr = "grep: warning: stray \\ before (\ngrep: parentheses not balanced\n";
    assert_eq!(
        own_error_line("grep", "", stderr).as_deref(),
        Some("grep: parentheses not balanced")
    );
    // The line may have gone through a `2>&1` to stdout.
    assert_eq!(
        own_error_line("grep", "grep: nothere: No such file or directory\n", "").as_deref(),
        Some("grep: nothere: No such file or directory")
    );
    // Only a warning: better than none.
    assert_eq!(
        own_error_line("grep", "", "grep: warning: stray \\ before (\n").as_deref(),
        Some("grep: warning: stray \\ before (")
    );
    // Another search's line when the stage's own is not there; no line
    // that only looks like one.
    assert_eq!(
        own_error_line("rg", "", "grep: x: Is a directory\n").as_deref(),
        Some("grep: x: Is a directory")
    );
    assert_eq!(own_error_line("grep", "grep:\ngrepx: y\nls: z\n", ""), None);
    assert_eq!(own_error_line("grep", "", ""), None);
    // `rg` ends its words on a later line.
    let rg = "rg: regex parse error:\n    (?:eval()\n          ^\nerror: unclosed group\n";
    assert_eq!(
        own_error_line("rg", "", rg).as_deref(),
        Some("rg: regex parse error: error: unclosed group")
    );
}

#[test]
fn an_error_line_is_the_failing_stages_only_when_no_other_search_could_say_it() {
    let own = error_is_stage_s;
    assert!(own("grep -E 'a(' . | head", 1, &[2, 0]));
    assert!(own("grep -E 'a(' . | grep -v b | head", 1, &[2, 1, 0]));
    // Another search failed in the same pipeline, or ran before it.
    assert!(!own("grep a . | grep -E 'b(' | head", 2, &[2, 2, 0]));
    assert!(!own("grep a missing; grep -E 'b(' . | head", 1, &[2, 0]));
    assert!(!own("grep a . || grep -E 'b(' . | head", 1, &[2, 0]));
    assert!(!own(
        "grep a . ; grep b . && grep -E 'b(' . | head",
        1,
        &[2, 0]
    ));
    // An earlier search `&&` leads to the failing one exited 0 and wrote
    // nothing, behind a `cd` or not.
    assert!(own("grep a . && grep -E 'b(' . | head", 1, &[2, 0]));
    assert!(own(
        "cd /r && grep -rln TODO src && grep -E 'b(' -rn . | head",
        1,
        &[2, 0]
    ));
    // Not when its status is not its own: it was not the last stage, or
    // it ran behind a wrapper.
    assert!(!own("grep a . | head && grep -E 'b(' . | head", 1, &[2, 0]));
    assert!(!own(
        "timeout 5 grep a . && grep -E 'b(' . | head",
        1,
        &[2, 0]
    ));
    assert!(!own(
        "find . -exec grep a {} + && grep -E 'b(' . | head",
        1,
        &[2, 0]
    ));
    assert!(!own(
        "timeout 5 grep -rn foo missing_dir; grep -E 'eval(' -rn . 2>/dev/null | head",
        1,
        &[2, 0]
    ));
    assert!(!own(
        "timeout 5 grep a missing | grep -E 'b(' . | head",
        2,
        &[2, 2, 0]
    ));
    // A search that stops at its first match exits 0 after an error.
    for quiet in ["-q", "--quiet", "--silent", "-qE", "-rqn", "-nq"] {
        let line =
            format!("grep {quiet} TODO missing.txt src/a.rs && grep -E 'eval(' -rn . | head");
        assert!(!own(&line, 1, &[2, 0]), "{line}");
    }
    assert!(own(
        "grep -rn TODO -- -q src && grep -E 'eval(' -rn . | head",
        1,
        &[2, 0]
    ));
    assert!(!own(
        "rg -q TODO missing.txt && rg 'eval(' | head",
        1,
        &[2, 0]
    ));
    // The stage's own stderr does not reach the result.
    assert!(!own("grep -E 'a(' . 2>/dev/null | head", 1, &[2, 0]));
    assert!(own("grep -E 'a(' . 2>&1 | head", 1, &[2, 0]));
    // Not known which stage is which.
    assert!(!own("(grep -E 'b(' . | head)", 1, &[2, 0]));
    assert!(!own("grep -E 'b(' . | head", 1, &[2]));
}

#[test]
fn only_a_stage_that_sends_its_stderr_away_discards_it() {
    assert!(stage_discards_stderr(
        "grep -E 'a(' . 2>/dev/null | head",
        1
    ));
    assert!(!stage_discards_stderr(
        "grep -E 'a(' . | head 2>/dev/null",
        1
    ));
    assert!(!stage_discards_stderr("cd r && grep -E 'a(' . | head", 1));
    assert!(!stage_discards_stderr("(grep -E 'a(' . 2>/dev/null)", 1));
}

#[test]
fn the_fix_is_read_from_greps_words_and_toggles_the_escape_as_written() {
    let fix =
        |program: &str, pattern: &str, error: &str| pattern_fix(program, false, &[pattern], error);
    // BSD and GNU wordings, ERE and BRE.
    assert_eq!(
        fix("grep", "eval(", "grep: parentheses not balanced").as_deref(),
        Some("write `eval\\(` or use `-F`")
    );
    assert_eq!(
        fix("grep", "eval(", "grep: Unmatched ( or \\(").as_deref(),
        Some("write `eval\\(` or use `-F`")
    );
    assert_eq!(
        fix("grep", "eval)", "grep: Unmatched ) or \\)").as_deref(),
        Some("write `eval\\)` or use `-F`")
    );
    // `\(` opens a group in a basic expression: unescape it.
    assert_eq!(
        fix("grep", "eval\\(", "grep: parentheses not balanced").as_deref(),
        Some("write `eval(` or use `-F` (no backslash)")
    );
    assert_eq!(
        fix("grep", "a[bc", "grep: brackets ([ ]) not balanced").as_deref(),
        Some("write `a\\[bc` or use `-F`")
    );
    assert_eq!(
        fix("grep", "a{1", "grep: braces not balanced").as_deref(),
        Some("write `a\\{1` or use `-F`")
    );
    assert_eq!(
        fix(
            "rg",
            "eval(",
            "rg: regex parse error: error: unclosed group"
        )
        .as_deref(),
        Some("write `eval\\(` or use `-F`")
    );
    assert_eq!(
        fix("ag", "eval(", "ERR: parentheses not balanced").as_deref(),
        Some("write `eval\\(` or use `-Q`")
    );
    // A balanced pair is not the problem; neither is a bracket's content.
    assert_eq!(fix("grep", "f(x)", "grep: parentheses not balanced"), None);
    assert_eq!(fix("grep", "[(]x", "grep: parentheses not balanced"), None);
    // Words that name nothing of the kind give no advice.
    assert_eq!(
        fix("grep", "eval(", "grep: repetition-operator operand invalid"),
        None
    );
    assert_eq!(
        fix("grep", "eval(", "grep: nothere: No such file or directory"),
        None
    );
    // The character that is alone is the one named, among several.
    assert_eq!(
        pattern_fix(
            "grep",
            false,
            &["a(b)", "eval("],
            "grep: parentheses not balanced",
        )
        .as_deref(),
        Some("write `eval\\(` or use `-F`")
    );
}

/// The incident's pattern is long: the note shows the part that was wrong.
#[test]
fn a_long_pattern_shows_the_alternative_that_was_wrong() {
    let pattern = "eval|eval\\(|eval_command|exec_command_with_a_long_name|\
                       another_alternative_that_is_long|eval(";
    let fix =
        pattern_fix("grep", true, &[pattern], "grep: parentheses not balanced").expect("a fix");
    assert_eq!(fix, "write `eval\\(` or use `-F`", "{fix}");
    // The same pattern read as a basic one: there `\(` is the group.
    let basic =
        pattern_fix("grep", false, &[pattern], "grep: parentheses not balanced").expect("a fix");
    assert_eq!(basic, "write `eval(` or use `-F` (no backslash)");
    let wide = format!("{}(", "x".repeat(100));
    let fix = pattern_fix("grep", true, &[&wide], "grep: parentheses not balanced").expect("a fix");
    assert!(
        fix.starts_with("write `…") && fix.ends_with("\\(` or use `-F`"),
        "{fix}"
    );
}

#[test]
fn a_stage_is_read_as_its_patterns_and_its_paths() {
    let paths = |line: &str| {
        let words = words(line);
        read(&words)
            .map(|read| (read.patterns.join("|"), read.paths.join("|")))
            .expect("a search")
    };
    assert_eq!(
        paths("grep -rn foo src tests"),
        ("foo".into(), "src|tests".into())
    );
    assert_eq!(
        paths("grep -E -e a -e b -A 2 --include '*.rs' src"),
        ("a|b".into(), "src".into())
    );
    assert_eq!(
        paths("grep -rnf pats.txt src"),
        (String::new(), "src".into())
    );
    assert_eq!(
        paths("LANG=C rg -g '*.rs' -t rust eval src"),
        ("eval".into(), "src".into())
    );
    assert_eq!(paths("grep --regexp=eval ."), ("eval".into(), ".".into()));
    assert!(read(&words("ls -la")).is_none());
}

#[test]
fn a_path_that_is_not_there_is_named_from_the_words_alone() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("src")).unwrap();
    let missing = |line: &str| missing_paths(&words(line), dir.path());
    assert_eq!(
        missing("grep -rn foo src tests nothere"),
        ["tests", "nothere"]
    );
    assert!(missing("grep -rn foo src").is_empty());
    // The pattern is no path, and `-e` leaves the first word to the paths.
    assert_eq!(missing("grep -rn eval src"), Vec::<String>::new());
    assert_eq!(missing("grep -e foo tests"), ["tests"]);
    // A word the shell may make into something else is not judged.
    for line in [
        "grep -rn foo 'sr*'",
        "grep -rn foo \"$HOME/x\"",
        "grep -rn foo ~/nothere",
        "grep -rn foo '{a,b}'",
        "grep -rn foo -",
    ] {
        assert!(missing(line).is_empty(), "{line}");
    }
    assert!(missing("ls nothere").is_empty());
}

#[test]
fn the_probe_repeats_the_stage_as_written_and_only_a_plain_search() {
    let dir = Path::new("/work/it's here");
    let probe = |line: &str| stage_of(line, 1).and_then(|stage| probe_command(&stage.raw, dir));
    assert_eq!(
        probe("grep -E 'eval(' -rn . 2>/dev/null").as_deref(),
        Some("( cd -- '/work/it'\\''s here' && grep -E 'eval(' -rn . </dev/null >/dev/null )")
    );
    assert_eq!(
        probe("LANG=C /usr/bin/grep -rn \"a b\" 'x y'").as_deref(),
        Some("( cd -- '/work/it'\\''s here' && LANG=C /usr/bin/grep -rn \"a b\" 'x y' </dev/null >/dev/null )")
    );
    // A `$` in single quotes is a letter; outside them it may be another.
    assert!(probe("grep -E 'foo$' .").is_some());
    assert!(probe("grep -E foo\\$ .").is_some());
    for line in [
        "grep -E \"$PATTERN\" .",
        "grep -E `cat p` .",
        "grep $FLAGS foo .",
        "rg --pre cat foo .",
        "rg --pre=cat foo .",
        "sudo grep foo .",
        "$GREP foo .",
        "ls .",
        "xargs grep foo",
    ] {
        assert_eq!(probe(line), None, "{line}");
    }
}

#[test]
fn a_job_or_a_run_that_kept_stderr_gets_its_explanation_from_the_output() {
    let stage = stage_of("grep -E 'eval(' -rn . | head", 1).expect("a stage");
    let said = from_output(&stage, "", "grep: parentheses not balanced\n").expect("said");
    assert_eq!(said.line.as_deref(), Some("grep: parentheses not balanced"));
    assert!(!said.rerun);
    assert_eq!(said.fix.as_deref(), Some("write `eval\\(` or use `-F`"));
    assert_eq!(
        said.why(),
        "it said `grep: parentheses not balanced`; write `eval\\(` or use `-F`"
    );
    assert_eq!(from_output(&stage, "", ""), None);
    let nothere = stage_of("grep -rn foo nothere | head", 1).expect("a stage");
    let said =
        from_output(&nothere, "", "grep: nothere: No such file or directory\n").expect("said");
    assert_eq!(said.fix, None);
}

#[test]
fn the_explanation_names_missing_paths_in_words() {
    let one = Explanation {
        missing: vec!["tests".into()],
        ..Explanation::default()
    };
    assert_eq!(one.why(), "`tests` is not there");
    let many = Explanation {
        missing: ["a", "b", "c", "d", "e"].map(String::from).to_vec(),
        ..Explanation::default()
    };
    assert_eq!(many.why(), "`a`, `b`, `c` and 2 more are not there");
    assert!(Explanation::default().is_empty());
    assert!(!one.is_empty());
}
