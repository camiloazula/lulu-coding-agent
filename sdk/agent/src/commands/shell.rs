//! Your own shell command, `!cmd`, for every frontend
//! that has one: running it, and what becomes of its output.
//!
//! You typed the command, so it runs with no approval (it is your action, not
//! a tool call the model proposed). Each run ends with a choice made with its
//! output in front of you: save it into the conversation, or skip it. Save is
//! the default. The rules, once:
//!
//! - a run that ends between turns is printed at once; one that ends while a
//!   turn runs waits in the card, so it never lands between the agent's own
//!   steps, and a saved one is printed when the turn ends ([`Runs`]);
//! - sending a message, or queueing one, with the card up saves the runs;
//! - saved runs go with the next message sent, in the order they ran, each
//!   as a text part of its own after the message's words: the command,
//!   whether it succeeded, and its output cut to the window's tool-output
//!   budget with the head and the tail kept ([`Runs::take_parts`]);
//! - nothing is appended to the conversation by itself, and `@` mentions in
//!   the output are never expanded;
//! - `esc` (the stop button in the app) stops the runs still going: the run is
//!   dropped, which kills the shell and everything it started, and it ends as
//!   the stopped step ([`stopped`]), printed like any run but asking nothing,
//!   since there is no output to keep ([`Runs::start`], [`Runs::stop`]);
//! - the command runs in the session's own folder, the one its tools and its
//!   `bash` run in, never in the folder the program happens to have been
//!   started in (a window with several workspaces has one folder for each,
//!   and the Finder starts an app in `/`).
//!
//! The run is a [`Block`] like a tool's step, named [`LOCAL_RUN`], so every
//! frontend draws it with the step it already has.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use capabilities_core::{shell_program, ShellProgramError};
use model::{LabelTarget, ToolLabel};
use serde_json::{json, Value};
use tokio::sync::oneshot;

use crate::turn::{Block, ToolStatus, LOCAL_RUN};

mod runs;

pub use runs::{local_call_id, saved_call_id, Print, Runs, TakenRuns};

/// Hard cap on a `!cmd` so a runaway command (`!sleep 999`, `!cat /dev/zero`)
/// cannot tie up its task forever.
pub const TIMEOUT: Duration = Duration::from_mins(2);

/// The card shows at most this many of the last rows of the output.
pub const OUTPUT_ROWS: usize = 10;

/// The card's right-hand words: what saving, and sending, do with the runs.
pub const GOES_WITH: &str = "goes with your next message";

/// The label of the user's own `!command` row: `ShellRun` and the command.
#[must_use]
pub fn local_run_label(command: &str) -> ToolLabel {
    ToolLabel {
        verb: capabilities_core::ToolIdentity::Bash
            .display()
            .verb
            .into_owned(),
        target: command
            .lines()
            .next()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map_or(LabelTarget::None, |line| {
                LabelTarget::Text(line.to_string())
            }),
    }
}

/// The step a `!cmd` run ends with: a tool call that settled, its result in
/// the envelope every tool answers with (`error` for a failure, `summary`
/// for what it printed).
#[must_use]
pub fn local_tool_block(
    name: impl Into<String>,
    args: Value,
    status: ToolStatus,
    summary: impl Into<String>,
    elapsed_ms: Option<u64>,
) -> Block {
    let summary = summary.into();
    // A local command runs or fails; only the run's own guards hold a call.
    let result = if matches!(status, ToolStatus::Running | ToolStatus::Done) {
        json!({
            "code": "ok",
            "summary": summary,
        })
    } else {
        json!({
            "code": "error",
            "error": summary,
        })
    }
    .to_string();
    let command = args
        .get("command")
        .or_else(|| args.get("value"))
        .and_then(Value::as_str)
        .unwrap_or("");
    Block::ToolCall {
        call_id: "local-command".to_string(),
        name: name.into(),
        label: local_run_label(command),
        args,
        status,
        result: Some(result),
        progress: crate::turn::Progress::default(),
        elapsed_ms,
    }
}

