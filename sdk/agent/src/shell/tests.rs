use serde_json::json;

use super::*;

/// The step block a `!cmd` run ends with.
fn block(cmd: &str, status: ToolStatus, output: &str) -> Block {
    local_tool_block(LOCAL_RUN, json!({ "value": cmd }), status, output, Some(5))
}

/// The texts of the parts a sent message carries.
fn texts(parts: &[Part]) -> Vec<String> {
    parts
        .iter()
        .map(|part| match part {
            Part::Text { content } => content.to_string(),
            other => format!("{other:?}"),
        })
        .collect()
}

fn commands(blocks: &[Block]) -> Vec<String> {
    blocks
        .iter()
        .filter_map(|block| match block {
            Block::ToolCall { args, .. } => args
                .get("value")
                .and_then(Value::as_str)
                .map(str::to_string),
            _ => None,
        })
        .collect()
}

/// Between turns a run is printed at once and asks; saving it sends it with
/// the next message: the command, that it succeeded, and its output. The
/// card is gone.
#[test]
fn a_run_between_turns_is_printed_then_saved_with_the_next_message() {
    let mut runs = Runs::default();
    let printed = runs.finished(block("ls", ToolStatus::Done, "a.rs\nb.rs"), false);
    assert_eq!(commands(&printed), ["ls"]);
    assert!(runs.is_asking());

    assert!(runs.save(false).is_empty(), "printed once");
    assert!(!runs.is_asking());
    let taken = runs.take_parts(false, 10_000);
    assert!(taken.print.is_empty());
    let parts = texts(&taken.parts);
    assert_eq!(parts.len(), 1);
    assert!(
        parts[0].contains("before this message; it succeeded."),
        "{}",
        parts[0]
    );
    assert!(
        parts[0].contains("$ ls\n```text\na.rs\nb.rs\n```"),
        "{}",
        parts[0]
    );
    assert!(runs.take_parts(false, 10_000).parts.is_empty(), "sent once");
}

/// Skipping leaves a printed run out: a notice says so, and nothing goes
/// with the next message.
#[test]
fn a_run_skipped_says_so_and_is_never_sent() {
    let mut runs = Runs::default();
    runs.finished(block("env", ToolStatus::Done, "TOKEN=x"), false);
    assert_eq!(
        runs.skip(),
        ["!env skipped, not saved into the conversation"]
    );
    assert!(!runs.is_asking());
    assert!(runs.take_parts(false, 10_000).parts.is_empty());
}

/// During a turn a run waits in the card, never printed between the agent's
/// steps. Saved, it is printed when the turn ends, and the model is told it
/// may show files as they were.
#[test]
fn a_run_during_a_turn_waits_and_is_printed_when_the_turn_ends() {
    let mut runs = Runs::default();
    let printed = runs.finished(
        block("cargo test", ToolStatus::Error, "exit 101: 1 failed"),
        true,
    );
    assert!(printed.is_empty(), "not between the agent's steps");
    assert!(
        runs.save(true).is_empty(),
        "the turn still runs, so nothing is printed"
    );

    let printed = runs.print_saved();
    assert_eq!(commands(&printed), ["cargo test"]);
    assert!(runs.print_saved().is_empty(), "printed once");
    let parts = texts(&runs.take_parts(false, 10_000).parts);
    assert!(
        parts[0].contains("while you were working on the last turn")
            && parts[0].contains("it failed")
            && parts[0].contains("exit 101: 1 failed"),
        "{}",
        parts[0]
    );
}

/// Skipped during a turn, a run leaves nothing behind.
#[test]
fn a_run_skipped_during_a_turn_leaves_nothing() {
    let mut runs = Runs::default();
    runs.finished(block("env", ToolStatus::Done, "TOKEN=x"), true);
    assert!(runs.skip().is_empty());
    assert!(runs.print_saved().is_empty());
    assert!(runs.take_parts(false, 10_000).parts.is_empty());
}

