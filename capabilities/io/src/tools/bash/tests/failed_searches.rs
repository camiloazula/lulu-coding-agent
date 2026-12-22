//! A search stage that failed: what is quoted, what is run again, and what is no failure.

use super::*;

/// A search that could not run is an error, not zero matches; a search
/// that matched nothing is no failure to name.
#[tokio::test]
async fn a_failed_search_stage_makes_the_call_an_error() {
    let out = ran("grep -E 'eval(' /dev/null | grep -v target | head -3").await;
    assert_eq!(out.code, ToolCode::Error, "{out:?}");
    let error = out.error.as_deref().unwrap_or_default();
    assert!(
        error.starts_with("search failed (exit 2), not zero matches"),
        "{error}"
    );
    let data = out.data.expect("ran");
    assert_eq!(data.pipe_status, [2, 1, 0], "{data:?}");
    assert!(
        out.summary.starts_with("exit=0 (pipe: stage 1 exited 2)"),
        "{}",
        out.summary
    );
    // `grep -v` that saw no line exits 1: not named.
    let quiet = ran("printf 'a\\n' | grep zzz | head -3").await;
    assert_eq!(quiet.code, ToolCode::Ok, "{quiet:?}");
    assert!(quiet.data.expect("ran").pipe_status.is_empty());
}

/// `grep -rn foo src tests 2>/dev/null | head` with no `tests` exits 2
/// after printing its hits: they are its answer, with a note that there
/// may be more, not an error that says it found nothing.
#[tokio::test]
async fn a_search_that_failed_after_printing_matches_is_no_error() {
    let out = ran("mkdir -p src && printf 'let foo = 1;\\n' > src/a.rs\n\
                       grep -rn foo src tests 2>/dev/null | head -5")
    .await;
    assert_eq!(out.code, ToolCode::Ok, "{out:?}");
    assert_eq!(out.error, None);
    let data = out.data.expect("ran");
    assert_eq!(data.pipe_status, [2, 0], "{data:?}");
    assert!(data.output.contains("src/a.rs:1:let foo = 1;"), "{data:?}");
    assert!(
        data.notes
            .iter()
            .any(|note| note.contains("exited 2 after printing matches")),
        "{:?}",
        data.notes
    );
    // Behind a banner, a search that printed nothing still failed; so
    // does one whose count `wc -l` printed, or whose only output is its
    // own error through `2>&1`.
    for command in [
        "echo '== scan =='; grep -rn foo nothere 2>/dev/null | head -5",
        "mkdir -p src && grep -rn foo src nothere 2>/dev/null | wc -l",
        "grep -rn foo nothere 2>&1 | head -5",
    ] {
        let out = ran(command).await;
        assert_eq!(out.code, ToolCode::Error, "{command}: {out:?}");
    }
}

/// `grep -E 'eval(' … 2>/dev/null | head` threw grep's words away
/// and the result then said "stderr says which". The failing stage is run
/// again alone, and the error quotes what grep said and how to write the
/// pattern; the words are grep's (GNU and BSD say it differently), so the
/// test reads them as a line that starts `grep:`.
#[tokio::test]
async fn a_search_whose_stderr_was_discarded_is_explained_by_running_it_again() {
    let out = ran("grep -E 'eval(' -rn . 2>/dev/null | head").await;
    assert_eq!(out.code, ToolCode::Error, "{out:?}");
    let error = out.error.as_deref().unwrap_or_default();
    assert!(
        error.starts_with("search failed (exit 2), not zero matches"),
        "{error}"
    );
    let said = error
        .split('`')
        .find(|quoted| quoted.starts_with("grep: "))
        .unwrap_or_else(|| panic!("grep's own line is quoted: {error}"));
    assert!(
        said.contains("paren") || said.contains("Unmatched ("),
        "{said}"
    );
    assert!(error.contains("write `eval\\(` or use `-F`"), "{error}");
    assert!(!error.contains("stderr says"), "{error}");
    assert!(!error.contains("was discarded"), "{error}");
    assert!(error.contains("that stage said `grep: "), "{error}");
    // The probe did not touch the call's own result.
    let data = out.data.expect("ran");
    assert_eq!(data.exit, Some(0));
    assert_eq!(data.pipe_status, [2, 0], "{data:?}");
}

