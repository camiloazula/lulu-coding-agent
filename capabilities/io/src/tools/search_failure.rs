//! Why a search stage of a `bash` line failed (#889).
//!
//! `grep -E 'eval(' -rn . 2>/dev/null | head` exits 2 with nothing printed:
//! grep could not read its pattern, and the `2>/dev/null` threw its words
//! away. The result then said "stderr says which" of an stderr that was not
//! there. This module finds what grep said, and never guesses at it:
//!
//! 1. [`own_error_line`]: the search's own `grep: …` line, when the result
//!    holds one (its stderr, or a `2>&1` through its stdout). Quoted as it is.
//! 2. [`missing_paths`]: a path the stage names that is not there, read from
//!    the words alone, with no process.
//! 3. [`probe_command`]: the failing stage alone, again, with its stdin and
//!    stdout gone and its stderr read, held to five seconds, in the same
//!    sandbox, never as a job, and in a subshell, so the session's folder
//!    does not move. Only for a search program.
//!
//! What is wrong with a pattern is read from the words of that line, and not
//! from a regex dialect of ours ([`pattern_fix`]): `(` is an operator in an
//! extended expression and a letter in a basic one, and grep says which it
//! took it for.

use std::path::Path;
use std::time::Duration;

use capabilities_core::{CapabilityContext, ShellLine};

use crate::state::{BashEnd, Inner, Limits};
use crate::tools::bash_notes::{is_search, program_of};
use crate::tools::worktrees::{options, Flag};

/// How long the probe may run: it is a search that failed at once, and what
/// it learns is its first error line.
const PROBE_LIMIT: Duration = Duration::from_secs(5);

/// The most characters of grep's own words a result repeats.
const OWN_LINE_CHARS: usize = 200;

/// The most characters of a corrected pattern a note shows whole.
const PATTERN_CHARS: usize = 60;

/// The most missing paths a note names.
const NAMED_PATHS: usize = 3;

/// What is known of why a search failed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Explanation {
    /// The search's own error line.
    pub(crate) line: Option<String>,
    /// The line came from running the stage again, not from the result.
    pub(crate) rerun: bool,
    /// Paths the stage names that are not there.
    pub(crate) missing: Vec<String>,
    /// How to write the pattern, in words: write `eval\(` or use `-F`.
    pub(crate) fix: Option<String>,
}

impl Explanation {
    /// Whether it says anything.
    pub(crate) fn is_empty(&self) -> bool {
        self.line.is_none() && self.missing.is_empty()
    }

    /// The words that answer "why": no sentence end, no capital.
    pub(crate) fn why(&self) -> String {
        if let Some(line) = &self.line {
            let said = if self.rerun {
                format!("run on its own, that stage said `{line}`")
            } else {
                format!("it said `{line}`")
            };
            return match &self.fix {
                Some(fix) => format!("{said}; {fix}"),
                None => said,
            };
        }
        let named: Vec<String> = self
            .missing
            .iter()
            .take(NAMED_PATHS)
            .map(|path| format!("`{path}`"))
            .collect();
        let more = self.missing.len().saturating_sub(NAMED_PATHS);
        let list = if more > 0 {
            format!("{} and {more} more", named.join(", "))
        } else {
            named.join(", ")
        };
        let verb = if self.missing.len() == 1 {
            "is not there"
        } else {
            "are not there"
        };
        format!("{list} {verb}")
    }
}

/// The words and the spelling of one stage of the last pipeline of a line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stage {
    /// Its words, quotes taken off.
    pub(crate) words: Vec<String>,
    /// Its words as the line spells them.
    pub(crate) raw: Vec<String>,
    /// The line moves the shell, so the folder it started in is not the one
    /// this stage ran in.
    pub(crate) moves: bool,
}

/// Stage `stage` (from 1) of the last pipeline of `command`, or `None` when
/// the line's pipelines are not known.
pub(crate) fn stage_of(command: &str, stage: usize) -> Option<Stage> {
    let line = ShellLine::parse(command);
    let words = line
        .pipelines()?
        .last()?
        .get(stage.checked_sub(1)?)?
        .clone();
    let raw = line.raw_pipelines()?.last()?.get(stage - 1)?.clone();
    Some(Stage {
        words,
        raw,
        moves: line.moves,
    })
}