/// The shell a `!cmd` runs in: `sh` on Unix; on Windows, which has none of its
/// own, the Git Bash the `bash` tool runs.
fn user_shell() -> Result<String, ShellProgramError> {
    if cfg!(windows) {
        shell_program()
    } else {
        Ok("sh".to_string())
    }
}

/// The step of a `!cmd` that was not run, for `why`.
fn not_run(command: &str, why: String) -> Block {
    local_tool_block(
        LOCAL_RUN,
        json!({ "value": command }),
        ToolStatus::Error,
        why,
        Some(0),
    )
}

/// Run `command` with `sh -c` (`bash -c` on Windows) in `folder`, the folder
/// the session works in, and give the step it ended as. A folder that is gone,
/// or a Windows with no Git Bash, ends as a failed step that says so: the
/// command is not run somewhere else instead. The shell and everything it
/// started (its process group, on Windows its job) are killed when this future is
/// dropped or `timeout` passes, so a cancelled run or a runaway one never
/// outlives the caller, `sleep 30; echo done` included. Its output is read with a
/// cap (the reader the `bash` tool uses): a `!yes` or an uncapped build log
/// must not grow memory for two minutes.
pub async fn run(command: String, folder: PathBuf, timeout: Duration) -> Block {
    let started = Instant::now();
    if !tokio::fs::metadata(&folder)
        .await
        .is_ok_and(|found| found.is_dir())
    {
        let why = crate::present::shell_folder_gone(&folder.to_string_lossy());
        return not_run(&command, why);
    }
    let shell = match user_shell() {
        Ok(shell) => shell,
        Err(error) => return not_run(&command, error.to_string()),
    };
    let mut process = tokio::process::Command::new(shell);
    process
        .arg("-c")
        .arg(&command)
        .current_dir(&folder)
        // Dropping the run at a timeout or a cancellation must terminate the
        // child instead of detaching it.
        .kill_on_drop(true);
    let outcome = tokio::time::timeout(
        timeout,
        capabilities_core::process::output_capped(&mut process),
    )
    .await;
    let (status, summary) = match outcome {
        Ok(Ok(output)) => {
            let out = String::from_utf8_lossy(&output.stdout).into_owned();
            let err = String::from_utf8_lossy(&output.stderr).into_owned();
            let printed = joined(&out, &err);
            if output.status.success() {
                (
                    ToolStatus::Done,
                    printed.unwrap_or_else(|| "exit 0".to_string()),
                )
            } else {
                let status = output
                    .status
                    .code()
                    .map_or_else(|| output.status.to_string(), |code| format!("exit {code}"));
                let summary =
                    printed.map_or(status.clone(), |printed| format!("{status}: {printed}"));
                (ToolStatus::Error, summary)
            }
        }
        Ok(Err(error)) => (ToolStatus::Error, error.to_string()),
        Err(_) => (
            ToolStatus::Error,
            format!("command timed out after {}s", timeout.as_secs()),
        ),
    };
    local_tool_block(
        LOCAL_RUN,
        json!({ "value": command }),
        status,
        summary,
        Some(u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX)),
    )
}

/// The step a `!cmd` run ends with when it was stopped before it ended: the
/// result a stopped step carries ([`crate::present::STEP_STOPPED`]), so every
/// frontend words it as the step of a turn you stopped. `elapsed_ms` is how
/// long it ran.
#[must_use]
pub fn stopped(command: &str, elapsed_ms: u64) -> Block {
    Block::ToolCall {
        call_id: "local-command".to_string(),
        name: LOCAL_RUN.to_string(),
        label: local_run_label(command),
        args: json!({ "value": command }),
        status: ToolStatus::Error,
        result: Some(crate::present::unfinished_step(
            crate::present::STEP_STOPPED,
        )),
        progress: crate::turn::Progress::default(),
        elapsed_ms: Some(elapsed_ms),
    }
}

/// The conversation a run was started in: [`Runs::clear`] begins a new one,
/// and the end of a run from an older one is ignored ([`Runs::ended`]), since
/// it belongs to a conversation that is gone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Epoch(u64);

