//! The poll guard (`docs/design/weak-model-guards.md`, "Polling a job"): a
//! model that started a background job and then reads the same log, file or
//! status again and again, each time with a different `sleep`, `-n` or `tail`
//! window, is sent to `wait`, which blocks until the job ends and returns its
//! output. The repeat guard cannot see it (every call differs) and the
//! gathering guard cannot either (a log that grows is new each time).
//!
//! A call counts when a job runs, its command is a read of a path (`tail`,
//! `cat`, `head`, `less`, `more`, `wc`, `stat`, `ls`, or `grep` with a file)
//! and that path is the job's: named in the job's command, or a log, output
//! or scratch file. The [`POLL_LIMIT`]th such call of one path in a job is
//! held, and so is every one after. A change of the workspace, or a call of
//! `wait` or `stop`, starts the count over, and so does a new job.

use std::collections::HashMap;

use capabilities_core::{ShellLine, ToolIdentity};

use super::gathering::Call;

/// The call of one path, while a job runs, that is held: the third.
pub(super) const POLL_LIMIT: u32 = 3;

/// Programs whose operand is the thing being looked at.
const READERS: [&str; 9] = [
    "tail", "head", "cat", "less", "more", "wc", "stat", "ls", "grep",
];

/// Extensions that name a file a job writes as it goes.
const LOG_EXTENSIONS: [&str; 6] = ["log", "out", "err", "txt", "json", "pid"];

/// What the guard knows of the polls of one run.
#[derive(Debug, Default)]
pub(super) struct Polls {
    /// The job the counts are of.
    job: Option<u32>,
    /// How often each path (as the gathering guard keys it) was read.
    counts: HashMap<String, u32>,
}

impl Polls {
    /// The model waited, stopped the job or changed the workspace: what it
    /// read before is no longer a poll.
    pub(super) fn clear(&mut self) {
        self.job = None;
        self.counts.clear();
    }

    /// A call made while job `job`, which runs `job_command`, runs. `Some`
    /// is the path it polled when the call is held.
    pub(super) fn note(&mut self, job: u32, job_command: &str, call: Call<'_>) -> Option<String> {
        if self.job != Some(job) {
            self.counts.clear();
            self.job = Some(job);
        }
        let spelled = polled_path(call, job_command)?;
        let count = self.counts.entry(call.key(&spelled)).or_insert(0);
        *count += 1;
        (*count >= POLL_LIMIT).then_some(spelled)
    }
}

/// The path a `bash` call reads that belongs to the job that runs
/// `job_command`, as the call spells it.
fn polled_path(call: Call<'_>, job_command: &str) -> Option<String> {
    if call.tool != Some(ToolIdentity::Bash) {
        return None;
    }
    let command = call.args.get("command")?.as_str()?;
    let line = ShellLine::parse(command);
    if line.unmodelled {
        return None;
    }
    for (program, operands) in line.programs() {
        let program = program.rsplit('/').next().unwrap_or(program);
        if !READERS.contains(&program) {
            continue;
        }
        let Some(path) = read_path(program, &operands) else {
            continue;
        };
        if is_the_jobs(path, job_command) {
            return Some(path.to_string());
        }
    }
    None
}

/// The file `program` reads from its `operands`: the last that is not a
/// flag, a number (`tail -n 20`, `head -5`) or `+N`. `grep` has a pattern
/// first, so it reads a file only when it has a second operand.
fn read_path<'a>(program: &str, operands: &[&'a str]) -> Option<&'a str> {
    let mut words: Vec<&str> = Vec::new();
    let mut flags_over = false;
    for operand in operands {
        if !flags_over && *operand == "--" {
            flags_over = true;
        } else if (flags_over || !operand.starts_with('-'))
            && !operand
                .trim_start_matches('+')
                .bytes()
                .all(|b| b.is_ascii_digit())
        {
            words.push(operand);
        }
    }
    if program == "grep" {
        return (words.len() >= 2).then(|| words[words.len() - 1]);
    }
    words.last().copied()
}

/// Whether `path` is a file the job writes: its command names it (whole, or
/// by its file name), or it looks like a log, an output file or a scratch
/// file.
fn is_the_jobs(path: &str, job_command: &str) -> bool {
    if job_command.contains(path) {
        return true;
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    if name.len() >= 3 && job_command.contains(name) {
        return true;
    }
    let scratch = path.starts_with("/tmp/") || path.starts_with("/var/tmp/");
    let logs = name
        .rsplit_once('.')
        .is_some_and(|(_, extension)| LOG_EXTENSIONS.contains(&extension));
    scratch || logs
}

#[cfg(test)]
mod tests {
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
        let read = json!({ "path": "/tmp/test.log" });
        let tool = Call {
            tool: Some(ToolIdentity::Read),
            args: &read,
            roots: &roots,
            cwd: None,
        };
        for _ in 0..4 {
            assert!(polls.note(1, job, tool).is_none());
        }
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
}