/// The search's own error line: the first line of `stderr`, then of `stdout`
/// (a `2>&1` sends it there), that starts with the name of the search
/// (`grep: parentheses not balanced`). `program` is the failing stage's;
/// another search's line is taken when none is its own. A `warning:` line is
/// the last choice: it says what grep found odd, not why it failed. A search
/// that opens its words on one line and ends them on another (`rg`'s `regex
/// parse error:` and `error: unclosed group`) gives both.
pub(crate) fn own_error_line(program: &str, stdout: &str, stderr: &str) -> Option<String> {
    let lines: Vec<&str> = stderr
        .lines()
        .chain(stdout.lines())
        .map(str::trim)
        .collect();
    let named = |line: &str, name: &str| {
        line.strip_prefix(name)
            .and_then(|rest| rest.strip_prefix(": "))
            .is_some_and(|rest| !rest.trim().is_empty())
    };
    let ours = |line: &str| named(line, program);
    let any = |line: &str| {
        line.split_once(": ")
            .is_some_and(|(name, _)| is_search(name) && named(line, name))
    };
    let pick = |wanted: &dyn Fn(&str) -> bool| {
        let found: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter(|(_, line)| wanted(line))
            .map(|(at, _)| at)
            .collect();
        found
            .iter()
            .copied()
            .find(|&at| !lines[at].contains("warning:"))
            .or_else(|| found.first().copied())
    };
    let at = pick(&ours).or_else(|| pick(&any))?;
    let mut line = lines[at].to_string();
    if line.ends_with(':') {
        if let Some(detail) = lines[at + 1..]
            .iter()
            .take(6)
            .find(|next| next.starts_with("error:"))
        {
            line.push(' ');
            line.push_str(detail);
        }
    }
    Some(line.chars().take(OWN_LINE_CHARS).collect())
}

/// The short options of `program` that take a value, and its long ones that
/// take the next word when no `=` gives it: what a getopt needs to tell its
/// pattern from its paths.
fn valued(program: &str) -> (&'static str, &'static [&'static str]) {
    match program {
        "rg" => (
            "efgmABCtTjMEdr",
            &[
                "regexp",
                "file",
                "glob",
                "iglob",
                "max-count",
                "after-context",
                "before-context",
                "context",
                "type",
                "type-not",
                "type-add",
                "threads",
                "max-columns",
                "encoding",
                "max-depth",
                "maxdepth",
                "ignore-file",
                "replace",
                "sort",
                "sortr",
                "engine",
                "pre",
                "pre-glob",
                "max-filesize",
                "path-separator",
            ],
        ),
        "ag" => (
            "ABCGgmpW",
            &[
                "after",
                "before",
                "context",
                "file-search-regex",
                "depth",
                "ignore",
                "ignore-dir",
                "max-count",
                "path-to-ignore",
                "width",
                "workers",
            ],
        ),
        _ => (
            "efmABCdD",
            &[
                "regexp",
                "file",
                "max-count",
                "after-context",
                "before-context",
                "context",
                "directories",
                "devices",
                "include",
                "include-dir",
                "exclude",
                "exclude-dir",
                "exclude-from",
                "binary-files",
                "label",
                "group-separator",
            ],
        ),
    }
}

/// A search's words taken apart: the patterns it was given and the paths.
struct Read<'a> {
    program: &'a str,
    /// The search takes its patterns as extended ones (`-E`, `-P`, `egrep`,
    /// `rg`, `ag`): a bare parenthesis is the operator, an escaped one a
    /// letter.
    extended: bool,
    patterns: Vec<&'a str>,
    paths: Vec<&'a str>,
}

/// `words` (a stage's, quotes off) read as a search: its patterns (`-e`
/// values, or the first word that is no option) and its paths (what remains;
/// all the words when the patterns came from `-e` or `-f`). `None` when the
/// stage is no search.
fn read(words: &[String]) -> Option<Read<'_>> {
    let (program, args) = program_of(words)?;
    if !is_search(program) {
        return None;
    }
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let (short, long) = valued(program);
    let (flags, mut operands) = options(&args, short, long);
    let mut patterns: Vec<&str> = flags
        .iter()
        .filter_map(|flag| match flag {
            Flag::Short('e', Some(value)) | Flag::Long("regexp", Some(value)) => Some(*value),
            _ => None,
        })
        .collect();
    let from_file = flags
        .iter()
        .any(|flag| matches!(flag, Flag::Short('f', _) | Flag::Long("file", _)));
    if patterns.is_empty() && !from_file && !operands.is_empty() {
        patterns.push(operands.remove(0));
    }
    let extended = matches!(program, "egrep" | "rg" | "ag")
        || flags.iter().any(|flag| match flag {
            Flag::Short(letter, _) => matches!(letter, 'E' | 'P'),
            Flag::Long(name, _) => ["extended-regexp", "perl-regexp"].contains(name),
        });
    Some(Read {
        program,
        extended,
        patterns,
        paths: operands,
    })
}