/// How a `!cmd` run ended, and in which conversation it was started: on its
/// own, or stopped by you.
#[derive(Clone, Debug)]
pub enum Ended {
    /// It ended by itself (a success, a failure or the timeout): its output
    /// asks to be saved or skipped.
    Finished(Block, Epoch),
    /// You stopped it ([`stopped`]): nothing is asked.
    Stopped(Block, Epoch),
}

/// [`run`] until `stop` fires: then the run is dropped, which kills the shell
/// and everything it started, and the run ends as [`stopped`]. `None` when
/// `stop` was dropped without firing, the conversation having been left: the
/// run is dropped the same way and ends as nothing.
async fn run_until(
    command: String,
    folder: PathBuf,
    timeout: Duration,
    stop: oneshot::Receiver<()>,
    epoch: Epoch,
) -> Option<Ended> {
    let started = Instant::now();
    let ran = run(command.clone(), folder, timeout);
    tokio::select! {
        biased;
        asked = stop => asked.ok().map(|()| {
            Ended::Stopped(
                stopped(
                    &command,
                    u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                ),
                epoch,
            )
        }),
        block = ran => Some(Ended::Finished(block, epoch)),
    }
}

/// Stdout then stderr, each without its trailing blank lines, or `None` when
/// the command printed nothing.
fn joined(stdout: &str, stderr: &str) -> Option<String> {
    let output = [stdout.trim_end(), stderr.trim_end()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    (!output.is_empty()).then_some(output)
}

/// The notice for a run skipped after its row was printed: what
/// skipping did, in full.
#[must_use]
pub fn skipped(command: &str) -> String {
    format!("!{command} skipped, not saved into the conversation")
}

/// One finished `!cmd` run.
#[derive(Clone, Debug)]
pub struct ShellRun {
    /// Its step row, as `!cmd` draws it.
    pub block: Block,
    /// It ended while a turn ran: the tree may have been half-edited, so the
    /// model is told its output is a snapshot.
    pub during_turn: bool,
    /// Its row is in the conversation already.
    pub printed: bool,
}

impl ShellRun {
    /// The command, as typed after the `!`.
    #[must_use]
    pub fn command(&self) -> &str {
        match &self.block {
            Block::ToolCall { args, .. } => args
                .get("value")
                .and_then(Value::as_str)
                .unwrap_or_default(),
            _ => "",
        }
    }

    /// Whether it failed (a non-zero exit, a timeout, a spawn error).
    #[must_use]
    pub fn failed(&self) -> bool {
        matches!(
            &self.block,
            Block::ToolCall {
                status: ToolStatus::Error,
                ..
            }
        )
    }

    /// What it printed, or why it failed: the words its row shows.
    #[must_use]
    pub fn output(&self) -> String {
        let Block::ToolCall {
            result: Some(result),
            ..
        } = &self.block
        else {
            return String::new();
        };
        serde_json::from_str::<Value>(result)
            .ok()
            .and_then(|envelope| {
                envelope
                    .get("error")
                    .or_else(|| envelope.get("summary"))
                    .and_then(Value::as_str)
                    .map(str::to_string)
            })
            .unwrap_or_default()
    }

    /// How much it printed, as its row says it: `no output`, `1 line`,
    /// `31 lines`.
    #[must_use]
    pub fn size(&self) -> String {
        match self.output().lines().count() {
            0 => "no output".to_string(),
            1 => "1 line".to_string(),
            lines => format!("{lines} lines"),
        }
    }

    /// What the model reads of it, its output cut to `budget` characters
    /// (the tool-output budget of the window): the head and the tail kept,
    /// as an oversized tool result keeps them. [`SavedRun::read`] reads it
    /// back.
    #[must_use]
    pub fn for_model(&self, budget: usize) -> String {
        let when = if self.during_turn {
            DURING_TURN
        } else {
            BETWEEN_TURNS
        };
        let outcome = if self.failed() { FAILED } else { SUCCEEDED };
        format!(
            "{PREFIX}{when}; {outcome}.\n$ {}\n{FENCE}\n{}\n{CLOSE}",
            self.command(),
            clamp(&self.output(), budget),
        )
    }
}

/// How the text a saved run is sent as begins, ends its first line and opens
/// its output ([`ShellRun::for_model`]).
const PREFIX: &str = "The user ran a shell command ";
const BETWEEN_TURNS: &str = "before this message";
const DURING_TURN: &str =
    "while you were working on the last turn, so it may show files as they were then";
const SUCCEEDED: &str = "it succeeded";
const FAILED: &str = "it failed";
const FENCE: &str = "```text";
const CLOSE: &str = "```";

/// A saved `!cmd` run read back from the text part it was sent as
/// ([`Runs::take_parts`]): the command, whether it failed, and its output as
/// the message kept it (cut to the window's budget when it was long). What a
/// saved session shows of the run, as a live one showed it: its step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedRun {
    /// The command, as typed after the `!`.
    pub command: String,
    /// It failed (a non-zero exit, a timeout, a spawn error).
    pub failed: bool,
    /// What it printed, or why it failed: the words its row showed.
    pub output: String,
    /// Which run of the transcript it is, from 1, as
    /// `agent::turn::saved_turn::turns` reads them, so that its step's id
    /// ([`saved_call_id`]) is no other step's; 0 for a run read alone.
    pub n: u64,
}

