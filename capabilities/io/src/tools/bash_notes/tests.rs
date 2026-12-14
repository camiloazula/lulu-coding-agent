//! What a `bash` result's notes say: failed stages, searches, stderr, the head and target notes.

use super::*;

#[test]
fn a_failing_early_stage_is_found_and_sigpipe_is_not() {
    assert_eq!(pipe_failure(&[0, 0, 0], &[]), None);
    assert_eq!(
        pipe_failure(&[7], &[]),
        None,
        "no pipeline, no hidden stage"
    );
    assert_eq!(pipe_failure(&[], &[]), None);
    // `grep … | head`: grep ends on SIGPIPE when head has enough.
    assert_eq!(pipe_failure(&[141, 0], &[true, false]), None);
    let failure = pipe_failure(&[2, 0, 0], &[]).expect("stage 1 failed");
    assert_eq!(failure.failed, [1]);
    assert_eq!(failure.short(), "pipe: stage 1 exited 2");
    assert_eq!(failure.search_error(None), None, "not a search");
    let two = pipe_failure(&[1, 141, 3, 0], &[]).expect("stages 1 and 3 failed");
    assert_eq!(two.failed, [1, 3]);
    assert_eq!(two.short(), "pipe: stage 1 exited 1, stage 3 exited 3");
    let note = failure.note();
    assert!(
        note.contains("last stage's") && note.contains("2 0 0"),
        "{note}"
    );
}

/// What is said of a search whose words are nowhere: only a stage that
/// sent its stderr away "discarded" it, and no error line is claimed to
/// exist where the result holds none.
#[test]
fn what_is_said_when_nothing_says_why_follows_what_the_result_holds() {
    let mut failure = pipe_failure(&[2, 0], &[true, false]).expect("a failed search");
    let said = |failure: &PipeFailure| failure.search_error(None).expect("an error");
    assert!(said(&failure).contains("error output was discarded"));
    failure.unexplained = Unexplained::NoErrorLine;
    let error = said(&failure);
    assert!(
        error.contains("no error line from it reached this result"),
        "{error}"
    );
    assert!(
        !error.contains("tied") && !error.contains("discarded"),
        "{error}"
    );
    failure.unexplained = Unexplained::Untied;
    assert!(said(&failure).contains("cannot be tied to that stage"));
}

/// Turn 2 of session 1ead766d: `grep -E "…eval(" | grep -v … | grep -v …
/// | grep -v … | head -30` printed only its banner. The first grep could
/// not read its pattern (exit 2), and the three `grep -v` after it
/// matched nothing in no input (exit 1), and the result said `exit=0
/// (pipe: stage 1 exited 2, stage 2 exited 1, …)`: an `ok` that read as
/// no matches. A search that exits 2 fails the call; one that exits 1
/// found nothing, which is no failure to name.
#[test]
fn a_search_that_failed_is_an_error_and_one_that_matched_nothing_is_not() {
    let command = "cd /Users/camilo/Development/lulu-coding-agent\n\
         echo \"===== EVAL / RUNTIME / DYNAMIC =====\"\n\
         grep -rn --include=*.rs -E \"eval|eval\\(|eval_command|eval(\" . | grep -v '/target/' | grep -v '/tests/' | grep -v '\\.rs:.*//' | head -30";
    let searches = search_stages(command, 5);
    assert_eq!(searches, [true, true, true, true, false]);
    let failure = pipe_failure(&[2, 1, 1, 1, 0], &searches).expect("a failed search");
    assert_eq!(failure.failed, [1]);
    assert_eq!(failure.short(), "pipe: stage 1 exited 2");
    let error = failure.search_error(None).expect("a search error");
    assert!(
        error.starts_with("search failed (exit 2), not zero matches"),
        "{error}"
    );
    // Matching nothing is the answer of a search, not a failure.
    assert_eq!(
        pipe_failure(&[1, 1, 0], &search_stages("grep a . | grep -v b | head", 3)),
        None
    );
    // Not a search: the exit of 1 is a failure, and not a search's.
    let other = pipe_failure(&[1, 0], &search_stages("false | cat", 2)).expect("failed");
    assert_eq!(other.search_error(None), None);
    // A line whose last pipeline is not the one the codes are of.
    assert_eq!(search_stages("grep a . | head", 3), [false, false, false]);
}

#[test]
fn stderr_that_names_a_failure_under_exit_zero_is_noted() {
    for sign in [
        "command not found",
        "no matches found",
        "No such file or directory",
    ] {
        let note = failed_with_exit_zero(&format!("bash: x: {sign}\n")).expect(sign);
        assert!(note.contains(&format!("`{sign}`")), "{note}");
    }
    assert_eq!(failed_with_exit_zero("warning: unused variable\n"), None);
    assert_eq!(failed_with_exit_zero(""), None);
}

#[test]
fn the_head_note_is_said_only_at_exactly_the_limit() {
    let thirty = "hit\n".repeat(30);
    let notes = head_cap_notes("grep -rn x . | head -30", &thirty);
    let [note] = notes.as_slice() else {
        panic!("one note: {notes:?}");
    };
    assert!(note.starts_with("output stopped at `head -30`"), "{note}");
    assert!(note.contains("floors, not totals"), "{note}");
    assert!(note.contains("`text_search`"), "{note}");
    // The cap was not reached: the output is whole.
    assert!(head_cap_notes("grep -rn x . | head -30", "hit\n").is_empty());
    assert!(head_cap_notes("grep -rn x .", &thirty).is_empty());
}

