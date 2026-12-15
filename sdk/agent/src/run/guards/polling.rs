//! The poll guard (`docs/design/weak-model-guards.md`, "Polling a job"): a
//! model that started a background job and then reads the same log, file or
//! status again and again, each time with a different `sleep`, `-n` or `tail`
//! window, is sent to `wait`, which blocks until the job ends and returns its
//! output. The repeat guard cannot see it (every call differs) and the
//! gathering guard cannot either (a log that grows is new each time).
//!
//! A call counts when a job runs, and it reads a path (`tail`, `cat`, `head`,
//! `less`, `more`, `wc`, `stat`, `ls`, or `grep` with a file, through `bash`;
//! or the `read` tool) that is the job's: for the shell, a word of the job's
//! command (the whole word, or the file name of one), a `.log`, `.out`, `.err`
//! or `.pid` file or a scratch file; for `read`, which reads source files in
//! ranges as a matter of course, only a file the job's command writes, a log
//! or a scratch file. `.`, `..` and `/` are no file of the job's. The
//! [`POLL_LIMIT`]th such call of one path in a job is held, and so is every
//! one after. A change of the workspace, or a call of `wait` or `stop`, starts
//! the count over, and so does a new job.

use std::collections::HashMap;

use capabilities_core::{shell_line_words, ShellLine, ToolIdentity};

use super::gathering::Call;

/// The call of one path, while a job runs, that is held: the third.
pub(super) const POLL_LIMIT: u32 = 3;

/// Programs whose operand is the thing being looked at.
const READERS: [&str; 9] = [
    "tail", "head", "cat", "less", "more", "wc", "stat", "ls", "grep",
];

/// Extensions that name a file a job writes as it goes. `txt` and `json` are
/// not here: they are as often a file a command reads (a list of tests, a
/// manifest) as one it writes.
const LOG_EXTENSIONS: [&str; 4] = ["log", "out", "err", "pid"];

/// What the guard knows of the polls of one run.
#[derive(Debug, Default)]
pub(in crate::run) struct Polls {
    /// The job the counts are of.
    job: Option<u32>,
    /// How often each path (as the gathering guard keys it) was read.
    counts: HashMap<String, u32>,
}

impl Polls {
    /// The model waited, stopped the job or changed the workspace: what it
    /// read before is no longer a poll.
    pub(in crate::run) fn clear(&mut self) {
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

/// The path a `bash` or `read` call reads that belongs to the job that runs
/// `job_command`, as the call spells it.
fn polled_path(call: Call<'_>, job_command: &str) -> Option<String> {
    match call.tool {
        Some(ToolIdentity::Bash) => polled_in_shell(call, job_command),
        Some(ToolIdentity::Read) => {
            let path = call.args.get("path")?.as_str()?.trim();
            is_written_by(path, job_command).then(|| path.to_string())
        }
        _ => None,
    }
}

/// The path of a shell line that reads a file of the job's.
fn polled_in_shell(call: Call<'_>, job_command: &str) -> Option<String> {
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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

/// The last component of `path`.
fn file_name(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

/// A file that is no place to look at: the folders a listing starts from.
fn is_no_file(path: &str) -> bool {
    matches!(path.trim_end_matches('/'), "" | "." | "..")
}

/// Whether `path` looks like what a job writes as it goes: a log, an output
/// or a pid file, or a file in a scratch folder.
fn looks_like_the_jobs_output(path: &str) -> bool {
    let scratch = path.starts_with("/tmp/") || path.starts_with("/var/tmp/");
    let logs = file_name(path)
        .rsplit_once('.')
        .is_some_and(|(_, extension)| LOG_EXTENSIONS.contains(&extension));
    scratch || logs
}

/// Whether `word`, a word of a command, is `path` or names the same file: the
/// whole word (or the value of `--flag=value`), or a word with the same file
/// name of three letters or more.
fn is_the_file(word: &str, path: &str) -> bool {
    let word = match word.split_once('=') {
        Some((flag, value)) if flag.starts_with('-') => value,
        _ => word,
    };
    if is_no_file(word) {
        return false;
    }
    let name = file_name(path);
    word == path || (name.len() >= 3 && file_name(word) == name)
}

/// Whether `path` is a file the job's shell command line is about: a word of
/// it (whole, never a piece of one), or what looks like a log, an output file
/// or a scratch file.
fn is_the_jobs(path: &str, job_command: &str) -> bool {
    if is_no_file(path) {
        return false;
    }
    shell_line_words(job_command)
        .iter()
        .any(|word| is_the_file(word, path))
        || looks_like_the_jobs_output(path)
}

/// Whether `path` is a file the job writes: one its command redirects to or
/// `tee`s, or what looks like a log, an output file or a scratch file.
fn is_written_by(path: &str, job_command: &str) -> bool {
    if is_no_file(path) {
        return false;
    }
    ShellLine::parse(job_command)
        .output_files()
        .iter()
        .any(|file| is_the_file(file, path))
        || looks_like_the_jobs_output(path)
}

#[cfg(test)]
mod tests;
