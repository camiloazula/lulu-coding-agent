//! A `bash` line that only reads one file, as the `read` call it is. The model
//! reaches for `sed -n '270,340p' f` and `cat f` in spite of the tool
//! descriptions; the run loop serves such a line with the real `read`, so that
//! the permission gate, the journal and the grounding ledger record a read of
//! the file and its lines (`plain_read`). The parsing lives here and the agent
//! applies it, the way `tool_alias` is applied.
//!
//! The set is deliberately small: one simple command, no operator of any kind
//! (a pipe, `&&`, `;`, a redirect, a heredoc, `&`), a program that is exactly
//! `cat`, `head`, `tail` or `sed`, and one literal file word. Everything else
//! stays a shell line.
//!
//! `find … -exec cat {} \;` cannot be a `read`: the files are not known before
//! the `find` runs. [`find_exec_cat`] cuts it to the `find`, and the io
//! capability lists the paths instead.

use crate::shell_kind::has_writing_form;
use crate::shell_line::sole_plain_command;

/// A plain read of one file: the path as the line spells it, and the lines
/// asked for (1-based, inclusive; `None` is the start or the end of the file).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlainRead {
    pub path: String,
    pub start_line: Option<u64>,
    pub end_line: Option<u64>,
}

/// Largest file `read` returns whole when no line range is given. Above it the
/// tool asks for a range instead of loading the file. The size is checked on
/// the file before any byte is read, and a line that reads a larger file is
/// not served by `read` (it would answer by asking for the lines through
/// `bash`, and the two would send the model back and forth).
pub const MAX_UNRANGED_READ_BYTES: u64 = 1_000_000;

/// What `head` shows without a count.
const HEAD_DEFAULT_LINES: u64 = 10;

/// The read `command` is, when it is one command reading one file and nothing
/// else:
///
/// - `cat FILE`
/// - `head FILE` (the first 10 lines), `head -n N FILE`, `head -N FILE`,
///   `head -nN FILE`, `head --lines=N FILE`
/// - `tail -n +K FILE`, `tail -n+K FILE` (from line K)
/// - `sed -n 'Xp' FILE`, `sed -n 'X,Yp' FILE`, `sed -n 'X,$p' FILE`
///
/// Any operator, redirect or wrapper, any other option, several files, and a
/// file word that is a glob, a variable, a `~` or an option is left to the
/// shell (`None`). `tail -n N` (the last N lines) is left out: it needs the
/// file's line count.
#[must_use]
pub fn plain_read(command: &str) -> Option<PlainRead> {
    let words = sole_plain_command(command)?;
    let program = words[0].rsplit('/').next().unwrap_or(&words[0]);
    let args: Vec<&str> = words[1..].iter().map(String::as_str).collect();
    let (file, start_line, end_line) = match (program, args.as_slice()) {
        ("cat", [file]) => (*file, None, None),
        ("head", [file]) => (*file, Some(1), Some(HEAD_DEFAULT_LINES)),
        ("head", ["-n", count, file]) => (*file, Some(1), Some(positive(count)?)),
        ("head", [option, file]) => {
            let count = option
                .strip_prefix("--lines=")
                .or_else(|| option.strip_prefix("-n"))
                .or_else(|| option.strip_prefix('-'))?;
            (*file, Some(1), Some(positive(count)?))
        }
        ("tail", ["-n", from, file]) => (*file, Some(positive(from.strip_prefix('+')?)?), None),
        ("tail", [option, file]) => {
            let from = option.strip_prefix("-n+")?;
            (*file, Some(positive(from)?), None)
        }
        ("sed", ["-n", script, file]) => {
            let (start, end) = sed_range(script)?;
            (*file, Some(start), end)
        }
        _ => return None,
    };
    is_plain_file_word(file).then(|| PlainRead {
        path: file.to_string(),
        start_line,
        end_line,
    })
}

/// A count or a line number: digits only, at least 1.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn positive(text: &str) -> Option<u64> {
    if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u64>()
        .ok()
        .filter(|n| (1..=i64::MAX as u64).contains(n))
}

/// The lines a `sed -n` script prints: `Xp`, `X,Yp` (Y at least X) or `X,$p`.
/// The end is `None` for the end of the file.
fn sed_range(script: &str) -> Option<(u64, Option<u64>)> {
    let body = script.strip_suffix('p')?;
    let Some((start, end)) = body.split_once(',') else {
        let line = positive(body)?;
        return Some((line, Some(line)));
    };
    let start = positive(start)?;
    if end == "$" {
        return Some((start, None));
    }
    let end = positive(end)?;
    (end >= start).then_some((start, Some(end)))
}

/// A file word the shell would pass on as it stands: not an option, not the
/// home folder, and none of the characters a shell expands.
fn is_plain_file_word(word: &str) -> bool {
    !word.is_empty()
        && !word.starts_with(['-', '~'])
        && !word.contains(['*', '?', '[', ']', '{', '}', '$', '`'])
}

/// `command` without its trailing `-exec cat {} \;` (or `+`), when it is one
/// `find` that does nothing else: the line that lists the paths the `cat`
/// would have printed. `None` for any other line, for a `find` with a second
/// `-exec`, a `-delete` or another writing form, and for one behind a `cd` or
/// any other operator.
#[must_use]
pub fn find_exec_cat(command: &str) -> Option<String> {
    let line = command.trim();
    let line = [r"\;", "';'", "\";\"", "+"]
        .iter()
        .find_map(|terminator| strip_word(line, terminator))?;
    let line = strip_word(line, "{}")
        .or_else(|| strip_word(line, "'{}'"))
        .or_else(|| strip_word(line, "\"{}\""))?;
    let line = strip_word(line, "cat")?;
    let listing = strip_word(line, "-exec")?;
    let words = sole_plain_command(listing)?;
    let program = words[0].rsplit('/').next().unwrap_or(&words[0]);
    let args: Vec<&str> = words[1..].iter().map(String::as_str).collect();
    (program == "find" && !has_writing_form("find", &args)).then(|| listing.to_string())
}

/// `line` without its last word `word`, and the blanks before it. The word must
/// stand alone: preceded by whitespace.
fn strip_word<'a>(line: &'a str, word: &str) -> Option<&'a str> {
    let rest = line.strip_suffix(word)?;
    rest.ends_with(char::is_whitespace).then(|| rest.trim_end())
}

#[cfg(test)]
mod tests;