/// Turn 2 of session 1ead766d ran five scans like this one, each behind
/// an `echo` banner, cut at 60 of 319, 60 of 1603, 40 of 1591, 40 of 853
/// and 40 of 2984 lines, and none got the note: the banner made the
/// output one line longer than the limit. In a line of two searches each
/// cut search is named by its banner.
#[test]
fn a_search_behind_a_banner_or_beside_another_gets_its_own_note() {
    let banner = "===== FILESYSTEM / PATH =====";
    let command = format!(
        "cd /Users/camilo/Development/lulu-coding-agent\necho \"{banner}\"\ngrep -rn \
         --include=*.rs -E \"fs::read|fs::write|fs::remove\" . | grep -v '/target/' | \
         grep -v '/tests/' | grep -v '\\.rs:.*//' | head -60"
    );
    let stdout = format!("{banner}\n{}", "./a.rs:1: fs::read\n".repeat(60));
    let notes = head_cap_notes(&command, &stdout);
    assert_eq!(notes.len(), 1, "{notes:?}");
    assert!(
        notes[0].starts_with(&format!(
            "the output after `{banner}` stopped at `head -60`"
        )),
        "{notes:?}"
    );
    let two = "echo '== env =='; grep -rn env . | head -40; echo '== net =='; \
               grep -rn net . | head -40";
    let stdout = format!(
        "== env ==\n{}== net ==\n{}",
        "x\n".repeat(40),
        "y\n".repeat(40)
    );
    let notes = head_cap_notes(two, &stdout);
    assert_eq!(notes.len(), 2, "{notes:?}");
    assert!(notes[1].contains("after `== net ==`"), "{notes:?}");
    // A search before any banner is named by its command.
    let notes = head_cap_notes(
        "grep -rn env . | head -2; echo '== net =='",
        "x\nx\n== net ==\n",
    );
    assert!(
        notes[0].starts_with("the output of `grep -rn env .`"),
        "{notes:?}"
    );
}

#[test]
fn a_search_that_goes_through_folders_is_known() {
    for line in [
        "find . -name '*.rs' | xargs wc -l",
        "cd x && grep -rn foo .",
        "grep -rniE 'a|b' src | head -30",
        "grep -R x .",
        "rg unwrap",
        "fd rs",
        "grep --recursive x .",
    ] {
        assert!(searches_folders(line), "{line}");
    }
    for line in ["grep foo file.txt", "ls -R", "cat a | grep b", "echo find"] {
        assert!(!searches_folders(line) || line == "echo find", "{line}");
    }
}

fn workspace_with_target(ignored: bool) -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("target/debug")).unwrap();
    if ignored {
        std::fs::write(dir.path().join(".gitignore"), "/target\n").unwrap();
    }
    dir
}

#[test]
fn paths_under_an_ignored_target_get_the_note() {
    let dir = workspace_with_target(true);
    let roots = [dir.path().to_path_buf()];
    let listing = "./src/main.rs\n./target/debug/build/x/out.rs\n";
    let note =
        target_note("find . -name '*.rs'", listing, Some(dir.path()), &roots).expect("a note");
    assert!(
        note.contains("`target/`") && note.contains("`text_search` skips"),
        "{note}"
    );
    let grep = "./target/debug/a.rs:12:fn x() {}\n";
    assert!(target_note("grep -rn fn .", grep, Some(dir.path()), &roots).is_some());
}

#[test]
fn no_target_note_when_it_would_be_false() {
    let dir = workspace_with_target(true);
    let roots = [dir.path().to_path_buf()];
    let listing = "./target/debug/build/x/out.rs\n";
    // The line already leaves the folder out, or looks in it on purpose.
    assert_eq!(
        target_note(
            "find . -not -path '*/target/*'",
            listing,
            Some(dir.path()),
            &roots
        ),
        None
    );
    assert_eq!(
        target_note(
            "find target -name '*.rs'",
            listing,
            Some(dir.path()),
            &roots
        ),
        None
    );
    // No such path in the output, or not a search.
    assert_eq!(
        target_note(
            "find . -name '*.rs'",
            "./src/main.rs\n",
            Some(dir.path()),
            &roots
        ),
        None
    );
    assert_eq!(
        target_note("cat log", listing, Some(dir.path()), &roots),
        None
    );
    // A `target` that git does not ignore is source, not build output.
    let kept = workspace_with_target(false);
    assert_eq!(
        target_note(
            "find . -name '*.rs'",
            listing,
            Some(kept.path()),
            &[kept.path().to_path_buf()]
        ),
        None
    );
    // A folder cargo made is build output even where no `.gitignore` says so.
    std::fs::write(kept.path().join("target/CACHEDIR.TAG"), "Signature").unwrap();
    assert!(target_note(
        "find . -name '*.rs'",
        listing,
        Some(kept.path()),
        &[kept.path().to_path_buf()]
    )
    .is_some());
}