/// The paths the search stage `words` names that are not there, as the line
/// writes them. A word that holds a glob or a `$`, a `~`, or a `{` is not
/// read: the shell may make it into something else. A line that moves the
/// shell is not read at all ([`Stage::moves`]: the caller leaves it out).
/// Nothing is run: this is a look at the file system.
pub(crate) fn missing_paths(words: &[String], started_in: &Path) -> Vec<String> {
    let Some(search) = read(words) else {
        return Vec::new();
    };
    search
        .paths
        .iter()
        .filter(|path| {
            let path: &str = path;
            !path.is_empty()
                && path != "-"
                && !path.contains(['*', '?', '[', '$', '`', '{'])
                && !path.starts_with('~')
        })
        .filter(|path| std::fs::symlink_metadata(started_in.join(path)).is_err())
        .map(|path| (*path).to_string())
        .collect()
}

/// Whether `raw`, a word as the line spells it, expands: a `$` or a backtick
/// outside single quotes (`'foo$'` does not, `"$HOME"` does).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn expands(raw: &str) -> bool {
    let mut single = false;
    let mut double = false;
    let mut chars = raw.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' if !single => {
                chars.next();
            }
            '\'' if !double => single = !single,
            '"' if !single => double = !double,
            '$' | '`' if !single => return true,
            _ => {}
        }
    }
    false
}

/// `text` as one word of a shell line, in single quotes.
fn single_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

/// Options that run another program, which a probe never repeats.
const RUNS_PROGRAMS: [&str; 2] = ["--pre", "--pre-glob"];

/// The line that runs the search stage whose spelling is `raw` once more, for
/// what it says: in a subshell that goes to `started_in` (the folder the line
/// started in, so the shell's own folder never moves), with no stdin and no
/// stdout. Its stderr is the point, and is the caller's to read. `None` when
/// the stage is not a search by a plain name (`sudo grep`, `$GREP`), when a
/// word of it expands (`$` or a backtick outside single quotes: a value that
/// may be another now), or when a program option would run another program.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn probe_command(raw: &[String], started_in: &Path) -> Option<String> {
    let assignment = |word: &str| {
        word.split_once('=').is_some_and(|(name, _)| {
            !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !name.starts_with(|c: char| c.is_ascii_digit())
        })
    };
    let program = raw.iter().find(|word| !assignment(word))?;
    let plain = !program.is_empty()
        && program
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '/' | '+' | '-'));
    let name = program.rsplit('/').next().unwrap_or(program);
    if !plain || !is_search(name) {
        return None;
    }
    if raw.iter().any(|word| expands(word)) {
        return None;
    }
    if raw.iter().any(|word| {
        RUNS_PROGRAMS
            .iter()
            .any(|option| word == option || word.starts_with(&format!("{option}=")))
    }) {
        return None;
    }
    let dir = single_quoted(started_in.to_str()?);
    Some(format!(
        "( cd -- {dir} && {} </dev/null >/dev/null )",
        raw.join(" ")
    ))
}

/// What to write instead, read from `error`, a search's own words, and the
/// patterns the search was given. The words name the kind of thing wrong (a
/// parenthesis, a bracket, a brace: `parentheses not balanced`, `Unmatched (
/// or \(`, `unclosed group`); the pattern says which one of them it is, and
/// the fix is that character's escape toggled as written: `eval(` becomes
/// `eval\(`, and `eval\(`, where `\(` opens a group, becomes `eval(`. It is
/// no model of a dialect: the words decide whether this is the case, and none
/// of them, or no such character in the pattern, is no advice. `-F` is the
/// way out of every one of them (`-Q` for `ag`).
pub(crate) fn pattern_fix(
    program: &str,
    extended: bool,
    patterns: &[&str],
    error: &str,
) -> Option<String> {
    let error = error.to_ascii_lowercase();
    let names = |words: &[&str]| words.iter().any(|word| error.contains(word));
    let pair = if names(&[
        "parenthes",
        "unclosed group",
        "unopened group",
        "unmatched (",
        "unmatched )",
        "unterminated group",
    ]) {
        ('(', ')')
    } else if names(&["bracket", "unmatched [", "unclosed character class"]) {
        ('[', ']')
    } else if names(&[
        "brace",
        "unmatched {",
        "unmatched \\{",
        "counted repetition",
    ]) {
        ('{', '}')
    } else {
        return None;
    };
    let flag = if program == "ag" { "-Q" } else { "-F" };
    patterns.iter().find_map(|pattern| {
        let (at, escaped) = unmatched(pattern, pair, extended)?;
        // The escape is toggled: take the backslash off, or put one on.
        let mut fixed = (*pattern).to_string();
        let shown_at = if escaped {
            fixed.remove(at);
            at
        } else {
            fixed.insert(at, '\\');
            at + 1
        };
        let shown = fragment(&fixed, shown_at);
        let tail = if escaped { " (no backslash)" } else { "" };
        Some(format!("write `{shown}` or use `{flag}`{tail}"))
    })
}

