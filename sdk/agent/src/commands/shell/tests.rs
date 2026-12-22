use capabilities_core::witness::Witness;
use model::Part;
use serde_json::json;

use super::*;

/// The step block a `!cmd` run ends with.
fn block(command: &str, status: ToolStatus, output: &str) -> Block {
    local_tool_block(
        LOCAL_RUN,
        json!({ "value": command }),
        status,
        output,
        Some(5),
    )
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
    let run = ShellRun {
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
        OutputTail {
            more: None,
            rows: vec!["row 1", "row 2", "row 3"]
        }
    );
    assert_eq!(
        tail(""),
        OutputTail {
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
        ShellRun {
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
    let finished = ShellRun {
        block: done,
        during_turn: false,
        printed: true,
    };
    assert_eq!(finished.command(), "echo hi");
    assert!(!finished.failed());
    assert_eq!(finished.output(), "hi");

    let failed = ShellRun {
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

    let quiet = ShellRun {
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
    let stopped = ShellRun {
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
        // A file it writes by a relative name says where it ran, whichever
        // way the shell spells a folder.
        let ran = ShellRun {
            block: run(
                "echo here > marker".to_string(),
                folder.path().to_path_buf(),
                TIMEOUT,
            )
            .await,
            during_turn: false,
            printed: true,
        };
        assert!(!ran.failed(), "{}", ran.output());
        assert!(folder.path().join("marker").exists());
        assert!(
            !started_in.join("marker").exists(),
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
    let ran = ShellRun {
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
    let ran = ShellRun {
        // `\` is an escape to the shell.
        block: run(
            format!("touch {}", marker.to_string_lossy().replace('\\', "/")),
            gone.clone(),
            TIMEOUT,
        )
        .await,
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
    let timed_out = ShellRun {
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

/// `script` run by a `bash` that has opened `witness`'s socket: a `!cmd`'s own
/// shell is `sh`, which on Linux has no `/dev/tcp`.
fn witnessed(witness: &Witness, script: &str) -> String {
    format!("bash -c '{}; {script}'", witness.line())
}

/// A stopped run kills the shell and the `sleep` it started, and ends as
/// the stopped step.
#[tokio::test]
async fn a_stopped_run_kills_the_shell_and_its_child_and_ends_as_the_stopped_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut runs = Runs::default();
    let mut witness = Witness::bind().await.unwrap();
    let command = witnessed(&witness, "sleep 30 & echo >&3; wait");
    let task = tokio::spawn(runs.start(command.clone(), dir.path().to_path_buf(), TIMEOUT));
    witness.said().await.expect("the child is started");
    assert!(runs.is_running());

    assert!(runs.stop());
    let ended = tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .expect("a stopped run ends")
        .expect("the task did not panic")
        .expect("a stop ends the run as a step");
    assert!(runs.is_running(), "going until its end is handed in");
    let Ended::Stopped(block, epoch) = ended else {
        panic!("{ended:?}");
    };
    runs.ended(Ended::Stopped(block.clone(), epoch), false);
    assert!(!runs.is_running());
    assert!(!runs.stop(), "nothing is going");
    let run = ShellRun {
        block,
        during_turn: false,
        printed: true,
    };
    assert_eq!(run.command(), command);
    assert!(run.failed());
    assert_eq!(run.output(), crate::present::STEP_STOPPED);

    witness.gone().await.expect("nothing outlives the run");
}

/// A run nobody stops ends as itself. Going until its end is handed in, even
/// when it is done, it takes the press of `esc` and the turn is not stopped.
#[tokio::test]
async fn a_run_nobody_stops_finishes_as_itself() {
    let dir = tempfile::tempdir().unwrap();
    let mut runs = Runs::default();
    let run = runs.start("echo hi".to_string(), dir.path().to_path_buf(), TIMEOUT);
    let ended = tokio::time::timeout(Duration::from_secs(10), run)
        .await
        .expect("a command that prints ends");
    let Some(Ended::Finished(block, epoch)) = ended else {
        panic!("{ended:?}");
    };

    // It is done, but its end is not handed in: it is still the run `esc`
    // answers, so the press is used up here and never reaches the turn.
    assert!(runs.is_running());
    assert!(runs.stop(), "the press is the run's");
    let printed = runs.ended(Ended::Finished(block, epoch), true);
    assert!(printed.is_empty(), "it waits out the turn");
    assert!(runs.is_asking(), "its card asks as normal");
    assert!(!runs.is_running());
    assert!(!runs.stop(), "the next press is the turn's");
}

/// A conversation left drops a run going, and the run ends as nothing.
#[tokio::test]
async fn a_conversation_left_kills_a_run_going_and_ends_it_as_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let mut runs = Runs::default();
    let mut witness = Witness::bind().await.unwrap();
    let task = tokio::spawn(runs.start(
        witnessed(&witness, "echo >&3; sleep 30"),
        dir.path().to_path_buf(),
        TIMEOUT,
    ));
    witness.said().await.expect("the run is going");
    runs.clear();
    assert!(!runs.is_running());
    let ended = tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .expect("ends")
        .expect("no panic");
    assert!(ended.is_none(), "{ended:?}");
    witness.gone().await.expect("nothing outlives the run");
}

/// A stopped run asks nothing. Between turns its row is printed at once;
/// during a turn it waits, and is printed with the saved runs when the turn
/// ends. It is never sent with a message.
#[test]
fn a_stopped_run_is_printed_and_asks_nothing() {
    let mut runs = Runs::default();
    let printed = runs.ended(
        Ended::Stopped(stopped("sleep 30", 900), Epoch::default()),
        false,
    );
    assert_eq!(commands(&printed), ["sleep 30"]);
    assert!(!runs.is_asking());

    let printed = runs.ended(Ended::Stopped(stopped("make", 400), Epoch::default()), true);
    assert!(printed.is_empty(), "not between the agent's steps");
    assert!(!runs.is_asking());
    assert_eq!(commands(&runs.print_saved()), ["make"]);
    assert!(runs.print_saved().is_empty(), "printed once");
    assert!(runs.take_parts(false, 10_000).parts.is_empty());

    runs.ended(Ended::Stopped(stopped("make", 400), Epoch::default()), true);
    runs.clear();
    assert!(
        runs.print_saved().is_empty(),
        "a conversation left drops it"
    );
}

/// A run that finished asks, as it always did.
#[test]
fn a_finished_run_still_asks() {
    let mut runs = Runs::default();
    let printed = runs.ended(
        Ended::Finished(block("ls", ToolStatus::Done, "a"), Epoch::default()),
        false,
    );
    assert_eq!(commands(&printed), ["ls"]);
    assert!(runs.is_asking());
}

/// The end of a run from a conversation left is ignored: it is not counted,
/// printed or asked about, so it cannot lower the count of the run started
/// since, and `esc` still stops that one.
#[tokio::test]
async fn a_stale_end_does_not_count_print_or_ask() {
    let dir = tempfile::tempdir().unwrap();
    let mut runs = Runs::default();
    let first = runs.start("echo old".to_string(), dir.path().to_path_buf(), TIMEOUT);
    let stale = tokio::time::timeout(Duration::from_secs(10), first)
        .await
        .expect("a command that prints ends")
        .expect("it ended");

    runs.clear();
    let mut witness = Witness::bind().await.unwrap();
    let command = witnessed(&witness, "echo >&3; sleep 30");
    let second = tokio::spawn(runs.start(command.clone(), dir.path().to_path_buf(), TIMEOUT));
    witness.said().await.expect("the second run is going");

    assert!(
        runs.ended(stale, false).is_empty(),
        "nothing lands in the new conversation"
    );
    assert!(!runs.is_asking());
    assert!(runs.is_running(), "the second run is still going");

    assert!(runs.stop());
    let ended = tokio::time::timeout(Duration::from_secs(10), second)
        .await
        .expect("the second run was stopped")
        .expect("no panic")
        .expect("ended");
    assert!(matches!(ended, Ended::Stopped(..)), "{ended:?}");
    assert_eq!(commands(&runs.ended(ended, false)), [command]);
    assert!(!runs.is_running());
    witness.gone().await.expect("nothing outlives the run");
}

/// Each run's step has an id of its own, so the trace and the pane never take
/// one run for another; the last run ended is handed over once.
#[test]
fn each_run_has_an_id_of_its_own() {
    let mut runs = Runs::default();
    let first = runs.finished(block("ls", ToolStatus::Done, "a"), false);
    assert_eq!(
        runs.take_last().as_ref().and_then(Block::call_id),
        Some(local_call_id(1).as_str())
    );
    assert!(runs.take_last().is_none(), "once");
    let second = runs.finished(block("ls", ToolStatus::Done, "a"), true);
    assert!(second.is_empty(), "a run during a turn waits");
    let last = runs.take_last().expect("the run that ended");
    assert_eq!(first[0].call_id(), Some(local_call_id(1).as_str()));
    assert_eq!(last.call_id(), Some(local_call_id(2).as_str()));
    // A conversation left keeps counting: an id is never given twice.
    runs.clear();
    runs.finished(block("ls", ToolStatus::Done, "a"), false);
    assert_eq!(
        runs.take_last().as_ref().and_then(Block::call_id),
        Some(local_call_id(3).as_str())
    );
}
