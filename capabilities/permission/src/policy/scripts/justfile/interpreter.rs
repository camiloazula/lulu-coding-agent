//! Which program a `#!` or `[script]` recipe names, with the words after it,
//! and from which folders: its words, read as `env` reads its own command line
//! when the program is `env`. What a program other than `env` starts with
//! those words is `launch`'s. And how lulu reads a script in a program's
//! language.
//!
//! A word holding a value only known when it runs, a `{{…}}` or a `${NAME}`
//! of an `env -S` string, holds [`unknown_value`] of [`Shell::Cmd`], and the
//! value is taken as one word. It matters only where it decides the program:
//! in the program's file name, or where `env` could read it as one of its
//! options. A `-S` word of nothing but unquoted `${NAME}`s may be no word at
//! all, so it cannot be told anywhere `env` reads it.

use std::collections::VecDeque;

use milo_guards::shell::Shell;

use super::super::{program_key, unknown_value};

/// How many `env`s one interpreter is read through, and how many `-S` strings
/// they may split. Each split reads what the one before left, and each
/// `env -C` adds to the folder, so a line of nothing but either would take
/// quadratic time.
const MAX_DEPTH: usize = 8;

/// `env`'s long options (GNU), each with what it takes. Any prefix that
/// starts only one of them names it.
const LONG_OPTIONS: [(&str, Takes); 13] = [
    ("argv0", Takes::Other),
    ("block-signal", Takes::Nothing),
    ("chdir", Takes::Folder),
    ("debug", Takes::Nothing),
    ("default-signal", Takes::Nothing),
    ("help", Takes::Exit),
    ("ignore-environment", Takes::Nothing),
    ("ignore-signal", Takes::Nothing),
    ("list-signal-handling", Takes::Nothing),
    ("null", Takes::Nothing),
    ("split-string", Takes::Words),
    ("unset", Takes::Other),
    ("version", Takes::Exit),
];

/// What one of `env`'s options takes.
#[derive(Clone, Copy)]
enum Takes {
    /// No value in a word of its own.
    Nothing,
    /// None, and `env` prints and runs nothing.
    Exit,
    /// The folder the program starts in.
    Folder,
    /// A string split into more of `env`'s own words.
    Words,
    /// A value that does not change which program runs, or where.
    Other,
}

/// What the string of `env -S` is.
#[derive(Clone, Copy)]
enum SplitString {
    /// The option's value alone: the words are each an argument.
    Value,
    /// Its value and all that follows: a `#!` line, which Linux passes to
    /// `env` as one argument.
    RestOfLine,
}

/// An interpreter lulu cannot tell: a value only known when it runs, or
/// something `env` is given that lulu does not read.
struct Untold;

/// The program that runs a script.
pub(super) enum Interpreter {
    /// `program` and the `words` after it, started after moving into each of
    /// `folders` in turn.
    Program {
        program: String,
        /// `None` is a word that may be no word at all.
        words: Vec<Option<String>>,
        folders: Vec<String>,
    },
    /// No program is named, so nothing runs.
    Nothing,
    /// Which program cannot be told.
    Untold,
}

