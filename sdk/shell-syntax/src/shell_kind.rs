//! What a `bash` line is, read from its words: whether it only reads
//! ([`ShellLineKind`]), what the io capability's hint says of it, its first
//! command and a leading `cd`.

use crate::shell_line::{ShellLine, ShellScope};

/// Shell programs that inspect the tree or file contents (`ls`, `cat`,
/// `grep`, …). A `bash` line that starts with one of these is the model
/// reaching for the shell to *read*, which the structured tools do better:
/// `read` returns the numbered lines `edit` works from, and `text_search`
/// every match with `file:line`. One list serves the io capability's
/// hint and the run loop's gathering streak, so both agree on what "reading
/// through the shell" means ([`classify_shell_line`]; a line made only of
/// these and the filters of [`SHELL_FILTER_COMMANDS`] is [`ShellLineKind::Reads`]).
pub const SHELL_INSPECTION_COMMANDS: &[&str] = &[
    "ls", "find", "tree", "cat", "pwd", "dir", "du", "stat", "head", "tail", "wc", "grep", "rg",
    "file", "less", "more", "bat", "fd",
];

/// Programs that only filter what is piped into them, allowed after an
/// inspection program in a line that is still [`ShellLineKind::Reads`] (`grep
/// -rn x src | sort | uniq -c`). Not `sed`, `awk`, `xargs`, `sh` or any other
/// program that can change a file or run another command; `tee` names files
/// ([`ShellLine::redirects_to_file`]).
pub const SHELL_FILTER_COMMANDS: &[&str] = &[
    "head", "tail", "sort", "uniq", "wc", "cut", "tr", "nl", "grep", "rg", "egrep", "fgrep",
    "column", "less", "more",
];

/// Options after which an otherwise reading program writes a file or runs a
/// program, by program: `find -delete`, `sort -o out`, `tree -o out`, `fd -x
/// cmd`, `rg --pre cmd`.
pub(crate) fn has_writing_form(program: &str, args: &[&str]) -> bool {
    let has = |wanted: &[&str]| args.iter().any(|arg| wanted.contains(arg));
    let starts = |prefix: &str| args.iter().any(|arg| arg.starts_with(prefix));
    match program {
        "find" => {
            has(&["-delete", "-exec", "-execdir", "-ok", "-okdir"])
                || starts("-fprint")
                || starts("-fls")
        }
        // `-o file`, `-ofile`, `-uo file` (a cluster with an `o`), `--output`.
        "sort" => args.iter().any(|arg| {
            (arg.starts_with('-') && !arg.starts_with("--") && arg.contains('o'))
                || *arg == "--output"
                || arg.starts_with("--output=")
                || arg.starts_with("--compress-program")
        }),
        "tree" => args.iter().any(|arg| {
            (arg.starts_with('-') && !arg.starts_with("--") && arg.contains('o'))
                || arg.starts_with("--output")
        }),
        "fd" => has(&["-x", "-X", "--exec", "--exec-batch"]),
        "rg" => starts("--pre"),
        // `uniq INPUT OUTPUT` writes OUTPUT.
        "uniq" => args.iter().filter(|arg| !arg.starts_with('-')).count() > 1,
        _ => false,
    }
}

/// Whether `command`'s first word is one of [`SHELL_INSPECTION_COMMANDS`]. A
/// leading `cd <dir> &&` (or `cd <dir>;`) is skipped so `cd crates && ls`
/// still counts. Pipelines and compound commands are judged by their first
/// command only: `cat f | wc -l` counts, `cargo test | tail` does not.
///
/// This is the first program alone: `cat > f << 'EOF'` and `ls && rm x` start
/// with an inspection program too. What a run loop or a hint means by
/// *reading through the shell* is [`is_shell_inspection_command`].
#[must_use]
pub fn runs_inspection_program(command: &str) -> bool {
    first_shell_command(command)
        .first()
        .is_some_and(|program| SHELL_INSPECTION_COMMANDS.contains(program))
}