/// Where the first parenthesis (bracket, brace) of `pattern` that has no
/// partner is, as a byte index, and whether it is written escaped (the index
/// is then the backslash's). A bare one pairs with a bare one and an escaped
/// one with an escaped one. A bracket that closes (`[(]`) holds its
/// characters as letters.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn unmatched(pattern: &str, (open, close): (char, char), extended: bool) -> Option<(usize, bool)> {
    let chars: Vec<(usize, char)> = pattern.char_indices().collect();
    let mut bare: Vec<usize> = Vec::new();
    let mut escaped: Vec<usize> = Vec::new();
    let mut stray: Vec<(usize, bool)> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let (at, c) = chars[i];
        if c == '\\' {
            let next = chars.get(i + 1).map(|&(_, next)| next);
            if next == Some(open) {
                escaped.push(at);
            } else if next == Some(close) && escaped.pop().is_none() && open != '[' {
                stray.push((at, true));
            }
            i += 2;
            continue;
        }
        if c == '[' && open != '[' {
            // A bracket expression: its characters are letters.
            let mut end = i + 1;
            if chars.get(end).is_some_and(|(_, c)| *c == '^') {
                end += 1;
            }
            if chars.get(end).is_some_and(|(_, c)| *c == ']') {
                end += 1;
            }
            while end < chars.len() && chars[end].1 != ']' {
                end += 1;
            }
            if end < chars.len() {
                i = end + 1;
                continue;
            }
        }
        if c == open {
            bare.push(at);
        } else if c == close && bare.pop().is_none() && open == '(' {
            stray.push((at, false));
        }
        i += 1;
    }
    // Both spellings are unpaired: an extended pattern reads the bare one as
    // the operator (the escaped one is then a letter and no fault), a basic
    // one the escaped one. Otherwise the first in the pattern.
    let mut found: Vec<(usize, bool)> = bare
        .into_iter()
        .map(|at| (at, false))
        .chain(escaped.into_iter().map(|at| (at, true)))
        .chain(stray)
        .collect();
    if found.iter().any(|&(_, escaped)| escaped) && found.iter().any(|&(_, escaped)| !escaped) {
        found.retain(|&(_, escaped)| escaped != extended);
    }
    found.into_iter().min_by_key(|(at, _)| *at)
}

/// `fixed` as a note shows it: whole when short, else the part between the
/// `|`s around `at`, else a window of it.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn fragment(fixed: &str, at: usize) -> String {
    if fixed.chars().count() <= PATTERN_CHARS {
        return fixed.to_string();
    }
    let bars: Vec<usize> = fixed
        .char_indices()
        .filter(|&(i, c)| c == '|' && !fixed[..i].ends_with('\\'))
        .map(|(i, _)| i)
        .collect();
    let start = bars.iter().rev().find(|&&i| i < at).map_or(0, |&i| i + 1);
    let end = bars
        .iter()
        .find(|&&i| i >= at)
        .copied()
        .unwrap_or(fixed.len());
    let part = &fixed[start..end];
    if part.chars().count() <= PATTERN_CHARS {
        return part.to_string();
    }
    // A window of it, `…` where it was cut.
    let chars: Vec<char> = fixed.chars().collect();
    let centre = fixed[..at].chars().count();
    let from = centre.saturating_sub(PATTERN_CHARS / 2);
    let to = (from + PATTERN_CHARS).min(chars.len());
    let window: String = chars[from..to].iter().collect();
    format!(
        "{}{window}{}",
        if from > 0 { "…" } else { "" },
        if to < chars.len() { "…" } else { "" }
    )
}

/// Whether `words` name a search program anywhere: as the program, or behind
/// a wrapper that runs it (`timeout 5 grep`, `xargs grep`, `find -exec grep`).
fn mentions_search(words: &[String]) -> bool {
    words
        .iter()
        .any(|word| is_search(word.rsplit('/').next().unwrap_or(word)))
}

/// Whether the search `words` stop at the first match, which a search then
/// exits 0 on even after it printed an error (`grep -q pattern missing src`):
/// `-q`, `--quiet`, `--silent`, or a short-option cluster holding `q` (`-qE`,
/// `-rqn`). Words after `--` are operands. A word that only looks like one (the
/// value of `-e`) makes it stop too: the check errs toward "not quiet".
fn stops_at_a_match(words: &[String]) -> bool {
    let Some((_, args)) = program_of(words) else {
        return false;
    };
    args.iter()
        .take_while(|word| word.as_str() != "--")
        .any(|word| match word.strip_prefix("--") {
            Some(long) => matches!(long, "quiet" | "silent"),
            None => word.starts_with('-') && word.len() > 1 && word.contains('q'),
        })
}

