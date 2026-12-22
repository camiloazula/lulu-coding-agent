//! What a `bash` command line is made of, read the way a shell reads it: its
//! words with the quotes taken off, its simple commands, the files its
//! redirects and `tee`s send output to, and the files its `<` redirects read. A substring test cannot tell `echo
//! ">"` from `echo >`, or a heredoc's body from the commands around it; this
//! does, and the run loop's guards and the io capability's hint rest on it.
//!
//! It is a tokenizer, not a shell: it never expands a variable, a glob or a
//! command substitution. What it does not model it says so ([`ShellLine::unmodelled`]):
//! a command substitution (`$( )`, backticks), `$'…'` quoting, `$(( ))`
//! arithmetic and `(( ))`, a `<>` redirect, a redirect whose target is not a
//! word (`>(…)`), a function definition. A caller that must not call a write a
//! read treats such a line as unknown. A line it cannot read to the end (an
//! unclosed quote) is read as far as it goes.

use std::path::{Path, PathBuf};

mod token;
mod tokenizer;

use token::{
    is_assignment, is_descriptor, is_device, is_scratch, simple_commands, tee_files, Token,
    FILE_OUTPUT_OPS,
};
use tokenizer::{tokenize, tokenize_raw};

pub use token::is_share_or_device;

/// Where a line runs, which decides whether a file it writes is scratch: the
/// workspace roots (a file under one is never scratch, whatever folder the
/// workspace lives in) and the folder the shell is in now, which a relative
/// target is under. Either may be unknown.
#[derive(Debug, Clone, Copy)]
pub struct ShellScope<'a> {
    /// The workspace folders, as given. Empty where there are none.
    pub roots: &'a [PathBuf],
    /// The shell's working directory, when it is known. With none, a relative
    /// target is a real file, never scratch.
    pub cwd: Option<&'a Path>,
}

impl ShellScope<'static> {
    /// No workspace and no working directory known: nothing is taken for a
    /// file inside the workspace, and a relative target is a real file.
    pub const NONE: Self = Self {
        roots: &[],
        cwd: None,
    };
}

/// A `bash` line, taken apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShellLine {
    /// The line holds a construct this tokenizer does not model, so what it
    /// does is not known from its words.
    pub unmodelled: bool,
    /// The words of each simple command (the parts between `|`, `|&`, `||`,
    /// `&&`, `;`, `&`, a newline or a parenthesis), quotes taken off and
    /// without the targets of its redirects. A command with no words is left
    /// out.
    pub commands: Vec<Vec<String>>,
    /// The words of each of [`Self::commands`] as the line spells them: quotes
    /// and escapes kept (`'eval('`, `a\ b`), so a command can be run again
    /// from them. Parallel to `commands`, word for word.
    pub raw_commands: Vec<Vec<String>>,
    /// The line moves the shell (`cd`, `pushd`, `popd`), so a relative target
    /// is not under the directory the shell is in now.
    pub moves: bool,
    /// The line sends a command to the background with `&`, in a sequence or
    /// in a subshell. `&&`, `&>` and the `&` of `2>&1` are not it, and nor is
    /// an `&` in a quote, a comment or a heredoc.
    pub backgrounds: bool,
    /// The files the line sends output to: the targets of `>`, `>>`, `>|`,
    /// `&>`, `&>>` and `>&file`, and the files a `tee` names (a `<>` is
    /// read and write at once, and [`Self::unmodelled`]); devices
    /// (`/dev/null`, `/dev/stderr`, …) are not files and are left out.
    file_outputs: Vec<String>,
    /// The files the line reads its input from: the targets of `<`, `<&file`
    /// and `<>`, devices left out. A heredoc (`<<`) or a here-string (`<<<`)
    /// is the line's own text, no file.
    file_inputs: Vec<String>,
    /// For each of [`Self::commands`], whether a `|` or `|&` sends its output
    /// to the next one.
    pipes: Vec<bool>,
    /// The line has a parenthesis (a subshell or a group), so which commands
    /// make one pipeline is not read from the separators alone.
    grouped: bool,
    /// For each of [`Self::commands`], the separator that ends it (`|`, `&&`,
    /// `||`, `;`, `&`, …), or `""` for the last command of the line.
    ends: Vec<&'static str>,
    /// For each of [`Self::commands`], whether its own redirects send its
    /// stderr where the line's output does not reach it: a file or the null
    /// device (`2>/dev/null`, `&>/dev/null`, `>/dev/null 2>&1`). A `2>&1`
    /// that follows a stdout sent away is the same; one that follows nothing
    /// is not.
    stderr_away: Vec<bool>,
}