/// What a `bash` line is to the guards: one classification, three outcomes
/// for a line that starts with an inspection program, and the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShellLineKind {
    /// Known to only read: every command of the line is an inspection program
    /// or a pure filter ([`SHELL_FILTER_COMMANDS`]), none has a writing form
    /// (`find -delete`, `sort -o`), nothing in it is unknown to the tokenizer
    /// ([`ShellLine::unmodelled`]) and it redirects to no file but a device.
    /// A gathering call; the one kind that may earn the hint.
    Reads,
    /// Redirects or `tee`s to a real file that is no device and no scratch
    /// ([`ShellLine::writes_file`]), whatever its programs are:
    /// `cat > prog.c << 'EOF'`. No gathering call, and when it succeeds a
    /// change of the workspace.
    WritesFile,
    /// The first program is an inspection program, and the line is neither of
    /// the above: another program later in it (`find . | xargs grep x`, `cat f
    /// | awk …`, `ls && rm x`, `a || echo b`), a writing form, something not
    /// modelled (`ls $(pwd)`), or a redirect to a scratch file. The code
    /// cannot say it only reads, and **it may change files**; the guards still
    /// treat it as a read, as every such line was treated before: a gathering
    /// call, counted by the repeat guard, and a successful run is no change of
    /// the workspace, so that a model that repeats it is stopped. It never
    /// earns the hint.
    Unknown,
    /// The first program is not an inspection program (`cargo test`, `sed -i`,
    /// `cp`): no gathering call, and a change of the workspace when it
    /// succeeds.
    NotInspection,
}

impl ShellLineKind {
    /// Whether the line is a gathering call (counts in the no-progress streak).
    #[must_use]
    pub const fn gathers(self) -> bool {
        matches!(self, Self::Reads | Self::Unknown)
    }
}

/// Classify the `bash` line `command` ([`ShellLineKind`]). `scope` says where
/// the workspace is, so that a file in it is never taken for scratch.
#[must_use]
pub fn classify_shell_line(command: &str, scope: ShellScope<'_>) -> ShellLineKind {
    let line = ShellLine::parse(command);
    if line.writes_file(scope) {
        ShellLineKind::WritesFile
    } else if !runs_inspection_program(command) {
        ShellLineKind::NotInspection
    } else if line.unmodelled || line.redirects_to_file() || !every_command_reads(&line) {
        ShellLineKind::Unknown
    } else {
        ShellLineKind::Reads
    }
}

/// What the io capability's hint says of a `bash` line: which structured
/// tool the line should have used.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShellHintKind {
    /// The line only reads files or lists directories: `read` returns the
    /// numbered lines, and `repo_map` an overview.
    Reads,
    /// The line searches (`grep -r`, `rg`, `find`, a `grep` over files),
    /// whatever else it does: `text_search` returns every match with
    /// `file:line` and says when it stopped at its limit, and a shell
    /// search does neither.
    Search,
}

/// Programs a line may run to say or set something before the command that
/// matters, which read and write nothing: `cd`, a banner (`echo "=== x ==="`).
const SHELL_PRELUDE_COMMANDS: &[&str] = &["cd", "echo", "printf", "true", ":"];

/// The `grep` flags that take a value, as one letter: their value is the
/// next word, not a file.
const GREP_VALUED_FLAGS: &str = "efmABCdD";

/// `command` past the prelude it starts with: `cd <dir>` (alone, or before
/// `&&`, `;` or a line break) and `echo`/`printf` banners, in any order.
fn without_prelude(command: &str) -> &str {
    let mut rest = command.trim_start();
    loop {
        let after_banner = model::tool_display::strip_banners(rest);
        // A bare `cd` leaves nothing; a line that is no `cd` is returned as it
        // is, so equal lengths say nothing more was taken.
        let after_cd = strip_leading_cd(after_banner).unwrap_or("").trim_start();
        if after_cd.len() == rest.len() {
            return rest;
        }
        rest = after_cd;
    }
}