/// Sending is saving: a message sent with the card up takes its runs, in the
/// order they ran, and one still unprinted lands above the message.
#[test]
fn sending_saves_every_run_asking_in_order() {
    let mut runs = Runs::default();
    runs.finished(block("pwd", ToolStatus::Done, "/work"), false);
    runs.save(false);
    runs.finished(block("whoami", ToolStatus::Done, "me"), true);
    runs.finished(block("date", ToolStatus::Done, "today"), false);
    let taken = runs.take_parts(false, 10_000);
    assert_eq!(commands(&taken.print), ["whoami"], "above the message");
    let parts = texts(&taken.parts);
    assert_eq!(parts.len(), 3);
    for (part, command) in parts.iter().zip(["pwd", "whoami", "date"]) {
        assert!(part.contains(&format!("$ {command}\n")), "{part}");
    }
    assert!(!runs.is_asking());
}

/// A conversation left takes its runs with it.
#[test]
fn a_conversation_left_drops_the_runs() {
    let mut runs = Runs::default();
    runs.finished(block("ls", ToolStatus::Done, "a"), false);
    runs.save(false);
    runs.finished(block("pwd", ToolStatus::Done, "/"), false);
    runs.clear();
    assert!(!runs.is_asking());
    assert!(runs.take_parts(false, 10_000).parts.is_empty());
}

/// Output over the budget keeps its head and its tail and names the cut.
#[test]
fn an_output_over_the_budget_keeps_head_and_tail() {
    let output = ["000", "001"]
        .into_iter()
        .map(str::to_string)
        .chain((2..100).map(|_| "mmm".to_string()))
        .chain(["098".to_string(), "099".to_string()])
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let run = Run {
        block: block("seq", ToolStatus::Done, &output),
        during_turn: false,
        printed: true,
    };
    let sent = run.for_model(60);
    assert!(sent.contains("000\n001"), "{sent}");
    assert!(sent.contains("characters cut …]"), "{sent}");
    assert!(sent.contains("098\n099"), "{sent}");
}

