//! A command as the task state shows it, and the commands a session ran.

use std::path::PathBuf;

use model::tool_display::command_headline;

use crate::{classify_shell_line, mark_hostile, ShellLine, ShellLineKind, ShellScope};

use super::state::{COMMAND_SHOWN_CHARS, MAX_RENDERED_ITEMS, STALE_AFTER_PASSES};

/// How the task state shows a command: the first line that identifies
/// something, as it ran, cut to [`COMMAND_SHOWN_CHARS`] characters, with `…`
/// after it when it was cut or when a later line has substance (one that is
/// not blank, a comment, only setup or a banner). A line is skipped when it is
/// blank, a comment (a shebang too), only setup (`cd`, `set`, `export`,
/// `source`, `.`, an environment assignment) or an `echo`/`printf` banner
/// (`echo "=== build ==="`, alone or before `&&` or `;`: a model that labels
/// its output spends the 80 characters on the label, and nothing of the
/// command shows). A `cd` into the workspace root is dropped (`roots`; without
/// them none is). The directory is otherwise kept: a leading `cd <dir> &&` on
/// the chosen line stays, and when the chosen line follows a line that was
/// only `cd <dir>`, the last such line is put before it (`cd <dir> &&
/// <line>`), so `cd frontend && npm test` and `cd backend && npm test` read
/// differently. A command with nothing but skippable lines shows its first
/// non-blank line. Lines end at `\n`, `\r`, U+2028, U+2029, U+0085, a vertical
/// tab or a form feed. A control or other hostile character is shown as U+FFFD
/// ([`mark_hostile`]), as in a path, so the command stays on its own line.
/// Nothing else is replaced: a heredoc of thousands of lines is one short
/// line, and the whole command stays in the events file.
#[must_use]
pub fn shown_command_in(command: &str, roots: &[PathBuf]) -> String {
    let roots: Vec<String> = roots
        .iter()
        .map(|root| root.to_string_lossy().trim_end_matches('/').to_string())
        .collect();
    let headline = command_headline(command, &|dir: &str| {
        let dir = dir.trim_end_matches('/');
        roots.iter().any(|root| root == dir)
    });
    let chosen = mark_hostile(&headline.text);
    let cut = chosen.chars().nth(COMMAND_SHOWN_CHARS).is_some();
    let mut text: String = chosen.chars().take(COMMAND_SHOWN_CHARS).collect();
    if cut || headline.more {
        text.push('…');
    }
    text
}

/// [`shown_command_in`] with no workspace folder known.
#[must_use]
pub fn shown_command(command: &str) -> String {
    shown_command_in(command, &[])
}

/// Whether running `command` can change the directory later `bash` calls run
/// in. The tool keeps the shell's `pwd` from the end of each call, so a `cd`
/// (or `pushd`, `popd`) anywhere in the command counts, not only a leading
/// one. Read from the words, so a command that merely names `cd` counts too:
/// the error is toward keeping more.
pub(super) fn changes_directory(command: &str) -> bool {
    command
        .split(|ch: char| !(ch.is_alphanumeric() || matches!(ch, '_' | '-' | '.' | '/' | '~')))
        .any(|word| matches!(word, "cd" | "pushd" | "popd"))
}

/// A command with the directory epoch it ran in: the count of `bash` calls
/// before it that could change the shell's directory ([`changes_directory`]).
#[derive(Debug, Clone)]
pub(super) struct RanCommand {
    pub(super) command: String,
    epoch: usize,
    /// For a failed run: how many commands that did something (not a read)
    /// passed since ([`STALE_AFTER_PASSES`]).
    passes_since: usize,
}

/// Programs that run the command after them, and the words of that command:
/// what `nohup cargo test` and `timeout 600 cargo test` are.
const RUN_WRAPPERS: [&str; 8] = [
    "nohup", "time", "sudo", "env", "nice", "command", "exec", "timeout",
];

/// Programs of a line that only set the scene: the run is what comes after.
const RUN_PRELUDE: [&str; 9] = [
    "cd", "pushd", "popd", "echo", "printf", "true", ":", "set", "export",
];