impl ShellLine {
    #[must_use]
    pub fn parse(command: &str) -> Self {
        let (tokens, mut unmodelled, raws, fds) = tokenize_raw(command);
        let mut file_outputs = Vec::new();
        let mut file_inputs = Vec::new();
        for (index, token) in tokens.iter().enumerate() {
            let Token::Op(op) = token else {
                continue;
            };
            if matches!(*op, "<" | "<&" | "<>") {
                match tokens.get(index + 1) {
                    Some(Token::Word(source)) if *op == "<&" && is_descriptor(source) => {}
                    Some(Token::Word(source)) if is_device(source) => {}
                    Some(Token::Word(source)) => file_inputs.push(source.clone()),
                    // `< <(cmd)` and a redirect with nothing after it.
                    _ => unmodelled = true,
                }
                continue;
            }
            if !(FILE_OUTPUT_OPS.contains(op) || *op == ">&") {
                continue;
            }
            match tokens.get(index + 1) {
                // `>&2` and `2>&1` copy a descriptor; `>&file` writes the file.
                Some(Token::Word(target)) if *op == ">&" && is_descriptor(target) => {}
                Some(Token::Word(target)) if is_device(target) => {}
                Some(Token::Word(target)) => file_outputs.push(target.clone()),
                // `> >(cmd)` and a redirect with nothing after it: unknown.
                _ => unmodelled = true,
            }
        }
        // A function definition: `name() { … }`.
        unmodelled |= tokens
            .windows(3)
            .any(|window| matches!(window, [Token::Word(_), Token::Op("("), Token::Op(")")]));
        let mut commands: Vec<Vec<String>> = Vec::new();
        let mut raw_commands: Vec<Vec<String>> = Vec::new();
        let mut pipes: Vec<bool> = Vec::new();
        let mut ends: Vec<&'static str> = Vec::new();
        let mut stderr_away: Vec<bool> = Vec::new();
        for simple in simple_commands(&tokens, &raws, &fds) {
            if !simple.words.is_empty() {
                commands.push(simple.words);
                raw_commands.push(simple.raw);
                pipes.push(matches!(simple.end, "|" | "|&"));
                ends.push(simple.end);
                stderr_away.push(simple.stderr_away);
            }
        }
        let grouped = tokens
            .iter()
            .any(|token| matches!(token, Token::Op("(" | ")")));
        for words in &commands {
            file_outputs.extend(tee_files(words));
        }
        let backgrounds = tokens.contains(&Token::Op("&"));
        let moves = commands.iter().any(|words| {
            matches!(
                words.first().map(String::as_str),
                Some("cd" | "pushd" | "popd")
            )
        });
        Self {
            unmodelled,
            commands,
            raw_commands,
            moves,
            backgrounds,
            file_outputs,
            file_inputs,
            pipes,
            grouped,
            ends,
            stderr_away,
        }
    }

