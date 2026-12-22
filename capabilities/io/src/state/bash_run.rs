//! What a `bash` run is made of: the command as started, its limits, how
//! it ended, the job's sandbox refusal, the wrapper and its trailer.

#[cfg(test)]
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use capabilities_core::jobs::{JobOrigin, JobReport, Output, Phase, ShellProcess};
use capabilities_core::sandbox::Refusal;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{ShellFlavor, ShellProgramError};

use super::{CWD_MARKER, PIPE_MARKER};
use crate::sandbox::Allowed;

#[derive(Debug)]
pub(crate) struct BashOutput {
    pub(crate) exit_code: i32,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    /// The exit code of each stage of the command's last pipeline, as the
    /// shell reported it; empty when it could not (the shell is neither bash
    /// nor zsh).
    pub(crate) pipe_status: Vec<i32>,
    /// What the sandbox the command ran in allowed: the words a refusal
    /// shows the model, and whether the network was on; `None` when it ran
    /// outside one.
    pub(crate) sandbox: Option<Allowed>,
}

#[derive(Debug, thiserror::Error)]
pub(crate) enum SandboxError {
    #[error("not found")]
    NotFound,
    #[error("pattern matches {0} times — disambiguate")]
    Ambiguous(usize),
    #[error("pattern not found in file")]
    PatternNotFound,
    /// The sandbox is on and could not be applied: the command did not run.
    /// Shown as the reason alone: an error's words can reach the model, and
    /// the fix is the person's.
    #[error("{}", .0.why)]
    SandboxUnavailable(Refusal),
    /// There is no shell to run the command with: nothing ran.
    #[error(transparent)]
    NoShell(#[from] ShellProgramError),
    #[error("io: {0}")]
    Io(#[from] std::io::Error),
    #[error("utf-8: {0}")]
    Utf8(#[from] std::string::FromUtf8Error),
}

pub(crate) type SandboxResult<T> = Result<T, SandboxError>;

/// The exit code of the shell of a run that is over or has left its group.
pub(super) fn shell_code(phase: Phase) -> Option<i32> {
    match phase {
        Phase::Left { code, .. } | Phase::Done { code, .. } => code,
        Phase::Running => None,
    }
}

/// A started command and what its end needs.
pub(super) struct Spawned {
    pub(super) run: ShellProcess,
    pub(super) nonce: Option<String>,
    pub(super) grant_notes: Vec<String>,
    /// What the sandbox the command runs in allows; `None` outside one.
    pub(super) sandbox: Option<Allowed>,
    pub(super) bash_cwd: Arc<Mutex<PathBuf>>,
}

impl Spawned {
    /// What a command that has not ended has written.
    pub(super) fn partial(&self, seen: &Output) -> Partial {
        let stdout = String::from_utf8_lossy(&seen.stdout).into_owned();
        let mut stderr = String::from_utf8_lossy(&seen.stderr).into_owned();
        for note in &self.grant_notes {
            if !stderr.is_empty() && !stderr.ends_with('\n') {
                stderr.push('\n');
            }
            stderr.push_str("[sandbox] ");
            stderr.push_str(note);
            stderr.push('\n');
        }
        Partial {
            stdout: parse_trailer(&stdout).stdout,
            stderr,
        }
    }
}

/// How long a call stays on a command.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// After this long a command that is still running carries on as the
    /// session's job (and so does one that leaves a process behind), as the
    /// origin says; `None` for a command that is never a job (the user's
    /// own `!` shell).
    pub(crate) job_after: Option<(Duration, JobOrigin)>,
    /// The longest the call waits for a command that is not a job: past it
    /// the whole process group is killed.
    pub(crate) hard: Duration,
}

/// How a started command ended, as far as the call is concerned.
#[derive(Debug)]
pub(crate) enum BashEnd {
    /// The shell exited. `left` says what it left running, and `beside` the
    /// job that kept it in the foreground when it ran past the budget.
    Done {
        out: BashOutput,
        left: Left,
        beside: Option<JobReport>,
    },
    /// Still running when its foreground budget ended: it carries on as
    /// `job`, and `partial` is what it wrote so far.
    Running { job: JobReport, partial: Partial },
    /// Killed at the hard limit: `partial` is what it wrote.
    TimedOut {
        limit: Duration,
        partial: Partial,
        beside: Option<JobReport>,
    },
}

/// What a shell that exited left running in its process group.
#[derive(Debug)]
pub(crate) enum Left {
    Nothing,
    /// It is now the session's job.
    Job(JobReport),
    /// It runs, and nothing tracks it: the line sent it to the background, and
    /// either a job already runs (`beside` of the end is that job) or the
    /// shell is the user's own, which has no jobs.
    Untracked,
    /// It runs, and nothing tracks it: the line did not send it to the
    /// background, so it is something the command started for itself (a
    /// build server, a cache daemon).
    Helper,
}

/// What a command that has not ended has written, wrapper lines out.
#[derive(Debug)]
pub(crate) struct Partial {
    pub(crate) stdout: String,
    pub(crate) stderr: String,
}

/// What the sandbox of each job allowed, by job id: the result of a job that
/// ends after its call says it when the job failed on a permission.
#[derive(Default)]
pub(crate) struct JobSandbox(Mutex<Option<(u32, Option<Allowed>)>>);

pub(crate) const JOB_SANDBOX_SLOT: &str = "bash-job-sandbox";

impl JobSandbox {
    pub(super) fn set(&self, id: u32, allowed: Option<Allowed>) {
        *self.0.lock().recover_poisoned() = Some((id, allowed));
    }

    pub(crate) fn of(&self, id: u32) -> Option<Allowed> {
        self.0
            .lock()
            .recover_poisoned()
            .as_ref()
            .filter(|(kept, _)| *kept == id)
            .and_then(|(_, allowed)| allowed.clone())
    }
}

/// A command's stdout with the wrapper's two lines taken out, and what they
/// said.
pub(crate) struct Trailer {
    pub(crate) stdout: String,
    pub(crate) cwd: Option<PathBuf>,
    pub(crate) pipe_status: Vec<i32>,
}

/// Take the wrapper's working-directory and pipe-status lines out of
/// `stdout`.
pub(crate) fn parse_trailer(stdout: &str) -> Trailer {
    let mut lines: Vec<&str> = Vec::new();
    let mut cwd = None;
    let mut pipe_status = Vec::new();
    for line in stdout.lines() {
        if let Some(dir) = line.strip_prefix(CWD_MARKER) {
            cwd = Some(PathBuf::from(dir.trim()));
        } else if let Some(codes) = line.strip_prefix(PIPE_MARKER) {
            pipe_status = codes
                .split_whitespace()
                .filter_map(|code| code.parse().ok())
                .collect();
        } else {
            lines.push(line);
        }
    }
    Trailer {
        stdout: lines.join("\n"),
        cwd,
        pipe_status,
    }
}

/// How the shell says where it is. Git Bash's `pwd` says `/c/…`, which is no
/// Windows path; its `pwd -W` says `C:/…`.
const PWD: &str = if cfg!(windows) { "pwd -W" } else { "pwd" };

/// The shell script that runs `command` and then reports where it ended and,
/// for a shell that has them, the exit code of each stage of its last
/// pipeline (`PIPESTATUS` in bash, `pipestatus` in zsh; a plain `sh` has
/// neither, and a reference to one there is an error). The two lines are
/// written after the command's own output, apart from it, and are never shown;
/// the script still exits with the command's own status.
pub(crate) fn wrap_script(command: &str, flavor: ShellFlavor) -> String {
    // The stage list is copied as an array and printed one word at a time:
    // `"${PIPESTATUS[*]}"` joins with the first character of `IFS`, which a
    // command may have set to a newline or to nothing, and the trailer would
    // then spill into the output or run its codes together.
    let stages = match flavor {
        ShellFlavor::Bash => Some("${PIPESTATUS[@]}"),
        ShellFlavor::Zsh => Some("${pipestatus[@]}"),
        ShellFlavor::Other => None,
    };
    // One simple command, so `$?` and the stage list are both read before
    // anything else can reset them.
    let (read, print) = match stages {
        Some(stages) => (
            format!("__rc__=$? __ps__=(\"{stages}\")"),
            format!(
                "printf \"\\n{CWD_MARKER}%s\\n{PIPE_MARKER}\" \"$({PWD})\"\nprintf '%s ' \"${{__ps__[@]}}\"\nprintf '\\n'"
            ),
        ),
        None => (
            "__rc__=$?".to_string(),
            format!("printf \"\\n{CWD_MARKER}%s\\n\" \"$({PWD})\""),
        ),
    };
    format!("{command}\n{read}\n{print}\nexit $__rc__")
}

/// Lexical `..` / `.` normalization. Does NOT require the path to
/// exist (no `canonicalize`). Symlinks are NOT followed.
#[cfg(test)]
pub(crate) fn normalize_path(path: &Path) -> PathBuf {
    capabilities_core::workspace_fs::normalize_absolute(path)
}

/// Summarize a [`SandboxError`] into a short, stable code for the tool
/// response. Shared by every filesystem/shell adapter.
pub(crate) fn err_summary(error: &SandboxError) -> &'static str {
    match error {
        SandboxError::NotFound => "file not found",
        SandboxError::Ambiguous(_) => "ambiguous match",
        SandboxError::PatternNotFound => "pattern not found",
        SandboxError::SandboxUnavailable(_) => "sandbox unavailable",
        SandboxError::NoShell(_) => "no shell",
        SandboxError::Io(_) => "io error",
        SandboxError::Utf8(_) => "utf-8 decode error",
    }
}