/// What a command runs, with the wrappers, redirects, pipes and prelude left
/// out: the words of its first real program (`cargo test --workspace` for
/// `cd /app && nohup cargo test --workspace > log 2>&1 &`). `None` for a line
/// that cannot be read that way (a heredoc, a substitution, a tokenizer
/// gap): two such lines are never taken for one run.
fn run_of(command: &str) -> Option<String> {
    if command.contains("<<") {
        return None;
    }
    let line = ShellLine::parse(command);
    if line.unmodelled {
        return None;
    }
    let words = line.commands.iter().find(|words| {
        words
            .iter()
            .find(|word| !word.contains('='))
            .is_some_and(|program| !RUN_PRELUDE.contains(&program.as_str()))
    })?;
    let mut words: Vec<&str> = words
        .iter()
        .map(String::as_str)
        .skip_while(|word| word.contains('='))
        .collect();
    while let Some(&program) = words.first() {
        if !RUN_WRAPPERS.contains(&program) {
            break;
        }
        // `timeout` takes its duration, and any wrapper its flags.
        let skip = 1 + usize::from(program == "timeout");
        words.drain(..skip.min(words.len()));
        while words.first().is_some_and(|word| word.starts_with('-')) {
            words.remove(0);
        }
    }
    (!words.is_empty()).then(|| words.join(" "))
}

/// Record the outcome of `command`, run in directory epoch `epoch`: it joins
/// the passed list or the failed one, as the newest, and leaves the other, so
/// a command is in one list, by its latest outcome (fix it, run it again).
/// Commands are the same when their whole text is. That holds only within one
/// epoch: `bash` keeps its directory between calls, so after a `cd` the same
/// text is another run, and an earlier outcome in the other list stays.
///
/// A failure also goes when it is old news, so that it stops being fed back
/// into every request of a turn that moved on:
///
/// - a pass of what the failed command ran (`run_of`: the same program and
///   arguments, whatever the wrappers, the redirects and the pipes after it,
///   so a suite that timed out and runs again with its output in a file is
///   answered), in the same epoch; a line that only starts it in the
///   background (`&` at the end, or `nohup`) is not a pass: it ended with 0
///   whatever the run will do, so it neither clears the failure nor is listed
///   as a passed run of it;
/// - [`STALE_AFTER_PASSES`] passes of commands that did something other than
///   read since it.
pub(super) fn record_command(
    passed: &mut Vec<RanCommand>,
    failed: &mut Vec<RanCommand>,
    command: &str,
    epoch: usize,
    did_fail: bool,
) {
    if did_fail {
        passed.retain(|run| run.command != command || run.epoch != epoch);
        failed.retain(|run| run.command != command);
        failed.push(RanCommand {
            command: command.to_string(),
            epoch,
            passes_since: 0,
        });
        return;
    }
    let does_something = classify_shell_line(command, ShellScope::NONE) != ShellLineKind::Reads;
    let ran = run_of(command);
    // A line that starts the run in the background ended with 0 whatever the
    // run will do: it says nothing of the failure it re-runs, and a pass it
    // is not.
    if super::backgrounded(command)
        && failed
            .iter()
            .any(|run| run.command == command || ran.is_some() && run_of(&run.command) == ran)
    {
        return;
    }
    failed.retain_mut(|run| {
        if run.epoch == epoch
            && (run.command == command || ran.is_some() && run_of(&run.command) == ran)
        {
            return false;
        }
        run.passes_since += usize::from(does_something);
        run.passes_since < STALE_AFTER_PASSES
    });
    passed.retain(|run| run.command != command);
    passed.push(RanCommand {
        command: command.to_string(),
        epoch,
        passes_since: 0,
    });
}

/// `text` on one line: every run of whitespace, a newline among it, is one
/// space.
pub(super) fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The first `max` characters of `text`, and `…` when there are more.
pub(super) fn cut_end(text: &str, max: usize) -> String {
    if text.chars().nth(max).is_none() {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max).collect();
    out.push('…');
    out
}

pub(super) fn tail(items: Vec<String>) -> Vec<String> {
    tail_of(items, MAX_RENDERED_ITEMS)
}

/// The newest `max` of `items`, newest last.
pub(super) fn tail_of(mut items: Vec<String>, max: usize) -> Vec<String> {
    if items.len() > max {
        items.drain(..items.len() - max);
    }
    items
}

pub(super) fn push_latest_unique(items: &mut Vec<String>, item: String) {
    items.retain(|existing| existing != &item);
    items.push(item);
}