/// Whether an error line of the call's output can be put to the failing
/// search stage, the last pipeline's. The output of a call is one stderr (and
/// one stdout) for every stage of the line, so a `grep: …` line is the failing
/// stage's only when no other search could have said it:
///
/// - the stage's own stderr reaches the output (no `2>/dev/null`);
/// - no search runs in a pipeline that is not part of the `&&` chain that ends
///   at the failing one. A search in that chain exited 0 (or the chain would
///   not have gone on) and wrote no error, if its status is the search's: it
///   is the last stage of its pipeline, and run by name, not behind a
///   wrapper whose status is not its own;
/// - none of the other stages of the last pipeline that name a search
///   exited with a failure of its own.
///
/// A line whose pipelines are not known from its separators (a subshell, a
/// group) is not attributed. When it is not, [`explain`] looks at the stage on
/// its own.
pub(crate) fn error_is_stage_s(command: &str, stage: usize, pipe_status: &[i32]) -> bool {
    let line = ShellLine::parse(command);
    let (Some(pipelines), Some(ends), Some(aways)) = (
        line.pipelines(),
        line.pipeline_ends(),
        line.pipeline_stderr_away(),
    ) else {
        return false;
    };
    let Some((last, earlier)) = pipelines.split_last() else {
        return false;
    };
    let direct = |words: &Vec<String>| program_of(words).is_some_and(|(name, _)| is_search(name));
    if stage == 0
        || last.len() != pipe_status.len()
        || stage > last.len()
        || aways.last().is_some_and(|away| away[stage - 1])
    {
        return false;
    }
    // The pipelines `&&` joins, in an unbroken run, to the last one.
    let mut chain = earlier.len();
    while chain > 0 && ends[chain - 1] == "&&" {
        chain -= 1;
    }
    let earlier_is_quiet = earlier.iter().enumerate().all(|(at, pipeline)| {
        pipeline.iter().enumerate().all(|(index, words)| {
            !mentions_search(words)
                || (at >= chain
                    && index + 1 == pipeline.len()
                    && direct(words)
                    && !stops_at_a_match(words))
        })
    });
    earlier_is_quiet
        && last.iter().enumerate().all(|(at, words)| {
            // 141 is `SIGPIPE`: the stage was ended, it did not fail.
            at + 1 == stage
                || !mentions_search(words)
                || pipe_status[at] < 2
                || pipe_status[at] == 141
        })
}

/// Whether the failing search stage `stage` of the last pipeline of `command`
/// sends its own stderr away (`2>/dev/null`), so nothing of what it said is in
/// the result.
pub(crate) fn stage_discards_stderr(command: &str, stage: usize) -> bool {
    ShellLine::parse(command)
        .pipeline_stderr_away()
        .and_then(|aways| {
            aways
                .last()
                .and_then(|away| away.get(stage.checked_sub(1)?))
                .copied()
        })
        .unwrap_or(false)
}

/// The explanation the result holds on its own: the search's error line, with
/// how to write the pattern. `None` when it holds none (its stderr was thrown
/// away). A pure function of the words and the output, so a job's result gets
/// it too.
pub(crate) fn from_output(stage: &Stage, stdout: &str, stderr: &str) -> Option<Explanation> {
    let read = read(&stage.words)?;
    let line = own_error_line(read.program, stdout, stderr)?;
    let fix = pattern_fix(read.program, read.extended, &read.patterns, &line);
    Some(Explanation {
        line: Some(line),
        rerun: false,
        missing: Vec::new(),
        fix,
    })
}

