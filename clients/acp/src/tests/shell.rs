//! A `!cmd` run by lulu: what it shows, as the TUI shows it, and where it runs.

use super::*;

/// What the call's update carries: its status, its title and its one text.
async fn local_shell(
    command: &str,
    folder: &std::path::Path,
    timeout: Duration,
) -> (ToolCallStatus, String, String) {
    let (_state, running, _ops) = state_running(&SessionId::new("thread-a"));
    let run = running
        .start_shell(command, folder.to_path_buf(), timeout)
        .expect("the prompt was not cancelled");
    let (fields, stop) = terminal::settle_local_shell(&running, command, folder, run).await;
    assert_eq!(stop, StopReason::EndTurn);
    let text = match fields.content.as_deref() {
        Some(
            [ToolCallContent::Content(Content {
                content: ContentBlock::Text(text),
                ..
            })],
        ) => text.text.clone(),
        other => panic!("one text content, got {other:?}"),
    };
    (
        fields.status.expect("a status"),
        fields.title.expect("a title"),
        text,
    )
}

/// What the TUI shows for the same command: the step row's words and the
/// rows under it, from the step `agent::shell::run` ends with.
async fn tui_shows(command: &str, folder: &std::path::Path, timeout: Duration) -> (String, String) {
    let block = agent::shell::run(command.to_string(), folder.to_path_buf(), timeout).await;
    let agent::turn::Block::ToolCall {
        name,
        label,
        status,
        result,
        ..
    } = block
    else {
        panic!("a step");
    };
    let rows = agent::turn::steps::output(&name, status, result.as_deref())
        .into_iter()
        .map(|(row, _)| row)
        .collect::<Vec<_>>()
        .join("\n");
    (label.text(), rows)
}

/// A `!cmd` that exits 0 and prints something shows what it printed.
#[tokio::test]
async fn a_local_shell_run_shows_what_it_printed() {
    let folder = std::env::temp_dir();
    let (status, title, text) =
        local_shell("printf acp-bang", &folder, agent::shell::TIMEOUT).await;
    assert_eq!(status, ToolCallStatus::Completed);
    assert!(title.starts_with("Run printf acp-bang · "), "{title}");
    assert_eq!(text, "acp-bang");
}

/// A line ending the command printed as `\r\n` is shown as the TUI shows it,
/// a row to a line: the step's rows, not the raw summary.
#[tokio::test]
async fn a_local_shell_run_shows_its_lines_as_the_tui_does() {
    let folder = std::env::temp_dir();
    let command = "printf 'a\\r\\nb'";
    let (_, _, text) = local_shell(command, &folder, agent::shell::TIMEOUT).await;
    assert_eq!(text, "a\nb");
    let (_, rows) = tui_shows(command, &folder, agent::shell::TIMEOUT).await;
    assert_eq!(text, rows);
}

/// Exit 0 with no output says `exit 0`, the SDK's words, as the TUI's row.
#[tokio::test]
async fn a_local_shell_run_with_no_output_says_exit_0() {
    let folder = std::env::temp_dir();
    let (status, title, text) = local_shell("true", &folder, agent::shell::TIMEOUT).await;
    assert_eq!(status, ToolCallStatus::Completed);
    assert_eq!(text, "exit 0");
    let (label, rows) = tui_shows("true", &folder, agent::shell::TIMEOUT).await;
    assert!(title.starts_with(&format!("{label} · ")), "{title}");
    assert_eq!(text, rows);
}

/// A non-zero exit fails with `exit N`, and with the output after it.
#[tokio::test]
async fn a_local_shell_run_that_exits_non_zero_fails_with_its_exit() {
    let folder = std::env::temp_dir();
    for (command, wanted) in [
        ("exit 7", "exit 7"),
        ("echo out; echo err >&2; exit 3", "exit 3: out\nerr"),
    ] {
        let (status, _, text) = local_shell(command, &folder, agent::shell::TIMEOUT).await;
        assert_eq!(status, ToolCallStatus::Failed, "{command}");
        assert_eq!(text, wanted, "{command}");
        let (_, rows) = tui_shows(command, &folder, agent::shell::TIMEOUT).await;
        assert_eq!(text, rows, "{command}");
    }
}

/// A command that runs past the timeout is killed and fails with the SDK's
/// words for it.
#[tokio::test]
async fn a_local_shell_run_past_its_timeout_fails() {
    let folder = std::env::temp_dir();
    let timeout = Duration::from_millis(100);
    let (status, _, text) = local_shell("sleep 30", &folder, timeout).await;
    assert_eq!(status, ToolCallStatus::Failed);
    assert_eq!(text, "command timed out after 0s");
    let (_, rows) = tui_shows("sleep 30", &folder, timeout).await;
    assert_eq!(text, rows);
}

/// A folder that is gone is not run in: the step says so, as the TUI's does.
#[tokio::test]
async fn a_local_shell_run_in_a_missing_folder_is_not_run() {
    let folder = std::env::temp_dir().join(format!("lulu-acp-gone-{}", std::process::id()));
    let (status, _, text) = local_shell("pwd", &folder, agent::shell::TIMEOUT).await;
    assert_eq!(status, ToolCallStatus::Failed);
    assert_eq!(text, present::shell_folder_gone(&folder.to_string_lossy()));
    let (_, rows) = tui_shows("pwd", &folder, agent::shell::TIMEOUT).await;
    assert_eq!(text, rows);
}

/// A `!cmd` runs in the folder it is given: two sessions of one server have
/// a folder each.
#[tokio::test]
async fn a_local_shell_run_is_in_the_folder_it_is_given() {
    for which in 0..2 {
        let folder = std::env::temp_dir().join(format!(
            "lulu-acp-shell-folder-{}-{which}",
            std::process::id()
        ));
        std::fs::create_dir_all(&folder).unwrap();
        // Git Bash's `pwd` names its own mount (`/tmp/…`); `-W` names the
        // Windows folder.
        let line = if cfg!(windows) { "pwd -W" } else { "pwd" };
        let (status, _, text) = local_shell(line, &folder, agent::shell::TIMEOUT).await;
        let wanted = dunce::canonicalize(&folder).unwrap();
        assert_eq!(status, ToolCallStatus::Completed, "{text}");
        let ran_in = dunce::canonicalize(&text).expect("a folder");
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(ran_in, wanted, "{text}");
    }
}
