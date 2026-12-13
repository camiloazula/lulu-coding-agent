//! Which pipelines of a `bash` line stopped at their own `| head -N`, read
//! from the line and the stdout it printed.
//!
//! A model writes several searches in one line, each behind an `echo` banner:
//! `echo "=== exec ==="; grep -rn … | head -60; echo "=== fs ==="; grep -rn …
//! | head -40`. A count of the whole stdout against one limit finds neither
//! cut: the banners are lines too, and each search has its own limit. This
//! reads the line as its pipelines ([`ShellLine::pipelines`]), takes the
//! banners the line printed (`echo` with plain words) as the places where the
//! output of one part ends and the next begins, and counts the lines of each
//! part. A pipeline is cut when it is the only one that printed into its part,
//! its last command is `head` with a line count and no file, and its part has
//! exactly that many lines.
//!
//! It abstains whenever the parts cannot be told apart: a banner it cannot
//! find in the output, in the order the line prints them; an `echo` whose
//! words are not the line it prints (`-n`, an escape with `-e`, a variable);
//! two pipelines that print into one part; a part bounded by an empty banner
//! (`echo ""`), which any empty line of output could be; a line with a
//! subshell, a group, a loop or a construct the tokenizer does not model. A
//! miss is a missing note, never a false one.

use crate::ShellLine;

/// Programs that print nothing to stdout: a pipeline of only these is no part
/// of the output.
const SILENT: [&str; 7] = ["cd", "true", ":", "set", "export", "unset", "shopt"];

/// Words that start a compound command, whose parts are not one pipeline each.
const COMPOUND: [&str; 12] = [
    "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "{",
];

/// A pipeline whose output stopped at its last command, `head -N`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeadCut {
    /// The `N` of the `head`.
    pub limit: usize,
    /// The words of each command of the pipeline, the `head` included.
    pub commands: Vec<Vec<String>>,
    /// The banner the line printed right before this pipeline's output, if
    /// any: what tells the pipeline apart in a note.
    pub after: Option<String>,
    /// Whether the line printed nothing else: no banner and no other
    /// pipeline with output.
    pub alone: bool,
}

/// What a pipeline is to the output.
enum Part<'a> {
    /// It prints nothing to stdout.
    Silent,
    /// `echo` with plain words: the one line it prints.
    Banner(String),
    /// Anything else: lines of output, as many as it prints.
    Output(&'a [Vec<String>]),
}