/// Whether the command `program args…` of a line searches files, as a hint
/// takes it: `find` and `fd` (unless they write), `rg` as the first command of
/// the line (nothing can be piped into it) or with a path, `grep` with a
/// recursive flag or with files after its pattern. A `grep` or `rg` that only
/// filters what is piped into it is no search.
fn is_search_segment(program: &str, args: &[&str], first: bool) -> bool {
    if has_writing_form(program, args) {
        return false;
    }
    let operands = |valued: &str| {
        let mut count = 0;
        let mut skip = false;
        for arg in args {
            if std::mem::take(&mut skip) {
                continue;
            }
            if let Some(flag) = arg
                .strip_prefix('-')
                .filter(|letters| !letters.starts_with('-') && !letters.is_empty())
            {
                skip = flag.ends_with(|letter: char| valued.contains(letter));
            } else if !arg.starts_with('-') {
                count += 1;
            }
        }
        count
    };
    match program {
        "find" | "fd" => true,
        "rg" => first || operands("efmABCgtTdj") >= 2,
        "grep" | "egrep" | "fgrep" => {
            args.iter().any(|arg| {
                arg.strip_prefix("--").map_or_else(
                    || {
                        arg.strip_prefix('-')
                            .is_some_and(|flags| flags.contains(['r', 'R']))
                    },
                    |long| long.contains("recursive"),
                )
            }) || operands(GREP_VALUED_FLAGS) >= 2
        }
        _ => false,
    }
}

/// What the io capability's hint says of the `bash` line `command`, or `None`
/// for a line it is not for. The line is read past a prelude of `cd` and
/// `echo` banners, so that `cd /project && echo "=== a ===" && grep -rn x .`
/// is a search, and each command of it is judged, not only the first: a line
/// of inspection programs and filters that names a search is a
/// [`ShellHintKind::Search`], one without is [`ShellHintKind::Reads`]; a line
/// that does other things as well (`cargo build; grep -rn x src`) is a
/// `Search` when one of its commands searches, and none otherwise (`cargo
/// test | grep FAIL` filters, and is no search). A line that redirects to a
/// file, or that the tokenizer cannot read to the end, gets none: it is not
/// known to only read, and a model that is told so about a line that does more
/// stops trusting the hint.
///
/// This is not [`classify_shell_line`]: that one decides what a run loop's
/// guards do with the line (what counts as a gathering call, what as a change
/// of the workspace), and widening it to see through a banner would turn a
/// status poll (`echo "polling"; pgrep -f x`) into a read that the repeat
/// guard refuses. The hint only says something.
#[must_use]
pub fn shell_hint_kind(command: &str) -> Option<ShellHintKind> {
    let line = ShellLine::parse(without_prelude(command));
    if line.unmodelled || line.redirects_to_file() {
        return None;
    }
    let programs = line.programs();
    let search = programs
        .iter()
        .enumerate()
        .any(|(at, (program, args))| is_search_segment(program, args, at == 0));
    let reads = programs
        .split_first()
        .is_some_and(|((first, first_args), later)| {
            let only_reads = |program: &str, args: &[&str], allowed: &[&str]| {
                allowed.contains(&program) && !has_writing_form(program, args)
            };
            only_reads(first, first_args, SHELL_INSPECTION_COMMANDS)
                && later.iter().all(|(program, args)| {
                    only_reads(program, args, SHELL_INSPECTION_COMMANDS)
                        || only_reads(program, args, SHELL_FILTER_COMMANDS)
                        || SHELL_PRELUDE_COMMANDS.contains(program)
                        || *program == "tee"
                })
        });
    match (reads, search) {
        (_, true) => Some(ShellHintKind::Search),
        (true, false) => Some(ShellHintKind::Reads),
        (false, false) => None,
    }
}

/// Whether `command` is known to only read ([`ShellLineKind::Reads`]).
#[must_use]
pub fn is_shell_inspection_command(command: &str, scope: ShellScope<'_>) -> bool {
    classify_shell_line(command, scope) == ShellLineKind::Reads
}