/// The probe re-runs the search alone and never moves the session's folder
/// or leaves a job behind.
#[tokio::test]
async fn the_probe_is_no_job_and_moves_nothing() {
    let dir = tempfile::tempdir().expect("temp workspace");
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let inner = Arc::new(Inner::unsandboxed(vec![dir.path().to_path_buf()]));
    let ctx = CapabilityContext::detached();
    let run = |command: &'static str| {
        let (inner, ctx) = (inner.clone(), ctx.clone());
        async move {
            run_bash(
                &inner,
                &ctx,
                command.to_string(),
                BashCaller::Model { background: false },
            )
            .await
        }
    };
    let moved = run("cd sub && pwd").await;
    assert!(moved.data.expect("ran").output.trim().ends_with("/sub"));
    let out = run("grep -E 'eval(' -rn . 2>/dev/null | head").await;
    let error = out.error.as_deref().unwrap_or_default();
    assert!(error.contains("write `eval\\(` or use `-F`"), "{error}");
    let after = run("pwd").await.data.expect("ran").output;
    assert!(after.trim().ends_with("/sub"), "{after}");
    assert!(JobBoard::of(&ctx.session.state).running().is_none());
    // A line that moved the shell before the search is not run again: the
    // folder it ran in is not the one it started in.
    let out = run("cd .. && grep -E 'eval(' -rn . 2>/dev/null | head").await;
    let error = out.error.as_deref().unwrap_or_default();
    assert!(
        error.contains("error output was discarded") && !error.contains("write `"),
        "{error}"
    );
}

/// The call's stderr is one for every stage: with a search in an earlier
/// pipeline, the first `grep:` line is that one's, and the failing stage
/// is run on its own to hear it.
#[tokio::test]
async fn another_searchs_error_line_is_not_quoted_for_the_failing_stage() {
    let out = ran("grep -rn foo missing_dir; grep -E 'eval(' -rn . 2>/dev/null | head").await;
    assert_eq!(out.code, ToolCode::Error, "{out:?}");
    let error = out.error.as_deref().unwrap_or_default();
    assert!(!error.contains("missing_dir"), "{error}");
    assert!(error.contains("that stage said `grep: "), "{error}");
    assert!(error.contains("write `eval\\(` or use `-F`"), "{error}");
    // Two searches in one pipeline, where only the first failed: its line
    // is quoted (the other exited 0 or 1 and printed none).
    let out = ran("grep -E 'eval(' /dev/null | grep -v target | head -3").await;
    let error = out.error.as_deref().unwrap_or_default();
    assert!(error.contains("it said `grep: "), "{error}");
}

/// An earlier search `&&` leads to the failing one exited 0 and wrote no
/// error: grep's own line in the result is the failing stage's, `cd`
/// before it or not (a line that moves the shell is not run again), and
/// nothing says the error output was discarded.
#[tokio::test]
async fn a_search_that_succeeded_before_the_failing_one_does_not_hide_its_error() {
    let out = ran("mkdir -p src && printf 'TODO\\n' > src/a.rs && cd . \
                       && grep -rln TODO src && grep -E 'eval(' -rn . | head")
    .await;
    // The first search's `-l` listing is on stdout, so this is the note of
    // a search that printed before it failed, not the error.
    let notes = out.data.expect("ran").notes.join("\n");
    assert!(notes.contains("it said `grep: "), "{notes}");
    assert!(notes.contains("write `eval\\(` or use `-F`"), "{notes}");
    assert!(!notes.contains("discarded"), "{notes}");
}

/// A search behind a wrapper (`nice grep`) is still a search whose error
/// is in the same stderr: its line is not quoted for the failing stage,
/// which is run on its own.
#[tokio::test]
async fn a_wrapped_search_before_the_failing_one_is_not_quoted_for_it() {
    let out = ran("nice grep -rn foo missing_dir_xyz; \
                       grep -E 'eval(' -rn . 2>/dev/null | head")
    .await;
    assert_eq!(out.code, ToolCode::Error, "{out:?}");
    let error = out.error.as_deref().unwrap_or_default();
    assert!(!error.contains("missing_dir_xyz"), "{error}");
    assert!(error.contains("that stage said `grep: "), "{error}");
    assert!(error.contains("write `eval\\(` or use `-F`"), "{error}");
}

/// Only a stage that sends its stderr away "discarded" it: when the line
/// moves the shell, so the stage cannot be run again, and its stderr is
/// not sent away but other searches share it, the result says the lines
/// cannot be tied to the stage.
#[tokio::test]
async fn an_unexplained_failure_says_discarded_only_of_a_stage_that_discarded() {
    let out = ran("cd . && grep a nothere_xyz; grep -E 'x(' -rn . | head").await;
    let error = out.error.as_deref().unwrap_or_default();
    assert!(!error.contains("discarded"), "{error}");
    assert!(error.contains("cannot be tied to that stage"), "{error}");
    assert!(!error.contains("stderr says"), "{error}");
    let out = ran("cd . && grep a nothere_xyz; grep -E 'x(' -rn . 2>/dev/null | head").await;
    let error = out.error.as_deref().unwrap_or_default();
    assert!(error.contains("its error output was discarded"), "{error}");
}