/// The pipelines of `command` that `stdout` shows stopped at their own `head
/// -N`, in order (see the module). `stdout` is the command's standard output
/// alone, without its stderr.
#[must_use]
pub fn head_cuts(command: &str, stdout: &str) -> Vec<HeadCut> {
    read_cuts(command, stdout).unwrap_or_default()
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn read_cuts(command: &str, stdout: &str) -> Option<Vec<HeadCut>> {
    let line = ShellLine::parse(command);
    let mut parts = Vec::new();
    for pipeline in line.pipelines()? {
        parts.push(part_of(pipeline)?);
    }
    // The output's lines, the one empty line a trailing newline leaves at its
    // end taken off.
    let lines: Vec<&str> = stdout.trim_end_matches('\n').lines().collect();
    // The stretches between the banners, each with the banner that opens it
    // and the one that closes it (where it is in the output, and its text),
    // and the pipelines that print into it. Each banner is the first line
    // like it after the one before.
    let mut stretches: Vec<Stretch<'_>> = vec![Stretch::default()];
    let mut cursor = 0;
    for part in &parts {
        match part {
            Part::Silent => {}
            Part::Output(pipeline) => stretches.last_mut()?.pipelines.push(pipeline),
            Part::Banner(text) => {
                let at = cursor
                    + lines[cursor..]
                        .iter()
                        .position(|line| line.trim_end() == text.trim_end())?;
                cursor = at + 1;
                stretches.last_mut()?.close = Some((at, text));
                stretches.push(Stretch {
                    open: Some((at, text)),
                    ..Stretch::default()
                });
            }
        }
    }
    let outputs: usize = stretches.iter().map(|s| s.pipelines.len()).sum();
    let alone = outputs == 1 && stretches.len() == 1;
    let plain =
        |banner: Option<(usize, &str)>| banner.is_none_or(|(_, text)| !text.trim().is_empty());
    Some(
        stretches
            .iter()
            .filter_map(|stretch| {
                let [pipeline] = stretch.pipelines.as_slice() else {
                    return None;
                };
                if !plain(stretch.open) || !plain(stretch.close) {
                    return None;
                }
                let limit = head_limit(pipeline)?;
                let first = stretch.open.map_or(0, |(at, _)| at + 1);
                let end = stretch.close.map_or(lines.len(), |(at, _)| at);
                (end - first == limit).then(|| HeadCut {
                    limit,
                    commands: pipeline.to_vec(),
                    after: stretch.open.map(|(_, text)| text.to_string()),
                    alone,
                })
            })
            .collect(),
    )
}

/// The output between two banners (or an end of it).
#[derive(Default)]
struct Stretch<'a> {
    /// The banner before it: its line in the output and its text.
    open: Option<(usize, &'a str)>,
    /// The banner after it.
    close: Option<(usize, &'a str)>,
    /// The pipelines that print into it.
    pipelines: Vec<&'a [Vec<String>]>,
}

/// What `pipeline` is to the output, or `None` for one this does not read: a
/// compound command, or an `echo` whose printed line is not its words.
fn part_of(pipeline: &[Vec<String>]) -> Option<Part<'_>> {
    let program = |words: &Vec<String>| -> Option<String> {
        let first = words.first()?;
        Some(first.rsplit('/').next().unwrap_or(first).to_string())
    };
    for words in pipeline {
        if program(words).is_some_and(|name| COMPOUND.contains(&name.as_str())) {
            return None;
        }
    }
    if pipeline
        .iter()
        .all(|words| program(words).is_some_and(|name| SILENT.contains(&name.as_str())))
    {
        return Some(Part::Silent);
    }
    if let [words] = pipeline {
        if program(words).as_deref() == Some("echo") {
            return banner_of(&words[1..]).map(Part::Banner);
        }
    }
    Some(Part::Output(pipeline))
}

/// The line `echo args…` prints, or `None` when it is not the words joined: a
/// `-n` (no line end), an escape `-e` would turn, a variable or a
/// substitution.
fn banner_of(args: &[String]) -> Option<String> {
    let mut escapes = false;
    let mut rest = args;
    while let Some(flag) = rest.first() {
        match flag.as_str() {
            "-e" => escapes = true,
            "-E" => {}
            "-n" => return None,
            _ => break,
        }
        rest = &rest[1..];
    }
    if rest
        .iter()
        .any(|word| word.contains(['$', '`']) || (escapes && word.contains('\\')))
    {
        return None;
    }
    Some(rest.join(" "))
}

/// The `N` of a pipeline that ends with `head -N` (or `-n N`, `-nN`,
/// `--lines=N`, or none, which is 10) and reads no file of its own. `None`
/// for any other last command, a `head` that counts bytes (`-c`), and a lone
/// `head` (which reads a file or the terminal, not a pipe).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn head_limit(pipeline: &[Vec<String>]) -> Option<usize> {
    let [_, .., last] = pipeline else {
        return None;
    };
    let (program, args) = last.split_first()?;
    if program.rsplit('/').next() != Some("head") {
        return None;
    }
    let mut limit = 10;
    let mut at = 0;
    while at < args.len() {
        let arg = args[at].as_str();
        at += 1;
        let value = if arg == "-n" || arg == "--lines" {
            let next = args.get(at)?;
            at += 1;
            next.as_str()
        } else if let Some(value) = arg
            .strip_prefix("--lines=")
            .or_else(|| arg.strip_prefix("-n"))
        {
            value
        } else if arg.len() > 1
            && arg.starts_with('-')
            && arg[1..].bytes().all(|b| b.is_ascii_digit())
        {
            &arg[1..]
        } else {
            // A file, `-c`, or a flag this does not read.
            return None;
        };
        limit = value.parse().ok()?;
    }
    (limit > 0).then_some(limit)
}

#[cfg(test)]
mod tests;