impl SavedRun {
    /// The run `text` is, when it is the text of a saved run
    /// ([`ShellRun::for_model`]); `None` for any other text, your words included.
    #[must_use]
    pub fn read(text: &str) -> Option<Self> {
        let (header, body) = text.strip_prefix(PREFIX)?.split_once(".\n$ ")?;
        let (when, outcome) = header.split_once("; ")?;
        if when != BETWEEN_TURNS && when != DURING_TURN {
            return None;
        }
        let failed = match outcome {
            FAILED => true,
            SUCCEEDED => false,
            _ => return None,
        };
        let (command, output) = body.split_once(&format!("\n{FENCE}\n"))?;
        Some(Self {
            command: command.to_string(),
            failed,
            output: output.strip_suffix(&format!("\n{CLOSE}"))?.to_string(),
            n: 0,
        })
    }

    /// The step the run is shown as, the one a live run ended with
    /// ([`run`]), with no time: a saved run kept none. Its id is its own
    /// ([`saved_call_id`]), as a live run's is, so the trace and the detail
    /// view never take one run's step for another's.
    #[must_use]
    pub fn block(&self) -> Block {
        let mut block = local_tool_block(
            LOCAL_RUN,
            json!({ "value": self.command }),
            if self.failed {
                ToolStatus::Error
            } else {
                ToolStatus::Done
            },
            self.output.clone(),
            None,
        );
        if let Block::ToolCall { call_id, .. } = &mut block {
            *call_id = saved_call_id(self.n);
        }
        block
    }
}

/// `text` within `budget` characters: its head and tail, and how much was
/// cut between them. Text that fits is kept whole.
fn clamp(text: &str, budget: usize) -> String {
    let total = text.chars().count();
    if total <= budget {
        return text.to_string();
    }
    let head = budget * 2 / 3;
    let tail = budget - head;
    let start: String = text.chars().take(head).collect();
    let end: String = text.chars().skip(total - tail).collect();
    format!(
        "{start}\n[… {} characters cut …]\n{end}",
        total - head - tail
    )
}

/// The last rows of an output as the card shows them: at most
/// [`OUTPUT_ROWS`] in all. When there are more, the first of those rows is
/// the note `… N more lines` (N counts the row it stands in for), so the card
/// never grows past its rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputTail<'a> {
    /// Lines the card does not show, the note's `N`; `None` when all fit.
    pub more: Option<usize>,
    /// The rows after the note, in order.
    pub rows: Vec<&'a str>,
}

/// The tail of `output` the card shows (empty for no output).
#[must_use]
pub fn tail(output: &str) -> OutputTail<'_> {
    let rows: Vec<&str> = output.lines().collect();
    let shown = rows.len().min(OUTPUT_ROWS);
    if rows.len() > shown {
        OutputTail {
            more: Some(rows.len() - shown + 1),
            rows: rows[rows.len() - shown + 1..].to_vec(),
        }
    } else {
        OutputTail { more: None, rows }
    }
}

#[cfg(test)]
mod tests;