#[test]
fn the_card_shows_the_last_rows_after_a_note_of_what_it_leaves_out() {
    let all = (1..=3)
        .map(|n| format!("row {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    assert_eq!(
        tail(&all),
        Tail {
            more: None,
            rows: vec!["row 1", "row 2", "row 3"]
        }
    );
    assert_eq!(
        tail(""),
        Tail {
            more: None,
            rows: Vec::new()
        }
    );
    let long = (1..=31)
        .map(|n| format!("row {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    let shown = tail(&long);
    assert_eq!(
        shown.more,
        Some(22),
        "21 lines left out and the one the note stands in for"
    );
    assert_eq!(shown.rows.len(), OUTPUT_ROWS - 1);
    assert_eq!(shown.rows.last(), Some(&"row 31"));
}

#[test]
fn a_run_says_how_much_it_printed() {
    let size = |output: &str| {
        Run {
            block: block("x", ToolStatus::Done, output),
            during_turn: false,
            printed: false,
        }
        .size()
    };
    assert_eq!(size(""), "no output");
    assert_eq!(size("a"), "1 line");
    assert_eq!(size("a\nb"), "2 lines");
}

#[tokio::test]
async fn a_command_ends_as_a_step_with_its_output_or_its_exit() {
    let done = run("echo hi".to_string(), std::env::temp_dir(), TIMEOUT).await;
    let finished = Run {
        block: done,
        during_turn: false,
        printed: true,
    };
    assert_eq!(finished.command(), "echo hi");
    assert!(!finished.failed());
    assert_eq!(finished.output(), "hi");

    let failed = Run {
        block: run(
            "echo no >&2; exit 3".to_string(),
            std::env::temp_dir(),
            TIMEOUT,
        )
        .await,
        during_turn: false,
        printed: true,
    };
    assert!(failed.failed());
    assert_eq!(failed.output(), "exit 3: no");

    let quiet = Run {
        block: run("true".to_string(), std::env::temp_dir(), TIMEOUT).await,
        during_turn: false,
        printed: true,
    };
    assert_eq!(quiet.output(), "exit 0");
}

/// A `!cmd` stopped before it ended is the step of a stopped turn: failed,
/// with the words every frontend gives a step that was stopped.
#[test]
fn a_command_stopped_ends_as_a_stopped_step() {
    let stopped = Run {
        block: stopped("sleep 30", 1500),
        during_turn: false,
        printed: true,
    };
    assert_eq!(stopped.command(), "sleep 30");
    assert!(stopped.failed());
    assert_eq!(stopped.output(), crate::present::STEP_STOPPED);
    let Block::ToolCall {
        result, elapsed_ms, ..
    } = &stopped.block
    else {
        panic!("a step");
    };
    assert!(crate::present::is_unfinished_step(
        result.as_deref().unwrap()
    ));
    assert_eq!(*elapsed_ms, Some(1500));
}

/// A `!cmd` runs in the folder of the session it was typed in, never in the
/// folder the program was started in: a window with two workspaces runs each
/// one's commands in its own.
#[tokio::test]
async fn a_command_runs_in_the_folder_it_is_given() {
    let started_in = std::env::current_dir().unwrap();
    for _ in 0..2 {
        let folder = tempfile::tempdir().unwrap();
        let ran = Run {
            block: run("pwd".to_string(), folder.path().to_path_buf(), TIMEOUT).await,
            during_turn: false,
            printed: true,
        };
        assert!(!ran.failed(), "{}", ran.output());
        // `pwd` prints the folder as the file system names it.
        let wanted = folder.path().canonicalize().unwrap();
        assert_eq!(ran.output(), wanted.to_string_lossy());
        assert_ne!(
            std::path::Path::new(&ran.output()),
            started_in.canonicalize().unwrap(),
            "not the folder the test was started in"
        );
    }
}

/// A command the shell remembers nothing of: a relative path in it is the
/// folder's, so `!ls` lists the session's files.
#[tokio::test]
async fn a_relative_path_is_the_session_folders() {
    let folder = tempfile::tempdir().unwrap();
    std::fs::write(folder.path().join("only-here.txt"), "x").unwrap();
    let ran = Run {
        block: run("ls".to_string(), folder.path().to_path_buf(), TIMEOUT).await,
        during_turn: false,
        printed: true,
    };
    assert_eq!(ran.output(), "only-here.txt");
}

/// A folder that is gone is said, and the command is not run anywhere else.
#[tokio::test]
async fn a_command_in_a_folder_that_is_gone_is_not_run() {
    let parent = tempfile::tempdir().unwrap();
    let gone = parent.path().join("gone");
    let marker = parent.path().join("ran");
    let ran = Run {
        block: run(format!("touch {}", marker.display()), gone.clone(), TIMEOUT).await,
        during_turn: false,
        printed: true,
    };
    assert!(ran.failed());
    assert_eq!(
        ran.output(),
        crate::present::shell_folder_gone(&gone.to_string_lossy())
    );
    assert!(!marker.exists(), "nothing ran");
}

#[tokio::test]
async fn a_command_that_runs_too_long_is_killed() {
    let timed_out = Run {
        block: run(
            "sleep 30".to_string(),
            std::env::temp_dir(),
            Duration::from_millis(50),
        )
        .await,
        during_turn: false,
        printed: true,
    };
    assert!(timed_out.failed());
    assert!(
        timed_out.output().contains("timed out"),
        "{}",
        timed_out.output()
    );
}

#[test]
fn the_row_is_the_step_every_frontend_draws() {
    let Block::ToolCall { name, label, .. } =
        block("cargo test\nsecond line", ToolStatus::Done, "ok")
    else {
        panic!("a step");
    };
    assert_eq!(name, LOCAL_RUN);
    assert_eq!(label.text(), "Run cargo test");
}

#[test]
fn output_keeps_every_line_of_both_streams() {
    assert_eq!(
        joined("AGENTS.md\nCargo.toml\n", "warning\n"),
        Some("AGENTS.md\nCargo.toml\nwarning".to_string())
    );
    assert_eq!(joined("\n", ""), None, "nothing printed");
}