/// How lulu reads a script for a program.
pub(super) enum Reading {
    /// As lines of this shell.
    Shell(Shell),
    /// As inline code, which `program` takes after `flag`.
    Inline { program: String, flag: &'static str },
}

/// The interpreter of the `#!` line `line`, its `{{…}}` already filled in.
pub(super) fn from_shebang(line: &str) -> Interpreter {
    let words = line.strip_prefix("#!").unwrap_or_default();
    // Only a space or a tab ends a word of the line: any other space, such as
    // a no-break one, is part of it.
    resolve(
        words
            .split([' ', '\t'])
            .filter(|word| !word.is_empty())
            .map(|word| Some(word.to_string()))
            .collect(),
        SplitString::RestOfLine,
    )
}

/// The interpreter of a command and its arguments, as `[script(…)]` and
/// `set script-interpreter` give them.
pub(super) fn from_words(words: Vec<String>) -> Interpreter {
    resolve(words.into_iter().map(Some).collect(), SplitString::Value)
}

/// The program `words` run, looking through every `env` in front of it.
fn resolve(words: VecDeque<Option<String>>, split_string: SplitString) -> Interpreter {
    let mut env = Env {
        words,
        split_string,
        envs: 0,
        splits: 0,
        folders: Vec::new(),
    };
    let Some(Some(mut program)) = env.words.pop_front() else {
        return Interpreter::Nothing;
    };
    loop {
        let name = program.rsplit(['/', '\\']).next().unwrap_or(&program);
        if name.contains(unknown_value(Shell::Cmd)) {
            return Interpreter::Untold;
        }
        if program_key(&program) != "env" {
            return Interpreter::Program {
                program,
                words: env.words.into(),
                folders: env.folders,
            };
        }
        program = match env.program() {
            Ok(Some(next)) => next,
            Ok(None) => return Interpreter::Nothing,
            Err(Untold) => return Interpreter::Untold,
        };
    }
}

/// The words after an `env`, as they are read.
struct Env {
    /// The words left. `None` is a word of nothing but unquoted `${NAME}`s,
    /// which leaves no word at all when they are unset.
    words: VecDeque<Option<String>>,
    split_string: SplitString,
    /// How many `env`s were read.
    envs: usize,
    /// How many `-S` strings were split.
    splits: usize,
    /// The folder each `env` so far moves into.
    folders: Vec<String>,
}

impl Env {
    /// Reads one `env`'s options and assignments, and gives the program after
    /// them: `None` when it names none.
    fn program(&mut self) -> Result<Option<String>, Untold> {
        self.envs += 1;
        if self.envs > MAX_DEPTH {
            return Err(Untold);
        }
        let mut options = true;
        let mut folder = None;
        let program = loop {
            let Some(word) = self.words.pop_front() else {
                break None;
            };
            // Whether it is there at all decides what `env` reads next.
            let word = word.ok_or(Untold)?;
            match word.as_str() {
                "--" if options => options = false,
                // A `-` alone is `-i`.
                "-" => options = false,
                option if options && option.starts_with('-') => {
                    let (takes, joined) = read_option(option)?;
                    if matches!(takes, Takes::Nothing) {
                        continue;
                    }
                    if matches!(takes, Takes::Exit) {
                        return Ok(None);
                    }
                    let value = match joined {
                        Some(joined) => joined.to_string(),
                        None => match self.words.pop_front() {
                            Some(next) => next.ok_or(Untold)?,
                            // An option with its value missing is one `env`
                            // refuses.
                            None => return Ok(None),
                        },
                    };
                    match takes {
                        Takes::Folder => folder = Some(value),
                        Takes::Words => self.split(value)?,
                        _ => {}
                    }
                }
                assignment if assignment.contains('=') => options = false,
                _ => break Some(word),
            }
        };
        self.folders.extend(folder);
        Ok(program)
    }

