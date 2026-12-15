//! The poll guard: reads of a job's log held, the count started over, what is no poll.

use super::*;
use serde_json::json;
use std::path::PathBuf;

fn bash(command: &str) -> serde_json::Value {
    json!({ "command": command })
}

fn call<'a>(args: &'a serde_json::Value, roots: &'a [PathBuf]) -> Call<'a> {
    Call {
        tool: Some(ToolIdentity::Bash),
        args,
        roots,
        cwd: None,
    }
}

#[test]
fn the_third_read_of_the_jobs_log_is_held_and_so_are_the_ones_after() {
    let roots = [PathBuf::from("/work")];
    let mut polls = Polls::default();
    let job = "cargo test > /tmp/test.log 2>&1";
    for (command, held) in [
        ("tail -5 /tmp/test.log", false),
        ("sleep 20; tail -n 30 /tmp/test.log", false),
        ("cat /tmp/test.log", true),
        ("tail -3 /tmp/test.log", true),
    ] {
        let args = bash(command);
        assert_eq!(
            polls.note(1, job, call(&args, &roots)).is_some(),
            held,
            "{command}"
        );
    }
}

#[test]
fn a_new_job_a_clear_or_another_path_starts_the_count_over() {
    let roots = [PathBuf::from("/work")];
    let mut polls = Polls::default();
    let job = "make > build.log 2>&1";
    let read = bash("tail build.log");
    assert!(polls.note(1, job, call(&read, &roots)).is_none());
    assert!(polls.note(1, job, call(&read, &roots)).is_none());
    // A second job: its own count.
    assert!(polls.note(2, job, call(&read, &roots)).is_none());
    assert!(polls.note(2, job, call(&read, &roots)).is_none());
    polls.clear();
    assert!(polls.note(2, job, call(&read, &roots)).is_none());
    assert!(polls.note(2, job, call(&read, &roots)).is_none());
    let other = bash("tail /tmp/other.log");
    assert!(polls.note(2, job, call(&other, &roots)).is_none());
}

#[test]
fn a_source_file_is_no_poll_and_nor_is_a_call_that_is_no_read() {
    let roots = [PathBuf::from("/work")];
    let mut polls = Polls::default();
    let job = "cargo test";
    for command in [
        "cat src/main.rs",
        "cat src/main.rs",
        "cat src/main.rs",
        "echo hi",
        "echo $(tail x.log)",
        "grep error",
    ] {
        let args = bash(command);
        assert!(
            polls.note(1, job, call(&args, &roots)).is_none(),
            "{command}"
        );
    }
    // The `read` of a source file is no poll either, whatever the job's
    // command names: it is read in ranges as a matter of course.
    let source = json!({ "path": "src/main.rs", "start_line": 1 });
    let tool = Call {
        tool: Some(ToolIdentity::Read),
        args: &source,
        roots: &roots,
        cwd: None,
    };
    for _ in 0..4 {
        assert!(polls.note(1, "cargo run src/main.rs", tool).is_none());
    }
}

#[test]
fn the_read_tool_polling_the_jobs_log_is_counted_like_the_shell() {
    let roots = [PathBuf::from("/work")];
    let job = "cargo test > out.dat 2>&1";
    let read_of = |path: &str| json!({ "path": path });
    let log = read_of("/tmp/test.log");
    let output = read_of("out.dat");
    let mut polls = Polls::default();
    fn as_read<'a>(args: &'a serde_json::Value, roots: &'a [PathBuf]) -> Call<'a> {
        Call {
            tool: Some(ToolIdentity::Read),
            args,
            roots,
            cwd: None,
        }
    }
    // A log, a scratch file and the file the job redirects to are the
    // job's; two reads in the shell and one through `read` make three.
    let tail = bash("tail -n 5 /tmp/test.log");
    assert!(polls.note(1, job, call(&tail, &roots)).is_none());
    assert!(polls.note(1, job, as_read(&log, &roots)).is_none());
    assert_eq!(
        polls.note(1, job, as_read(&log, &roots)).as_deref(),
        Some("/tmp/test.log"),
        "the third read of one path, whichever tool made it"
    );
    for _ in 0..2 {
        assert!(polls.note(1, job, as_read(&output, &roots)).is_none());
    }
    assert_eq!(
        polls.note(1, job, as_read(&output, &roots)).as_deref(),
        Some("out.dat")
    );
}

#[test]
fn a_folder_a_manifest_and_a_piece_of_a_word_are_no_poll() {
    let roots = [PathBuf::from("/work")];
    let mut polls = Polls::default();
    // `.` is a substring of nearly every command; `data.json` and
    // `notes.txt` are as often read as written; `main` is a piece of
    // `domain`, not its word.
    let job = "cargo test --manifest-path Cargo.toml -- domain";
    for command in [
        "ls .",
        "ls .",
        "ls .",
        "ls ..",
        "ls /",
        "ls /",
        "ls /",
        "cat data.json",
        "cat data.json",
        "cat data.json",
        "cat notes.txt",
        "cat notes.txt",
        "cat notes.txt",
        "cat main",
        "cat main",
        "cat main",
    ] {
        let args = bash(command);
        assert!(
            polls.note(1, job, call(&args, &roots)).is_none(),
            "{command}"
        );
    }
    // A word of the job's command, whole, is the job's.
    let args = bash("head -3 Cargo.toml");
    assert!(polls.note(1, job, call(&args, &roots)).is_none());
    assert!(polls.note(1, job, call(&args, &roots)).is_none());
    assert!(polls.note(1, job, call(&args, &roots)).is_some());
    // So is the value of a flag.
    let job = "make --output-file=build.txt";
    let args = bash("cat build.txt");
    assert!(polls.note(2, job, call(&args, &roots)).is_none());
    assert!(polls.note(2, job, call(&args, &roots)).is_none());
    assert!(polls.note(2, job, call(&args, &roots)).is_some());
}

#[test]
fn the_path_is_the_last_operand_that_is_not_a_flag_or_a_count() {
    assert_eq!(read_path("tail", &["-n", "20", "app.log"]), Some("app.log"));
    assert_eq!(read_path("head", &["-5", "app.log"]), Some("app.log"));
    assert_eq!(read_path("tail", &["+10", "app.log"]), Some("app.log"));
    assert_eq!(read_path("tail", &["-f"]), None);
    assert_eq!(read_path("grep", &["-c", "ok", "app.log"]), Some("app.log"));
    assert_eq!(read_path("grep", &["ok"]), None);
    assert_eq!(read_path("cat", &["--", "-odd.log"]), Some("-odd.log"));
}