/// Why search stage `stage` of `command` failed, when the result does not
/// say: a path it names that is not there, else what it says when it is run
/// again (see the module doc). `None` when neither tells anything, or the
/// line moves the shell, or it is not known where it started.
pub(crate) async fn explain(
    inner: &Inner,
    ctx: &CapabilityContext,
    command: &str,
    stage: usize,
    started_in: Option<&Path>,
) -> Option<Explanation> {
    let started_in = started_in?;
    let stage = stage_of(command, stage)?;
    if stage.moves {
        return None;
    }
    let words = stage.words.clone();
    let folder = started_in.to_path_buf();
    let missing = tokio::task::spawn_blocking(move || missing_paths(&words, &folder))
        .await
        .ok()?;
    if !missing.is_empty() {
        return Some(Explanation {
            missing,
            ..Explanation::default()
        });
    }
    let search = read(&stage.words)?;
    let probe = probe_command(&stage.raw, started_in)?;
    // The probe reports to nobody: it is not the model's call.
    let mut quiet = ctx.clone();
    quiet.tool_progress = None;
    let limits = Limits {
        job_after: None,
        hard: PROBE_LIMIT,
    };
    let Ok(BashEnd::Done { out, .. }) = inner.bash_with(&quiet, &probe, limits).await else {
        return None;
    };
    let line = own_error_line(search.program, "", &out.stderr)?;
    // A refusal by the sandbox is not the search's: the probe has no grants.
    if line.contains("Operation not permitted") {
        return None;
    }
    let fix = pattern_fix(search.program, search.extended, &search.patterns, &line);
    Some(Explanation {
        line: Some(line),
        rerun: true,
        missing: Vec::new(),
        fix,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(line: &str) -> Vec<String> {
        stage_of(line, 1).expect("one stage").words
    }

    #[test]
    fn a_search_says_its_own_words_and_a_warning_is_the_last_choice() {
        let stderr = "grep: warning: stray \\ before (\ngrep: parentheses not balanced\n";
        assert_eq!(
            own_error_line("grep", "", stderr).as_deref(),
            Some("grep: parentheses not balanced")
        );
        // The line may have gone through a `2>&1` to stdout.
        assert_eq!(
            own_error_line("grep", "grep: nothere: No such file or directory\n", "").as_deref(),
            Some("grep: nothere: No such file or directory")
        );
        // Only a warning: better than none.
        assert_eq!(
            own_error_line("grep", "", "grep: warning: stray \\ before (\n").as_deref(),
            Some("grep: warning: stray \\ before (")
        );
        // Another search's line when the stage's own is not there; no line
        // that only looks like one.
        assert_eq!(
            own_error_line("rg", "", "grep: x: Is a directory\n").as_deref(),
            Some("grep: x: Is a directory")
        );
        assert_eq!(own_error_line("grep", "grep:\ngrepx: y\nls: z\n", ""), None);
        assert_eq!(own_error_line("grep", "", ""), None);
        // `rg` ends its words on a later line.
        let rg = "rg: regex parse error:\n    (?:eval()\n          ^\nerror: unclosed group\n";
        assert_eq!(
            own_error_line("rg", "", rg).as_deref(),
            Some("rg: regex parse error: error: unclosed group")
        );
    }

    #[test]
    fn an_error_line_is_the_failing_stages_only_when_no_other_search_could_say_it() {
        let own = error_is_stage_s;
        assert!(own("grep -E 'a(' . | head", 1, &[2, 0]));
        assert!(own("grep -E 'a(' . | grep -v b | head", 1, &[2, 1, 0]));
        // Another search failed in the same pipeline, or ran before it.
        assert!(!own("grep a . | grep -E 'b(' | head", 2, &[2, 2, 0]));
        assert!(!own("grep a missing; grep -E 'b(' . | head", 1, &[2, 0]));
        assert!(!own("grep a . || grep -E 'b(' . | head", 1, &[2, 0]));
        assert!(!own(
            "grep a . ; grep b . && grep -E 'b(' . | head",
            1,
            &[2, 0]
        ));
        // An earlier search `&&` leads to the failing one exited 0 and wrote
        // nothing, behind a `cd` or not.
        assert!(own("grep a . && grep -E 'b(' . | head", 1, &[2, 0]));
        assert!(own(
            "cd /r && grep -rln TODO src && grep -E 'b(' -rn . | head",
            1,
            &[2, 0]
        ));
        // Not when its status is not its own: it was not the last stage, or
        // it ran behind a wrapper.
        assert!(!own("grep a . | head && grep -E 'b(' . | head", 1, &[2, 0]));
        assert!(!own(
            "timeout 5 grep a . && grep -E 'b(' . | head",
            1,
            &[2, 0]
        ));
        assert!(!own(
            "find . -exec grep a {} + && grep -E 'b(' . | head",
            1,
            &[2, 0]
        ));
        assert!(!own(
            "timeout 5 grep -rn foo missing_dir; grep -E 'eval(' -rn . 2>/dev/null | head",
            1,
            &[2, 0]
        ));
        assert!(!own(
            "timeout 5 grep a missing | grep -E 'b(' . | head",
            2,
            &[2, 2, 0]
        ));
        // A search that stops at its first match exits 0 after an error.
        for quiet in ["-q", "--quiet", "--silent", "-qE", "-rqn", "-nq"] {
            let line =
                format!("grep {quiet} TODO missing.txt src/a.rs && grep -E 'eval(' -rn . | head");
            assert!(!own(&line, 1, &[2, 0]), "{line}");
        }
        assert!(own(
            "grep -rn TODO -- -q src && grep -E 'eval(' -rn . | head",
            1,
            &[2, 0]
        ));
        assert!(!own(
            "rg -q TODO missing.txt && rg 'eval(' | head",
            1,
            &[2, 0]
        ));
        // The stage's own stderr does not reach the result.
        assert!(!own("grep -E 'a(' . 2>/dev/null | head", 1, &[2, 0]));
        assert!(own("grep -E 'a(' . 2>&1 | head", 1, &[2, 0]));
        // Not known which stage is which.
        assert!(!own("(grep -E 'b(' . | head)", 1, &[2, 0]));
        assert!(!own("grep -E 'b(' . | head", 1, &[2]));
    }

    #[test]
    fn only_a_stage_that_sends_its_stderr_away_discards_it() {
        assert!(stage_discards_stderr(
            "grep -E 'a(' . 2>/dev/null | head",
            1
        ));
        assert!(!stage_discards_stderr(
            "grep -E 'a(' . | head 2>/dev/null",
            1
        ));
        assert!(!stage_discards_stderr("cd r && grep -E 'a(' . | head", 1));
        assert!(!stage_discards_stderr("(grep -E 'a(' . 2>/dev/null)", 1));
    }

    #[test]
    fn the_fix_is_read_from_greps_words_and_toggles_the_escape_as_written() {
        let fix = |program: &str, pattern: &str, error: &str| {
            pattern_fix(program, false, &[pattern], error)
        };
        // BSD and GNU wordings, ERE and BRE.
        assert_eq!(
            fix("grep", "eval(", "grep: parentheses not balanced").as_deref(),
            Some("write `eval\\(` or use `-F`")
        );
        assert_eq!(
            fix("grep", "eval(", "grep: Unmatched ( or \\(").as_deref(),
            Some("write `eval\\(` or use `-F`")
        );
        assert_eq!(
            fix("grep", "eval)", "grep: Unmatched ) or \\)").as_deref(),
            Some("write `eval\\)` or use `-F`")
        );
        // `\(` opens a group in a basic expression: unescape it.
        assert_eq!(
            fix("grep", "eval\\(", "grep: parentheses not balanced").as_deref(),
            Some("write `eval(` or use `-F` (no backslash)")
        );
        assert_eq!(
            fix("grep", "a[bc", "grep: brackets ([ ]) not balanced").as_deref(),
            Some("write `a\\[bc` or use `-F`")
        );
        assert_eq!(
            fix("grep", "a{1", "grep: braces not balanced").as_deref(),
            Some("write `a\\{1` or use `-F`")
        );
        assert_eq!(
            fix(
                "rg",
                "eval(",
                "rg: regex parse error: error: unclosed group"
            )
            .as_deref(),
            Some("write `eval\\(` or use `-F`")
        );
        assert_eq!(
            fix("ag", "eval(", "ERR: parentheses not balanced").as_deref(),
            Some("write `eval\\(` or use `-Q`")
        );
        // A balanced pair is not the problem; neither is a bracket's content.
        assert_eq!(fix("grep", "f(x)", "grep: parentheses not balanced"), None);
        assert_eq!(fix("grep", "[(]x", "grep: parentheses not balanced"), None);
        // Words that name nothing of the kind give no advice.
        assert_eq!(
            fix("grep", "eval(", "grep: repetition-operator operand invalid"),
            None
        );
        assert_eq!(
            fix("grep", "eval(", "grep: nothere: No such file or directory"),
            None
        );
        // The character that is alone is the one named, among several.
        assert_eq!(
            pattern_fix(
                "grep",
                false,
                &["a(b)", "eval("],
                "grep: parentheses not balanced",
            )
            .as_deref(),
            Some("write `eval\\(` or use `-F`")
        );
    }

    /// The incident's pattern is long: the note shows the part that was wrong.
    #[test]
    fn a_long_pattern_shows_the_alternative_that_was_wrong() {
        let pattern = "eval|eval\\(|eval_command|exec_command_with_a_long_name|\
                       another_alternative_that_is_long|eval(";
        let fix =
            pattern_fix("grep", true, &[pattern], "grep: parentheses not balanced").expect("a fix");
        assert_eq!(fix, "write `eval\\(` or use `-F`", "{fix}");
        // The same pattern read as a basic one: there `\(` is the group.
        let basic = pattern_fix("grep", false, &[pattern], "grep: parentheses not balanced")
            .expect("a fix");
        assert_eq!(basic, "write `eval(` or use `-F` (no backslash)");
        let wide = format!("{}(", "x".repeat(100));
        let fix =
            pattern_fix("grep", true, &[&wide], "grep: parentheses not balanced").expect("a fix");
        assert!(
            fix.starts_with("write `…") && fix.ends_with("\\(` or use `-F`"),
            "{fix}"
        );
    }

    #[test]
    fn a_stage_is_read_as_its_patterns_and_its_paths() {
        let paths = |line: &str| {
            let words = words(line);
            read(&words)
                .map(|read| (read.patterns.join("|"), read.paths.join("|")))
                .expect("a search")
        };
        assert_eq!(
            paths("grep -rn foo src tests"),
            ("foo".into(), "src|tests".into())
        );
        assert_eq!(
            paths("grep -E -e a -e b -A 2 --include '*.rs' src"),
            ("a|b".into(), "src".into())
        );
        assert_eq!(
            paths("grep -rnf pats.txt src"),
            (String::new(), "src".into())
        );
        assert_eq!(
            paths("LANG=C rg -g '*.rs' -t rust eval src"),
            ("eval".into(), "src".into())
        );
        assert_eq!(paths("grep --regexp=eval ."), ("eval".into(), ".".into()));
        assert!(read(&words("ls -la")).is_none());
    }

    #[test]
    fn a_path_that_is_not_there_is_named_from_the_words_alone() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("src")).unwrap();
        let missing = |line: &str| missing_paths(&words(line), dir.path());
        assert_eq!(
            missing("grep -rn foo src tests nothere"),
            ["tests", "nothere"]
        );
        assert!(missing("grep -rn foo src").is_empty());
        // The pattern is no path, and `-e` leaves the first word to the paths.
        assert_eq!(missing("grep -rn eval src"), Vec::<String>::new());
        assert_eq!(missing("grep -e foo tests"), ["tests"]);
        // A word the shell may make into something else is not judged.
        for line in [
            "grep -rn foo 'sr*'",
            "grep -rn foo \"$HOME/x\"",
            "grep -rn foo ~/nothere",
            "grep -rn foo '{a,b}'",
            "grep -rn foo -",
        ] {
            assert!(missing(line).is_empty(), "{line}");
        }
        assert!(missing("ls nothere").is_empty());
    }

    #[test]
    fn the_probe_repeats_the_stage_as_written_and_only_a_plain_search() {
        let dir = Path::new("/work/it's here");
        let probe = |line: &str| stage_of(line, 1).and_then(|stage| probe_command(&stage.raw, dir));
        assert_eq!(
            probe("grep -E 'eval(' -rn . 2>/dev/null").as_deref(),
            Some("( cd -- '/work/it'\\''s here' && grep -E 'eval(' -rn . </dev/null >/dev/null )")
        );
        assert_eq!(
            probe("LANG=C /usr/bin/grep -rn \"a b\" 'x y'").as_deref(),
            Some("( cd -- '/work/it'\\''s here' && LANG=C /usr/bin/grep -rn \"a b\" 'x y' </dev/null >/dev/null )")
        );
        // A `$` in single quotes is a letter; outside them it may be another.
        assert!(probe("grep -E 'foo$' .").is_some());
        assert!(probe("grep -E foo\\$ .").is_some());
        for line in [
            "grep -E \"$PATTERN\" .",
            "grep -E `cat p` .",
            "grep $FLAGS foo .",
            "rg --pre cat foo .",
            "rg --pre=cat foo .",
            "sudo grep foo .",
            "$GREP foo .",
            "ls .",
            "xargs grep foo",
        ] {
            assert_eq!(probe(line), None, "{line}");
        }
    }

    #[test]
    fn a_job_or_a_run_that_kept_stderr_gets_its_explanation_from_the_output() {
        let stage = stage_of("grep -E 'eval(' -rn . | head", 1).expect("a stage");
        let said = from_output(&stage, "", "grep: parentheses not balanced\n").expect("said");
        assert_eq!(said.line.as_deref(), Some("grep: parentheses not balanced"));
        assert!(!said.rerun);
        assert_eq!(said.fix.as_deref(), Some("write `eval\\(` or use `-F`"));
        assert_eq!(
            said.why(),
            "it said `grep: parentheses not balanced`; write `eval\\(` or use `-F`"
        );
        assert_eq!(from_output(&stage, "", ""), None);
        let nothere = stage_of("grep -rn foo nothere | head", 1).expect("a stage");
        let said =
            from_output(&nothere, "", "grep: nothere: No such file or directory\n").expect("said");
        assert_eq!(said.fix, None);
    }

    #[test]
    fn the_explanation_names_missing_paths_in_words() {
        let one = Explanation {
            missing: vec!["tests".into()],
            ..Explanation::default()
        };
        assert_eq!(one.why(), "`tests` is not there");
        let many = Explanation {
            missing: ["a", "b", "c", "d", "e"].map(String::from).to_vec(),
            ..Explanation::default()
        };
        assert_eq!(many.why(), "`a`, `b`, `c` and 2 more are not there");
        assert!(Explanation::default().is_empty());
        assert!(!one.is_empty());
    }
}