    /// Puts the words of the `-S` string `value` in front of what is left.
    fn split(&mut self, mut value: String) -> Result<(), Untold> {
        self.splits += 1;
        if self.splits > MAX_DEPTH {
            return Err(Untold);
        }
        if matches!(self.split_string, SplitString::RestOfLine) {
            // No `env` has split the line yet, so every word of it is there.
            for word in self.words.drain(..).flatten() {
                value.push(' ');
                value.push_str(&word);
            }
            self.split_string = SplitString::Value;
        }
        for word in split_words(&value)?.into_iter().rev() {
            self.words.push_front(word);
        }
        Ok(())
    }
}

/// What the option word `word` takes, and the value joined to it: `-u`,
/// `-uNAME`, a bundle (`-iC`), `--chdir=DIR` or a prefix of a long name.
fn read_option(word: &str) -> Result<(Takes, Option<&str>), Untold> {
    if let Some(long) = word.strip_prefix("--") {
        let (name, joined) = long
            .split_once('=')
            .map_or((long, None), |(name, value)| (name, Some(value)));
        let mut starting = LONG_OPTIONS
            .iter()
            .filter(|(full, _)| full.starts_with(name));
        let &(_, takes) = LONG_OPTIONS
            .iter()
            .find(|(full, _)| *full == name)
            .or_else(|| starting.next().filter(|_| starting.next().is_none()))
            .ok_or(Untold)?;
        return Ok((takes, joined));
    }
    for (at, ch) in word.char_indices().skip(1) {
        let takes = match ch {
            'i' | '0' | 'v' => continue,
            'C' => Takes::Folder,
            'S' => Takes::Words,
            // `-P`, and FreeBSD's `-L` and `-U`, have no long name.
            'a' | 'u' | 'P' | 'L' | 'U' => Takes::Other,
            _ => return Err(Untold),
        };
        let joined = &word[at + ch.len_utf8()..];
        if joined.is_empty() {
            return Ok((takes, None));
        }
        // A value that is empty when it runs leaves the option to take the
        // next word.
        let marker = unknown_value(Shell::Cmd);
        if joined.split(marker).all(str::is_empty) {
            return Err(Untold);
        }
        return Ok((takes, Some(joined)));
    }
    Ok((Takes::Nothing, None))
}

/// The words `env -S` splits `text` into: ASCII blanks separate them, `'…'`
/// and `"…"` quote, a `#` that starts a word ends the string, and a `${NAME}`
/// outside single quotes is a value only known when it runs. A `None` word is
/// nothing but such values, unquoted. Any other `$`, a `\` escape or a quote
/// left open is not read.
fn split_words(text: &str) -> Result<Vec<Option<String>>, Untold> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    // Whether the word holds anything besides unquoted `${NAME}`s.
    let mut stays = false;
    let mut quoted: Option<char> = None;
    let mut rest = text;
    while let Some(ch) = rest.chars().next() {
        rest = &rest[ch.len_utf8()..];
        match (quoted, ch) {
            (_, '\\') => return Err(Untold),
            (None | Some('"'), '$') => {
                rest = after_variable(rest).ok_or(Untold)?;
                word.get_or_insert_with(String::new)
                    .push_str(unknown_value(Shell::Cmd));
            }
            (Some(open), ch) if ch == open => quoted = None,
            (None, '\'' | '"') => {
                quoted = Some(ch);
                word.get_or_insert_with(String::new);
                stays = true;
            }
            (None, '#') if !stays => {
                // After a variable it starts a comment only if that is unset.
                if word.is_some() {
                    return Err(Untold);
                }
                break;
            }
            (None, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r') => {
                words.extend(word.take().map(|word| stays.then_some(word)));
                stays = false;
            }
            _ => {
                word.get_or_insert_with(String::new).push(ch);
                stays = true;
            }
        }
    }
    if quoted.is_some() {
        return Err(Untold);
    }
    words.extend(word.map(|word| stays.then_some(word)));
    Ok(words)
}

/// What follows the `{NAME}` that `text` starts with: a variable as `env`
/// spells one after its `$`.
fn after_variable(text: &str) -> Option<&str> {
    let (name, after) = text.strip_prefix('{')?.split_once('}')?;
    let named = name.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '_')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '_');
    named.then_some(after)
}

/// How lulu reads a script for `program`: as a shell's, or as a language the
/// shell guard reads as inline code. `None` for a language of its own, whose
/// script is trusted.
pub(super) fn reading(program: &str) -> Option<Reading> {
    if let Some(shell) = Shell::for_program(program) {
        return Some(Reading::Shell(shell));
    }
    let key = program_key(program);
    let flag = if is_python(&key) {
        "-c"
    } else if matches!(key.as_str(), "node" | "nodejs" | "bun" | "perl") || is_ruby(&key) {
        "-e"
    } else if key == "deno" {
        "eval"
    } else {
        return None;
    };
    Some(Reading::Inline { program: key, flag })
}

/// Whether `key` names a Python: `python` and whatever follows it, the
/// Windows launchers `py` and `pyw`, and `PyPy`, `GraalPy` and `MicroPython`,
/// each bare or with a version.
fn is_python(key: &str) -> bool {
    key.starts_with("python")
        || matches!(key, "py" | "pyw" | "pypy-c")
        || ["pypy", "graalpy", "micropython"]
            .iter()
            .any(|name| versioned(key, name))
}

/// Whether `key` names a Ruby the shell guard reads as one: `ruby` and
/// `ruby3.3` or `ruby-3.3`, `rubyw`, `rvm-auto-ruby`, and `jruby` and
/// `truffleruby`, each bare or with a version (`jruby9.4`, `jruby-9.4`).
fn is_ruby(key: &str) -> bool {
    matches!(key, "rubyw" | "rvm-auto-ruby")
        || ["ruby", "jruby", "truffleruby"]
            .iter()
            .any(|name| versioned(key, name) || versioned(key, &format!("{name}-")))
}

/// Whether `key` is `name`, or `name` and a version (`ruby3.3`, `ruby-3.3`).
fn versioned(key: &str, name: &str) -> bool {
    key.strip_prefix(name).is_some_and(|version| {
        version.is_empty()
            || (version.starts_with(|ch: char| ch.is_ascii_digit())
                && version.chars().all(|ch| ch.is_ascii_digit() || ch == '.'))
    })
}
