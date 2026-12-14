//! A folder's git status: a command past its limit, a missing program, the porcelain text.

use super::*;

/// A command that ends after `limit` is killed and says it did not end;
/// one that ends in time is read whole.
#[cfg(unix)]
#[test]
fn a_command_that_runs_past_its_limit_is_stopped() {
    use std::process::Command;
    use std::time::Instant;

    let started = Instant::now();
    let mut slow = Command::new("sleep");
    slow.arg("30");
    let stopped = super::super::manage::output_within(slow, Duration::from_millis(200)).unwrap();
    assert!(stopped.is_none(), "stopped, not waited for");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "killed at its limit, not at the end of the sleep"
    );

    let mut quick = Command::new("echo");
    quick.arg("done");
    let output = super::super::manage::output_within(quick, Duration::from_secs(10))
        .unwrap()
        .expect("it ended in time");
    assert!(output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "done");
}

#[test]
fn a_missing_program_is_an_error_and_a_gone_folder_is_no_state() {
    let mut missing = std::process::Command::new("lulu-no-such-program");
    missing.arg("x");
    assert!(super::super::manage::output_within(missing, Duration::from_secs(1)).is_err());
    let gone = Path::new("/lulu/no/such/folder");
    assert_eq!(status_within(gone, None, Duration::from_secs(1)), Ok(None));
}

/// The lines git prints for `--porcelain=v2 --branch`, as the file's own
/// docs list them: a header with the branch (and its upstream and counts),
/// then one line for each changed file, whatever its kind.
#[test]
fn the_porcelain_text_gives_the_branch_the_counts_and_one_file_to_a_line() {
    let text = "# branch.oid 1234abcd\n\
        # branch.head main\n\
        # branch.upstream origin/main\n\
        # branch.ab +3 -1\n\
        1 .M N... 100644 100644 100644 aaa bbb src/a b.rs\n\
        2 R. N... 100644 100644 100644 aaa bbb R100 new name.rs\told name.rs\n\
        u UU N... 100644 100644 100644 100644 aaa bbb ccc conflict.rs\n\
        ? notes with spaces.txt\n";
    assert_eq!(
        read(text),
        Read {
            branch: Some("main".to_string()),
            changed: 4,
            ahead: Some(3),
        }
    );
    // No commit yet: git says `(initial)`; nothing has an upstream.
    let fresh = "# branch.oid (initial)\n# branch.head main\n";
    assert_eq!(
        read(fresh),
        Read {
            branch: Some("main".to_string()),
            changed: 0,
            ahead: None,
        }
    );
    // Detached: no branch. An upstream that is gone has no counts.
    let detached = "# branch.oid abc\n# branch.head (detached)\n";
    assert_eq!(read(detached).branch, None);
    let gone = "# branch.oid abc\n# branch.head topic\n# branch.upstream origin/topic\n";
    assert_eq!(
        read(gone).ahead,
        None,
        "no counts for an upstream that is gone"
    );
}