/// The wrapper rule for `;` with nothing redirected: `nice grep` before
/// the failing stage is a search whose error is in the same stderr, so
/// its line is not the failing stage's.
#[tokio::test]
async fn a_wrapped_search_is_not_quoted_for_the_next_stage_even_with_stderr_kept() {
    let out = ran("nice grep -rn foo missing_dir_xyz; grep -E 'eval(' -rn . | head").await;
    assert_eq!(out.code, ToolCode::Error, "{out:?}");
    let error = out.error.as_deref().unwrap_or_default();
    assert!(!error.contains("missing_dir_xyz"), "{error}");
    assert!(error.contains("that stage said `grep: "), "{error}");
    assert!(error.contains("write `eval\\(` or use `-F`"), "{error}");
}

/// A path the stage names that is not there is named from its words,
/// with nothing run again.
#[tokio::test]
async fn a_missing_path_is_named_without_a_probe() {
    let out = ran("grep -rn foo nothere_xyz 2>/dev/null | head").await;
    assert_eq!(out.code, ToolCode::Error, "{out:?}");
    let error = out.error.as_deref().unwrap_or_default();
    assert!(error.contains("`nothere_xyz` is not there"), "{error}");
    assert!(!error.contains("that stage said"), "{error}");
    assert!(!error.contains("stderr says"), "{error}");
    // Printed matches before it failed: a note that names it.
    let partial = ran("mkdir -p src && printf 'let foo = 1;\\n' > src/a.rs\n\
                           grep -rn foo src tests_xyz 2>/dev/null | head -5")
    .await;
    assert_eq!(partial.code, ToolCode::Ok, "{partial:?}");
    let notes = partial.data.expect("ran").notes;
    assert!(
        notes
            .iter()
            .any(|note| note.contains("`tests_xyz` is not there")),
        "{notes:?}"
    );
}

/// stderr that the line did not throw away is quoted as it is, with no
/// second run, and what was thrown away is never cited.
#[tokio::test]
async fn stderr_that_was_kept_is_quoted_and_discarded_stderr_is_never_cited() {
    let out = ran("grep -E 'eval(' /dev/null | grep -v target | head -3").await;
    let error = out.error.as_deref().unwrap_or_default();
    assert!(error.contains("it said `grep: "), "{error}");
    assert!(error.contains("write `eval\\(` or use `-F`"), "{error}");
    assert!(!error.contains("that stage said"), "{error}");
    // Her words come through `2>&1` just as well.
    let merged = ran("grep -rn foo nothere_xyz 2>&1 | head -3").await;
    let error = merged.error.as_deref().unwrap_or_default();
    assert!(
        error.contains("it said `grep: nothere_xyz: No such file or directory`"),
        "{error}"
    );
    // Nothing in the result that was static says what stderr said.
    for command in [
        "grep -E 'a(' /dev/null 2>/dev/null | head -2",
        "grep -rn foo nothere_xyz 2>/dev/null | wc -l",
    ] {
        let out = ran(command).await;
        let error = out.error.as_deref().unwrap_or_default();
        assert!(!error.contains("stderr says"), "{command}: {error}");
    }
}

/// A failure that is no search's, and a pipeline that only filters, are
/// left as they were: no probe, no new words.
#[tokio::test]
async fn a_failure_that_is_not_a_search_is_left_alone() {
    let out = ran("sh -c 'echo partial; exit 2' | tail -n 5").await;
    assert_eq!(out.code, ToolCode::Ok);
    assert!(out.error.is_none());
    let notes = out.data.expect("ran").notes;
    assert!(
        !notes.iter().any(|note| note.contains("search")),
        "{notes:?}"
    );
    // `cargo test | tail`: the earlier stage failed, and is no search.
    let tail = ran("sh -c 'echo test result: FAILED; exit 101' | tail -n 3").await;
    assert_eq!(tail.code, ToolCode::Ok, "{tail:?}");
    assert_eq!(tail.data.expect("ran").pipe_status, [101, 0]);
}

/// `LANG=C grep` is a search: matching nothing (exit 1) is no failure.
#[tokio::test]
async fn a_search_behind_an_assignment_or_sudo_is_a_search() {
    // `env -i` leaves Git Bash no `PATH` to find grep on.
    let through_env = if cfg!(windows) {
        "env -u LANG grep zzz /dev/null | head -3"
    } else {
        "env -i grep zzz /dev/null | head -3"
    };
    for command in ["LANG=C grep zzz /dev/null | head -3", through_env] {
        let quiet = ran(command).await;
        assert_eq!(quiet.code, ToolCode::Ok, "{command}: {quiet:?}");
        assert!(quiet.data.expect("ran").pipe_status.is_empty(), "{command}");
    }
    assert_eq!(
        bash_notes::search_stages("sudo -u build grep x . | head", 2),
        [true, false]
    );
}