/// Whether every command of `line` is an inspection program (the first, after a
/// leading `cd <dir>`) or a pure filter, with no writing form.
fn every_command_reads(line: &ShellLine) -> bool {
    let parsed = line.programs();
    // A leading `cd <dir>` aside.
    let rest = match parsed.split_first() {
        Some((("cd", _), rest)) => rest,
        _ => parsed.as_slice(),
    };
    let reads = |program: &str, args: &[&str], allowed: &[&str]| {
        allowed.contains(&program) && !has_writing_form(program, args)
    };
    let Some(((first, first_args), later)) = rest.split_first() else {
        return false;
    };
    reads(first, first_args, SHELL_INSPECTION_COMMANDS)
        && later.iter().all(|(program, args)| {
            reads(program, args, SHELL_INSPECTION_COMMANDS)
                || reads(program, args, SHELL_FILTER_COMMANDS)
                // A `tee` that names a file is a redirect, which keeps the
                // line from being `Reads`; one that names none is a filter.
                || *program == "tee"
        })
}

/// `command` without a leading `cd <dir> &&` (or `cd <dir>;`, or `cd <dir>`
/// on a line of its own): what follows it, which may be empty. A command that
/// does not start with `cd` is returned as it is (less leading whitespace).
/// `None` for a `cd` that is not followed by `&&`, `;` or a line break: the
/// command is only a change of directory.
///
/// A line break ends the `cd` as `;` does: a model that writes `cd /project`
/// and then its command on the next line gets that command judged, not a
/// `cd` that takes the rest of the lines for its arguments.
#[must_use]
pub fn strip_leading_cd(command: &str) -> Option<&str> {
    strip_cd(command, true)
}

/// [`strip_leading_cd`], with or without the line break ending the `cd`. The
/// run loop's classification ([`first_shell_command`]) does not take it: it
/// reads a `cd` on its own line as it always did, so that `cd /proj` and
/// `tail -n 20 /tmp/x.log` on the next line stays no read, and a poll of a
/// running job is never a refused repeat.
fn strip_cd(command: &str, newline_ends: bool) -> Option<&str> {
    let command = command.trim_start();
    let mut offset = 0;
    let mut first = true;
    loop {
        // The next whitespace-separated word, and where it ends.
        let rest = command[offset..].trim_start();
        if rest.is_empty() {
            // Only `cd …` and nothing after it, or no command at all.
            return if first { Some(command) } else { None };
        }
        let start = command.len() - rest.len();
        // A break between the last word and this one ends the `cd`.
        if newline_ends && !first && command[offset..start].contains('\n') {
            return Some(&command[offset..]);
        }
        let end = start + rest.find(char::is_whitespace).unwrap_or(rest.len());
        let word = &command[start..end];
        offset = end;
        if first {
            if word != "cd" {
                return Some(command);
            }
            first = false;
        } else if word == "&&" || word.ends_with(';') {
            return Some(&command[end..]);
        }
    }
}

/// The words of `command`'s first command: its program and arguments, up to
/// the first `|`, `&&`, `||` or `;`. A leading `cd <dir> &&` (or `cd <dir>;`)
/// is skipped, so `cd src && nl -ba f | head` gives `["nl", "-ba", "f"]`.
/// Empty for an empty command or a bare `cd`. A `cd` on a line of its own is
/// not skipped here (see [`strip_cd`]): `cd src\nls` gives nothing.
#[must_use]
pub fn first_shell_command(command: &str) -> Vec<&str> {
    let Some(rest) = strip_cd(command, false) else {
        return Vec::new();
    };
    let mut words = Vec::new();
    for token in rest.split_whitespace() {
        if matches!(token, "|" | "&&" | "||" | ";") {
            break;
        }
        if let Some(word) = token.strip_suffix(';') {
            words.extend(Some(word).filter(|part| !part.is_empty()));
            break;
        }
        words.push(token);
    }
    words
}

#[cfg(test)]
mod tests;