    /// The separator that ends each pipeline of [`Self::pipelines`] (`&&`,
    /// `||`, `;`, `&`, a newline), `""` for the last; `None` as for
    /// [`Self::pipelines`].
    #[must_use]
    pub fn pipeline_ends(&self) -> Option<Vec<&'static str>> {
        let ranges = self.pipeline_ranges()?;
        Some(
            ranges
                .into_iter()
                .map(|range| self.ends[range.end - 1])
                .collect(),
        )
    }

    /// For each command of each of [`Self::pipelines`], whether its stderr is
    /// sent away by its own redirects (a file or the null device); `None` as for
    /// [`Self::pipelines`].
    #[must_use]
    pub fn pipeline_stderr_away(&self) -> Option<Vec<&[bool]>> {
        let ranges = self.pipeline_ranges()?;
        Some(
            ranges
                .into_iter()
                .map(|range| &self.stderr_away[range])
                .collect(),
        )
    }

    /// The line's pipelines in order, each the words of its commands: the
    /// commands a `|` or `|&` joins are one pipeline, and `;`, `&&`, `||`,
    /// `&` and a newline end one. `None` for a line whose pipelines are not
    /// known from its separators: one the tokenizer does not model
    /// ([`Self::unmodelled`]), or one with a subshell or a group.
    #[must_use]
    pub fn pipelines(&self) -> Option<Vec<&[Vec<String>]>> {
        let ranges = self.pipeline_ranges()?;
        Some(
            ranges
                .into_iter()
                .map(|range| &self.commands[range])
                .collect(),
        )
    }

    /// [`Self::pipelines`], each command as its words are spelled in the line
    /// ([`Self::raw_commands`]).
    #[must_use]
    pub fn raw_pipelines(&self) -> Option<Vec<&[Vec<String>]>> {
        let ranges = self.pipeline_ranges()?;
        Some(
            ranges
                .into_iter()
                .map(|range| &self.raw_commands[range])
                .collect(),
        )
    }

    /// Which commands make each pipeline, as ranges of [`Self::commands`];
    /// `None` as for [`Self::pipelines`].
    fn pipeline_ranges(&self) -> Option<Vec<std::ops::Range<usize>>> {
        if self.unmodelled || self.grouped {
            return None;
        }
        let mut found = Vec::new();
        let mut start = 0;
        for (at, pipes) in self.pipes.iter().enumerate() {
            if !pipes {
                found.push(start..at + 1);
                start = at + 1;
            }
        }
        if start < self.commands.len() {
            found.push(start..self.commands.len());
        }
        Some(found)
    }

    /// Each command as its program and its arguments, the `NAME=value`
    /// assignments before the program (`LANG=C sort`) left out. A command that
    /// is only assignments has no program and is left out.
    #[must_use]
    pub fn programs(&self) -> Vec<(&str, Vec<&str>)> {
        self.commands
            .iter()
            .filter_map(|words| {
                let mut words = words
                    .iter()
                    .map(String::as_str)
                    .skip_while(|word| is_assignment(word));
                words.next().map(|program| (program, words.collect()))
            })
            .collect()
    }

    /// The files the line sends output to, as it spells them: the targets of
    /// its redirects and the files its `tee`s name, devices left out.
    #[must_use]
    pub fn output_files(&self) -> &[String] {
        &self.file_outputs
    }

    /// The files the line reads input from, as it spells them: the targets of
    /// its `<`, `<&file` and `<>` redirects, devices left out.
    #[must_use]
    pub fn input_files(&self) -> &[String] {
        &self.file_inputs
    }

    /// The line sends output to a file that is not a device (scratch folders
    /// included): a redirect, or a `tee` that names one.
    #[must_use]
    pub fn redirects_to_file(&self) -> bool {
        !self.file_outputs.is_empty()
    }

    /// The line writes a file that is no device and not scratch
    /// ([`is_scratch`]): a redirect or a `tee` whose file is not under `/tmp`,
    /// `/var/tmp`, `/private/tmp`, `/private/var/tmp` or the process's temp
    /// folder, or is under a workspace root of `scope` (a workspace that lives
    /// in a scratch folder is still the workspace). A relative file is under
    /// the shell's folder when `scope` knows it and the line does not move the
    /// shell, and the workspace's otherwise.
    #[must_use]
    pub fn writes_file(&self, scope: ShellScope<'_>) -> bool {
        self.file_outputs
            .iter()
            .any(|file| !is_scratch(file, scope, self.moves))
    }
}

/// Whether the shell line `command` writes a file that is no device and not
/// scratch ([`ShellLine::writes_file`]).
#[must_use]
pub fn shell_line_writes_file(command: &str, scope: ShellScope<'_>) -> bool {
    ShellLine::parse(command).writes_file(scope)
}

/// Whether the shell line `command` redirects output to a file that is not a
/// device, scratch included ([`ShellLine::redirects_to_file`]).
#[must_use]
pub fn shell_line_redirects_to_file(command: &str) -> bool {
    ShellLine::parse(command).redirects_to_file()
}

/// The words of `command`, quotes taken off, in order, redirect targets
/// included and operators left out: `cat 'a b' > c` gives `cat`, `a b`, `c`.
/// A heredoc's body is not part of them.
#[must_use]
pub fn shell_line_words(command: &str) -> Vec<String> {
    tokenize(command)
        .0
        .into_iter()
        .filter_map(|token| match token {
            Token::Word(word) => Some(word),
            Token::Op(_) => None,
        })
        .collect()
}

/// The words of `command` when it is one simple command and nothing else: no
/// pipe, `&&`, `;`, `&`, redirect, heredoc, newline or parenthesis, and
/// nothing the tokenizer does not model. `None` for any other
/// line, an empty one included. Unlike [`ShellLine::commands`], a redirect
/// is not dropped but refuses the line, so `cat f 2>/dev/null` is not `cat f`.
#[must_use]
pub fn sole_plain_command(command: &str) -> Option<Vec<String>> {
    let (tokens, unmodelled) = tokenize(command);
    if unmodelled {
        return None;
    }
    let words: Vec<String> = tokens
        .into_iter()
        .map(|token| match token {
            Token::Word(word) => Some(word),
            Token::Op(_) => None,
        })
        .collect::<Option<_>>()?;
    (!words.is_empty()).then_some(words)
}

#[cfg(test)]
mod tests;
