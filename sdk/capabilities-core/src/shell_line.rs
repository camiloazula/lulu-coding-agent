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

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    /// A word, quotes and escapes taken off.
    Word(String),
    /// An operator: a separator (`|`, `&&`, `;`, a newline, a parenthesis) or
    /// a redirect (`>`, `>>`, `<<`, `&>`, …), exactly as written.
    Op(&'static str),
}

/// The redirect operators that open a file for output, whose next word is
/// the file.
const FILE_OUTPUT_OPS: [&str; 5] = [">", ">>", ">|", "&>", "&>>"];

/// Folders a command may write to without touching the workspace.
const SCRATCH_FOLDERS: [&str; 4] = ["/tmp", "/var/tmp", "/private/tmp", "/private/var/tmp"];

/// A descriptor number, `-` (close it) or a number and `-` (`2>&1-` moves
/// descriptor 1 to 2): what `>&` and `<&` take besides a file.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_descriptor(word: &str) -> bool {
    let number = word.strip_suffix('-').unwrap_or(word);
    word == "-" || (!number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()))
}

/// A device, which is no file to write: the null device, the standard
/// streams, the terminal, the sources of bytes and `/dev/fd/N`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_device(target: &str) -> bool {
    matches!(
        target,
        "/dev/null"
            | "/dev/stdout"
            | "/dev/stderr"
            | "/dev/stdin"
            | "/dev/tty"
            | "/dev/zero"
            | "/dev/random"
            | "/dev/urandom"
    ) || target
        .strip_prefix("/dev/fd/")
        .is_some_and(|fd| !fd.is_empty() && fd.bytes().all(|b| b.is_ascii_digit()))
}

/// The ways a path is spelled: as given, and as the file system names it
/// (the canonical spelling of its deepest existing folder, with the rest
/// after it), since `/tmp` is `/private/tmp` and `/var/folders/…` is
/// `/private/var/folders/…` on macOS.
fn spellings(path: &Path) -> Vec<PathBuf> {
    let mut found = vec![path.to_path_buf()];
    let mut rest = PathBuf::new();
    let mut at = path;
    loop {
        if let Ok(real) = at.canonicalize() {
            let mut spelled = real;
            spelled.push(&rest);
            if spelled != path {
                found.push(spelled);
            }
            break;
        }
        let (Some(parent), Some(name)) = (at.parent(), at.file_name()) else {
            break;
        };
        rest = Path::new(name).join(&rest);
        at = parent;
    }
    found
}

/// Whether `path` is below `base` in any spelling of either; `base` itself
/// is below it only with `or_is`.
fn below(path: &[PathBuf], base: &Path, or_is: bool) -> bool {
    spellings(base).iter().any(|base| {
        path.iter()
            .any(|spelled| spelled.starts_with(base) && (or_is || spelled != base))
    })
}

/// Whether `target`, a path as a line wrote it, is scratch: below a scratch
/// folder ([`SCRATCH_FOLDERS`], the process's temp folder; any spelling of
/// either) and below no workspace root of `scope` (any spelling). An absolute
/// path with no `..` only: a relative one is joined to the shell's folder when
/// `scope` knows it and the line does not move the shell (`moves`), and is a
/// real file otherwise; a path with `..` in it may lead anywhere, so it is a
/// real file; so is one with a variable in it, which is relative.
fn is_scratch(target: &str, scope: ShellScope<'_>, moves: bool) -> bool {
    let path = Path::new(target);
    let path = if path.is_absolute() {
        path.to_path_buf()
    } else {
        match scope.cwd {
            Some(cwd) if !moves => cwd.join(path),
            _ => return false,
        }
    };
    if path.components().any(|part| part.as_os_str() == "..") {
        return false;
    }
    let spelled = spellings(&path);
    if scope.roots.iter().any(|root| below(&spelled, root, true)) {
        return false;
    }
    let temp = std::env::temp_dir();
    // A temp folder that is the root or a top-level folder would make
    // nearly everything scratch.
    let temp_is_specific = temp.components().count() > 2;
    SCRATCH_FOLDERS
        .iter()
        .map(Path::new)
        .any(|folder| below(&spelled, folder, false))
        || (temp_is_specific && below(&spelled, &temp, false))
}

/// Words a command can start with that run the command after them: the
/// program of `sudo tee out` is `tee`.
const WRAPPERS: [&str; 8] = [
    "sudo", "doas", "env", "command", "exec", "nohup", "time", "nice",
];

/// `NAME=value`, which a shell runs the command with and is not the program.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// The files a `tee` command names (none for another command): its
/// arguments that are not options, devices left out.
fn tee_files(words: &[String]) -> Vec<String> {
    let mut rest = words.iter().skip_while(|word| {
        is_assignment(word) || WRAPPERS.contains(&word.as_str()) || word.starts_with('-')
    });
    let program = rest
        .next()
        .map(|word| word.rsplit('/').next().unwrap_or(word));
    if program != Some("tee") {
        return Vec::new();
    }
    rest.filter(|word| !word.starts_with('-') && !is_device(word))
        .cloned()
        .collect()
}

/// One simple command of a line: its words (the targets of its redirects
/// left out), their spelling, the separator that ends it and whether its
/// redirects send its stderr away.
struct Simple {
    words: Vec<String>,
    raw: Vec<String>,
    end: &'static str,
    stderr_away: bool,
}

/// A redirect of a command: the descriptor written in front of it, the
/// operator and its target.
type Redirect = (Option<String>, &'static str, Option<String>);

/// The words of each simple command, split at the separators, and the
/// separator that ends it. The word after a redirect operator is its target,
/// not an argument, and is left out. `fds` has the descriptor written in
/// front of the redirect operator at a token's index (`2>`).
fn simple_commands(tokens: &[Token], raws: &[String], fds: &[(usize, String)]) -> Vec<Simple> {
    let mut commands: Vec<Simple> = Vec::new();
    let mut current = Simple {
        words: Vec::new(),
        raw: Vec::new(),
        end: "",
        stderr_away: false,
    };
    let mut redirects: Vec<Redirect> = Vec::new();
    let mut pending: Option<Redirect> = None;
    // Which word of the line a word token is: `raws` has one entry for each.
    let mut word_at = 0;
    for (at, token) in tokens.iter().enumerate() {
        match token {
            Token::Word(word) => {
                if let Some(mut redirect) = pending.take() {
                    redirect.2 = Some(word.clone());
                    redirects.push(redirect);
                } else {
                    current.words.push(word.clone());
                    current
                        .raw
                        .push(raws.get(word_at).cloned().unwrap_or_else(|| word.clone()));
                }
                word_at += 1;
            }
            Token::Op(op) if is_redirect(op) => {
                if let Some(open) = pending.take() {
                    redirects.push(open);
                }
                let fd = fds
                    .iter()
                    .find(|(index, _)| *index == at)
                    .map(|(_, fd)| fd.clone());
                pending = Some((fd, op, None));
            }
            Token::Op(op) => {
                if let Some(open) = pending.take() {
                    redirects.push(open);
                }
                current.end = op;
                // `|&` sends stderr into the pipe, after the command's own
                // redirects.
                current.stderr_away = *op != "|&" && stderr_goes_away(&redirects);
                redirects.clear();
                commands.push(std::mem::replace(
                    &mut current,
                    Simple {
                        words: Vec::new(),
                        raw: Vec::new(),
                        end: "",
                        stderr_away: false,
                    },
                ));
            }
        }
    }
    if let Some(open) = pending.take() {
        redirects.push(open);
    }
    current.stderr_away = stderr_goes_away(&redirects);
    commands.push(current);
    commands
}

/// Whether `redirects`, read in order as the shell does, leave the command's
/// stderr in a file or the null device: `2>file`, `&>file`, `2>&-`, or `2>&1`
/// after a stdout that went to one. `/dev/stdout` and `/dev/stderr` are the
/// descriptors by another name (`2>/dev/stdout` is `2>&1`). A `|&` after the
/// command is read by the caller: it sends stderr after these redirects.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn stderr_goes_away(redirects: &[Redirect]) -> bool {
    let (mut out, mut err) = (false, false);
    for (fd, op, target) in redirects {
        let (mut op, mut target) = (*op, target.as_deref());
        if matches!(op, ">" | ">>" | ">|") {
            match target {
                Some("/dev/stdout") => (op, target) = (">&", Some("1")),
                Some("/dev/stderr") => (op, target) = (">&", Some("2")),
                _ => {}
            }
        }
        let to_file = target.is_some_and(|t| !is_descriptor(t));
        match (fd.as_deref(), op, target) {
            (None | Some("1"), ">" | ">>" | ">|", _) => out = to_file,
            (Some("2"), ">" | ">>" | ">|", _) => err = to_file,
            (_, "&>" | "&>>", _) => (out, err) = (true, true),
            (Some("2"), ">&", Some("1")) => err = out,
            (Some("2"), ">&", Some("-")) => err = true,
            (Some("2"), ">&", _) => err = to_file,
            (None | Some("1"), ">&", Some("2")) => out = err,
            // `>&file` writes both; `>&-` and `>&1` leave stderr as it was.
            (None | Some("1"), ">&", _) if to_file => (out, err) = (true, true),
            _ => {}
        }
    }
    err
}

fn is_redirect(op: &str) -> bool {
    op.contains(['<', '>'])
}

/// A heredoc waiting for its body, which starts after the line's newline.
struct Heredoc {
    delimiter: String,
    /// `<<-`: leading tabs of the body's lines (and the delimiter's) are
    /// not part of them.
    strip_tabs: bool,
}

/// Whether the next token would start a command: nothing before it, or a
/// separator (not a redirect, whose next word is a file).
fn at_command_start(tokens: &[Token]) -> bool {
    match tokens.last() {
        None => true,
        Some(Token::Op(op)) => !is_redirect(op),
        Some(Token::Word(_)) => false,
    }
}

/// Words after which a command starts: `if [[ a > b ]]` and `while [[ … ]]`
/// open a test as `[[ … ]]` at the start of a line does.
const COMMAND_KEYWORDS: [&str; 9] = [
    "if", "while", "until", "do", "then", "else", "elif", "!", "{",
];

/// Whether the next word, a `[[`, opens a test: where a command would start,
/// or after the keywords that are followed by one (`if`, `while`, `until`,
/// `do`, `then`, `else`, `elif`, `!`, `{`), each itself where a command would
/// start. `echo if [[` is an argument, not a test.
fn at_test_start(tokens: &[Token]) -> bool {
    let mut end = tokens.len();
    loop {
        if at_command_start(&tokens[..end]) {
            return true;
        }
        match end.checked_sub(1).map(|last| &tokens[last]) {
            Some(Token::Word(word)) if COMMAND_KEYWORDS.contains(&word.as_str()) => end -= 1,
            _ => return false,
        }
    }
}

/// From `chars[from]`, a `(`, the index just past its matching `)`: what
/// `$(( … ))` and `(( … ))` cover, with a `<<` inside it no heredoc.
fn skip_parenthesised(chars: &[char], from: usize) -> usize {
    let mut depth = 0_usize;
    let mut at = from;
    while at < chars.len() {
        match chars[at] {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return at + 1;
                }
            }
            _ => {}
        }
        at += 1;
    }
    chars.len()
}

/// The tokens of `command`, and whether it holds a construct not modelled.
fn tokenize(command: &str) -> (Vec<Token>, bool) {
    let (tokens, unmodelled, _, _) = tokenize_raw(command);
    (tokens, unmodelled)
}

/// What [`tokenize_raw`] reads: the tokens, whether a construct is not
/// modelled, each word's spelling and the descriptor written in front of a
/// redirect (by its token's index).
type Tokenized = (Vec<Token>, bool, Vec<String>, Vec<(usize, String)>);

/// [`tokenize`], and the spelling of each word token as the line has it, quotes
/// and escapes kept: one entry for each [`Token::Word`], in order.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn tokenize_raw(command: &str) -> Tokenized {
    let chars: Vec<char> = command.chars().collect();
    let mut tokens: Vec<Token> = Vec::new();
    let mut raws: Vec<String> = Vec::new();
    // The descriptor written in front of a redirect, by the index of its token.
    let mut fds: Vec<(usize, String)> = Vec::new();
    let mut word = String::new();
    // Where the word being read starts in `chars`.
    let mut word_start = 0;
    let mut unmodelled = false;
    // Whether a word is being read (it may be empty: `''`).
    let mut in_word = false;
    // Every character of the word was bare (not quoted, not escaped): only
    // such a word of digits is a file descriptor in front of a redirect.
    let mut bare = true;
    // Inside `[[ … ]]`, where `<` and `>` compare.
    let mut in_test = false;
    // The next word is a heredoc's delimiter.
    let mut expect_delimiter: Option<bool> = None;
    let mut heredocs: Vec<Heredoc> = Vec::new();
    let mut i = 0;

    // Ends the word being read.
    macro_rules! flush {
        () => {
            if in_word {
                let text = std::mem::take(&mut word);
                if let Some(strip_tabs) = expect_delimiter.take() {
                    heredocs.push(Heredoc {
                        delimiter: text.clone(),
                        strip_tabs,
                    });
                }
                if text == "[[" && at_test_start(&tokens) {
                    in_test = true;
                } else if text == "]]" {
                    in_test = false;
                }
                raws.push(chars[word_start..i.min(chars.len())].iter().collect());
                tokens.push(Token::Word(text));
                in_word = false;
                bare = true;
            }
        };
    }

    while i < chars.len() {
        let c = chars[i];
        let (was_in_word, here) = (in_word, i);
        match c {
            '\\' => match chars.get(i + 1) {
                // A backslash before a newline joins the lines.
                Some('\n') => i += 2,
                Some(&next) => {
                    word.push(next);
                    in_word = true;
                    bare = false;
                    i += 2;
                }
                None => i += 1,
            },
            '\'' => {
                in_word = true;
                bare = false;
                i += 1;
                while i < chars.len() && chars[i] != '\'' {
                    word.push(chars[i]);
                    i += 1;
                }
                i += 1;
            }
            '"' => {
                in_word = true;
                bare = false;
                i += 1;
                while i < chars.len() && chars[i] != '"' {
                    // A substitution inside double quotes runs a command.
                    if chars[i] == '`' || (chars[i] == '$' && chars.get(i + 1) == Some(&'(')) {
                        unmodelled = true;
                    }
                    let escaped = chars[i] == '\\'
                        && chars
                            .get(i + 1)
                            .is_some_and(|next| matches!(next, '"' | '\\' | '$' | '`'));
                    if escaped {
                        i += 1;
                    }
                    word.push(chars[i]);
                    i += 1;
                }
                i += 1;
            }
            '`' => {
                unmodelled = true;
                word.push('`');
                in_word = true;
                i += 1;
            }
            '$' => match (chars.get(i + 1), chars.get(i + 2)) {
                // `$(( … ))`: arithmetic, whose `<<` is a shift.
                (Some('('), Some('(')) => {
                    unmodelled = true;
                    let end = skip_parenthesised(&chars, i + 1);
                    word.extend(&chars[i..end]);
                    in_word = true;
                    bare = false;
                    i = end;
                }
                (Some('('), _) => {
                    unmodelled = true;
                    word.push('$');
                    in_word = true;
                    i += 1;
                }
                // `$'…'`: a backslash escapes the character after it, a
                // quote included.
                (Some('\''), _) => {
                    unmodelled = true;
                    in_word = true;
                    bare = false;
                    i += 2;
                    while i < chars.len() && chars[i] != '\'' {
                        if chars[i] == '\\' && i + 1 < chars.len() {
                            i += 1;
                        }
                        word.push(chars[i]);
                        i += 1;
                    }
                    i += 1;
                }
                _ => {
                    word.push('$');
                    in_word = true;
                    i += 1;
                }
            },
            '#' if !in_word => {
                while i < chars.len() && chars[i] != '\n' {
                    i += 1;
                }
            }
            '\n' => {
                flush!();
                tokens.push(Token::Op("\n"));
                i += 1;
                for heredoc in heredocs.drain(..) {
                    i = skip_heredoc_body(&chars, i, &heredoc);
                }
            }
            c if c.is_whitespace() => {
                flush!();
                i += 1;
            }
            '(' if !in_word && chars.get(i + 1) == Some(&'(') && at_command_start(&tokens) => {
                // `(( … ))`: an arithmetic command.
                unmodelled = true;
                let end = skip_parenthesised(&chars, i);
                raws.push(chars[i..end].iter().collect());
                tokens.push(Token::Word(chars[i..end].iter().collect()));
                i = end;
            }
            ';' | '(' | ')' => {
                flush!();
                tokens.push(Token::Op(match c {
                    ';' => ";",
                    '(' => "(",
                    _ => ")",
                }));
                i += 1;
            }
            '|' => {
                flush!();
                let (op, len) = match chars.get(i + 1) {
                    Some('|') => ("||", 2),
                    Some('&') => ("|&", 2),
                    _ => ("|", 1),
                };
                tokens.push(Token::Op(op));
                i += len;
            }
            '&' => {
                flush!();
                let (op, len) = match (chars.get(i + 1), chars.get(i + 2)) {
                    (Some('&'), _) => ("&&", 2),
                    (Some('>'), Some('>')) => ("&>>", 3),
                    (Some('>'), _) => ("&>", 2),
                    _ => ("&", 1),
                };
                tokens.push(Token::Op(op));
                i += len;
            }
            // Inside `[[ … ]]` a `<` or `>` compares.
            '<' | '>' if in_test => {
                word.push(c);
                in_word = true;
                i += 1;
            }
            '<' | '>' => {
                // A descriptor in front (`2>`) belongs to the redirect.
                let mut fd = None;
                if in_word && bare && word.bytes().all(|b| b.is_ascii_digit()) {
                    fd = Some(std::mem::take(&mut word));
                    in_word = false;
                }
                flush!();
                let (op, len) = redirect_at(&chars, i);
                if op == "<<" || op == "<<-" {
                    expect_delimiter = Some(op == "<<-");
                }
                // Read and write at once: not modelled.
                if op == "<>" {
                    unmodelled = true;
                }
                if let Some(fd) = fd.filter(|fd| !fd.is_empty()) {
                    fds.push((tokens.len(), fd));
                }
                tokens.push(Token::Op(op));
                i += len;
            }
            c => {
                word.push(c);
                in_word = true;
                i += 1;
            }
        }
        if in_word && !was_in_word {
            word_start = here;
        }
    }
    if in_word {
        raws.push(chars[word_start..].iter().collect());
        tokens.push(Token::Word(word));
    }
    (tokens, unmodelled, raws, fds)
}

/// The redirect operator that starts at `chars[at]` (a `<` or a `>`) and its
/// length in characters.
fn redirect_at(chars: &[char], at: usize) -> (&'static str, usize) {
    let next = chars.get(at + 1).copied();
    if chars[at] == '>' {
        match next {
            Some('>') => (">>", 2),
            Some('|') => (">|", 2),
            Some('&') => (">&", 2),
            _ => (">", 1),
        }
    } else {
        match (next, chars.get(at + 2).copied()) {
            (Some('<'), Some('<')) => ("<<<", 3),
            (Some('<'), Some('-')) => ("<<-", 3),
            (Some('<'), _) => ("<<", 2),
            (Some('&'), _) => ("<&", 2),
            (Some('>'), _) => ("<>", 2),
            _ => ("<", 1),
        }
    }
}

/// Where a heredoc's body ends, given that it starts at `from`: just after the
/// line that is its delimiter, or the end of the text when none is.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn skip_heredoc_body(chars: &[char], from: usize, heredoc: &Heredoc) -> usize {
    let mut at = from;
    while at < chars.len() {
        let end = chars[at..]
            .iter()
            .position(|c| *c == '\n')
            .map_or(chars.len(), |len| at + len);
        let line: String = chars[at..end].iter().collect();
        let line = if heredoc.strip_tabs {
            line.trim_start_matches('\t')
        } else {
            line.as_str()
        };
        // The newline that ends the delimiter's line is left for the tokenizer.
        if line == heredoc.delimiter {
            return end;
        }
        at = end + 1;
    }
    chars.len()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::{
        shell_line_redirects_to_file, shell_line_words, sole_plain_command, ShellLine, ShellScope,
    };

    /// [`super::shell_line_writes_file`] with no workspace known.
    fn shell_line_writes_file(line: &str) -> bool {
        super::shell_line_writes_file(line, ShellScope::NONE)
    }

    /// The raw words keep the quotes and escapes of the line, one for each
    /// word of `commands`, so a stage can be run again from them.
    #[test]
    fn raw_words_keep_the_spelling_of_the_line() {
        let line = ShellLine::parse(
            "grep -E 'eval(' -rn \"a b\" c\\ d 2>/dev/null | head -3\necho \"x\" > out.txt",
        );
        assert_eq!(
            line.commands[0],
            ["grep", "-E", "eval(", "-rn", "a b", "c d"]
        );
        assert_eq!(
            line.raw_commands[0],
            ["grep", "-E", "'eval('", "-rn", "\"a b\"", "c\\ d"]
        );
        assert_eq!(line.raw_commands[1], ["head", "-3"]);
        assert_eq!(line.raw_commands[2], ["echo", "\"x\""]);
        assert_eq!(line.commands.len(), line.raw_commands.len());
        for (words, raw) in line.commands.iter().zip(&line.raw_commands) {
            assert_eq!(words.len(), raw.len());
        }
        // A heredoc's delimiter and a redirect's target are words of the
        // tokens too: the ones after them stay in step.
        let line = ShellLine::parse("cat <<'EOF' > f.txt\nbody\nEOF\ngrep -F 'a(' .");
        assert_eq!(
            line.raw_commands.last().unwrap(),
            &["grep", "-F", "'a('", "."]
        );
        // An unclosed quote is read as far as it goes, and a `$(( ))` word
        // is whole.
        let line = ShellLine::parse("echo $((1 + 2)) 'open");
        assert_eq!(line.raw_commands[0], ["echo", "$((1 + 2))", "'open"]);
        // The raw pipelines are the pipelines of the raw words.
        let line = ShellLine::parse("grep 'a b' . | head; ls");
        let raw = line.raw_pipelines().expect("pipelines");
        assert_eq!(raw.len(), 2);
        assert_eq!(raw[0][0], ["grep", "'a b'", "."]);
        assert_eq!(raw[1][0], ["ls"]);
        assert!(ShellLine::parse("echo $(date)").raw_pipelines().is_none());
    }

    /// The commands a pipe joins are one pipeline; any other separator ends
    /// it, and a line with a group or a substitution has none to tell.
    #[test]
    fn pipelines_are_the_commands_a_pipe_joins() {
        let programs = |line: &str| {
            ShellLine::parse(line).pipelines().map(|pipelines| {
                pipelines
                    .iter()
                    .map(|pipeline| {
                        pipeline
                            .iter()
                            .map(|words| words[0].clone())
                            .collect::<Vec<_>>()
                            .join("|")
                    })
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(
            programs("cd x\necho '=== a ==='\ngrep -rn a . 2>/dev/null | grep -v t | head -20"),
            Some(vec!["cd".into(), "echo".into(), "grep|grep|head".into()])
        );
        assert_eq!(
            programs("a | b && c || d; e |& f &"),
            Some(vec!["a|b".into(), "c".into(), "d".into(), "e|f".into()])
        );
        assert_eq!(programs("a |\n b"), Some(vec!["a|b".into()]));
        assert_eq!(programs("(a | b); c"), None);
        assert_eq!(programs("a $(b) | c"), None);
    }

    #[test]
    fn programs_are_the_commands_without_their_assignments() {
        let line = ShellLine::parse("cd src && LANG=C grep -rn x . | sort; A=1");
        assert_eq!(
            line.programs(),
            vec![
                ("cd", vec!["src"]),
                ("grep", vec!["-rn", "x", "."]),
                ("sort", vec![]),
            ]
        );
    }

    #[test]
    fn a_redirect_from_a_file_is_an_input() {
        let inputs = |line: &str| ShellLine::parse(line).input_files().to_vec();
        assert_eq!(inputs("cat < src/a.rs"), ["src/a.rs"]);
        assert_eq!(inputs("head -80 <src/a.rs | nl"), ["src/a.rs"]);
        assert_eq!(inputs("jq . < cfg.json > out.json"), ["cfg.json"]);
        assert_eq!(inputs("sort 0<a.rs"), ["a.rs"]);
        assert_eq!(inputs("cat <&3 <&- <&file.txt"), ["file.txt"]);
        // Its target is no argument of the command.
        assert_eq!(ShellLine::parse("cat < a.rs").commands, [["cat"]]);
        for line in [
            "cat << 'EOF'\nbody\nEOF",
            "grep x <<< 'a x'",
            "cat < /dev/null",
            "cat a.rs",
        ] {
            assert!(inputs(line).is_empty(), "{line}");
        }
        // Read and write at once, and a process substitution: not modelled.
        assert!(ShellLine::parse("cat <> a.rs").unmodelled);
        assert!(ShellLine::parse("diff <(sort a) b").unmodelled);
    }

    #[test]
    fn a_redirect_to_a_file_is_a_write() {
        for line in [
            "echo x > f",
            "echo x >f",
            "echo x >> f",
            "echo x >| f",
            "ls &> out.txt",
            "ls &>> out.txt",
            "ls 2> err.log",
            "ls 1>out",
            "ls >&out.txt",
            "cat > f << 'EOF'\nbody\nEOF",
            "cat a b > \"c d\"",
            "cat a >$OUT",
            "cd src && ls; echo done > log",
            "ls | tee out.txt",
            "ls | tee -a out.txt",
            "ls | /usr/bin/tee out.txt",
            "ls | sudo tee out.txt",
            "ls\necho hi > f",
            "ls > ../escape",
            "ls > /tmp/../etc/x",
            "ls > /etc/x",
            "ls > tmp/x",
        ] {
            assert!(shell_line_writes_file(line), "{line}");
        }
    }

    #[test]
    fn what_is_not_a_write_is_not() {
        for line in [
            "",
            "ls",
            "cat f | wc -l",
            "ls 2>&1",
            "ls >&2",
            "ls 2>&1 | head",
            "ls > /dev/null",
            "ls >/dev/null 2>&1",
            "ls 2>/dev/null",
            "ls &>/dev/null",
            "ls >& /dev/null",
            "ls > /dev/stderr",
            "ls > /dev/stdout",
            "ls > /dev/tty",
            "ls 2> /dev/fd/2",
            "cat < f",
            "cat <<< hello",
            "grep '>' f",
            "grep \">\" f",
            "grep -n \"a > b\" f",
            "echo \\> f",
            "ls # > f",
            "ls | tee",
            "ls | tee -a",
            "ls | tee /dev/null",
            "echo tee > /dev/null",
            "grep tee f",
            "ls tee",
            "[[ a > b ]]",
            "[[ 3 -gt 2 && a < b ]] && ls",
            // A descriptor moved, and devices.
            "ls 2>&1-",
            "ls >&2-",
            "ls > /dev/stdin",
            "ls > /dev/zero",
            "ls > /dev/random",
            "ls > /dev/urandom",
        ] {
            assert!(!shell_line_writes_file(line), "{line}");
        }
    }

    /// A `[[ … ]]` compares with `<` and `>` wherever a command may start: after
    /// `if`, `while`, `until`, `do`, `then`, `else`, `elif`, `!` and `{` too,
    /// not only at the start of a line.
    #[test]
    fn a_test_after_a_keyword_compares() {
        for line in [
            "if [[ $a > $b ]]; then echo bigger; fi",
            "if [[ $a > $b ]]\nthen\n  ls\nfi",
            "while [[ $a < $b ]]; do ls; done",
            "until [[ $a > $b ]]; do ls; done",
            "for f in a b; do [[ $f > a ]] && ls; done",
            "if ls; then [[ a > b ]]; else [[ c > d ]]; fi",
            "if ls; then :; elif [[ a > b ]]; then :; fi",
            "if ! [[ a > b ]]; then ls; fi",
            "{ [[ a > b ]]; }",
            "ls && if [[ a > b ]]; then ls; fi",
        ] {
            assert!(!shell_line_writes_file(line), "{line}");
            assert!(!shell_line_redirects_to_file(line), "{line}");
        }
        // The test ends at `]]`: a redirect after it writes.
        assert!(shell_line_writes_file("if [[ a > b ]]; then ls > out; fi"));
        // `[[` that is no command (an argument) is no test: its `>` redirects.
        assert!(shell_line_writes_file("echo if [[ a > b ]]"));
        assert!(shell_line_writes_file("ls [[ a > b ]]"));
        // A comparison that is read as one is still one command's words.
        assert_eq!(
            ShellLine::parse("if [[ $a > $b ]]; then ls; fi").commands,
            [
                vec!["if", "[[", "$a", ">", "$b", "]]"],
                vec!["then", "ls"],
                vec!["fi"]
            ]
        );
    }

    /// A descriptor moved (`2>&1-`) is no file, and `>&file` still is one.
    #[test]
    fn a_descriptor_move_is_not_a_file() {
        assert!(!shell_line_redirects_to_file("ls 2>&1-"));
        assert!(!shell_line_redirects_to_file("ls 1>&2-"));
        assert!(shell_line_redirects_to_file("ls >&out-"));
        assert!(shell_line_redirects_to_file("ls >&1x"));
    }

    /// A scratch folder is no workspace: a line whose only files are there
    /// writes none outside it, though it still redirects to a file.
    #[test]
    fn scratch_folders_are_not_the_workspace() {
        let temp = std::env::temp_dir().join("lulu-scratch-check");
        let in_temp = format!("grep -rn foo . > {}", temp.display());
        for line in [
            "grep -rn foo . > /tmp/g.txt && cat /tmp/g.txt",
            "ls > /tmp/x",
            "cat a.rs | tee /tmp/copy",
            "ls > /var/tmp/x",
            "ls > /private/tmp/x",
            "ls > /private/var/tmp/x",
            "ls >> /tmp/deep/er/x",
            in_temp.as_str(),
        ] {
            assert!(!shell_line_writes_file(line), "{line}");
            assert!(shell_line_redirects_to_file(line), "{line}");
        }
        // A device is neither.
        assert!(!shell_line_redirects_to_file("ls > /dev/null 2>&1"));
        // The folder itself, a sibling that only starts the same, a path that
        // climbs out, a relative one and a variable are the workspace's.
        for line in [
            "ls > /tmp",
            "ls > /tmpfile",
            "ls > /tmp/../x",
            "ls > ./tmp/x",
            "ls > $TMPDIR/x",
        ] {
            assert!(shell_line_writes_file(line), "{line}");
        }
        // One scratch file and one real one: the real one decides.
        assert!(shell_line_writes_file("ls > /tmp/x && ls > out"));
    }

    /// A target inside the workspace is never scratch, whatever folder the
    /// workspace lives in, and in whichever spelling (`/tmp` is `/private/tmp`
    /// and `/var/folders/…` is `/private/var/folders/…` on macOS). A relative
    /// target is under the shell's folder when it is known; with none, or
    /// after a `cd` in the line, it is a real file.
    #[test]
    fn a_target_inside_the_workspace_is_never_scratch() {
        let dir = tempfile::tempdir().unwrap();
        // The workspace lives in the temp folder: scratch by place.
        let given: PathBuf = dir.path().to_path_buf();
        let canonical = given.canonicalize().unwrap();
        let sibling = tempfile::tempdir().unwrap();
        for root in [&given, &canonical] {
            let roots = [root.clone()];
            let scope = ShellScope {
                roots: &roots,
                cwd: Some(root.as_path()),
            };
            for spelled in [&given, &canonical] {
                let inside = format!("cat > {}/main.c << 'EOF'\nint x;\nEOF", spelled.display());
                assert!(super::shell_line_writes_file(&inside, scope), "{inside}");
                // A file not yet there, in a folder not yet there.
                let deep = format!("ls > {}/new/dir/x", spelled.display());
                assert!(super::shell_line_writes_file(&deep, scope), "{deep}");
                // The root itself is not a file to write, nor scratch.
                assert!(super::shell_line_writes_file(
                    &format!("ls > {}", spelled.display()),
                    scope
                ));
            }
            // Another folder of the temp folder is scratch still.
            let elsewhere = format!("ls > {}/x", sibling.path().display());
            assert!(
                !super::shell_line_writes_file(&elsewhere, scope),
                "{elsewhere}"
            );
            // A relative target is under the shell's folder, which is inside.
            assert!(super::shell_line_writes_file("ls > main.c", scope));
            // With no folder known, or after a `cd`, a relative file is real.
            let blind = ShellScope {
                roots: &roots,
                cwd: None,
            };
            assert!(super::shell_line_writes_file("ls > main.c", blind));
            assert!(super::shell_line_writes_file(
                "cd /tmp && ls > main.c",
                scope
            ));
        }
        // With no workspace known, nothing is inside it: the same line is
        // scratch, which is why callers pass the roots.
        let inside = format!("ls > {}/main.c", given.display());
        assert!(!super::shell_line_writes_file(&inside, ShellScope::NONE));
        // A shell in a scratch folder that is not the workspace: a relative
        // target is scratch.
        let outside = ShellScope {
            roots: &[PathBuf::from("/work/app")],
            cwd: Some(sibling.path()),
        };
        assert!(!super::shell_line_writes_file("ls > out.txt", outside));
        assert!(super::shell_line_writes_file(
            "ls > /work/app/out.txt",
            outside
        ));
    }

    /// A heredoc's body is text for the program, never scanned: a `>` or a
    /// `tee` in it writes nothing. What follows it is read again.
    #[test]
    fn a_heredoc_body_is_not_scanned() {
        assert!(!shell_line_writes_file(
            "cat << EOF\nx > y\nls | tee out\nEOF"
        ));
        assert!(!shell_line_writes_file("cat <<'EOF'\n> f\nEOF\nls"));
        assert!(!shell_line_writes_file("cat <<-EOF\n\tx > y\n\tEOF\nls"));
        assert!(shell_line_writes_file("cat <<EOF\nbody\nEOF\necho > f"));
        // Two heredocs on one line, each with its own delimiter.
        assert!(!shell_line_writes_file("cat <<A <<B\n> a\nA\n> b\nB\nls"));
        // A heredoc with no delimiter line reads to the end.
        assert!(!shell_line_writes_file("cat <<EOF\n> f\n"));
    }

    /// What the review found a shell would run and the tokenizer hid.
    #[test]
    fn what_hid_a_write_is_found() {
        // `<<` in arithmetic is a shift, not a heredoc that swallows the rest.
        assert!(shell_line_writes_file("ls $((1<<2))\necho x > f"));
        assert!(shell_line_writes_file("(( x = 1<<2 ))\necho x > f"));
        // A quote escaped inside `$'…'` does not end it.
        assert!(shell_line_writes_file("grep $'it\\'s' f > out"));
        assert!(ShellLine::parse("grep $'it\\'s' f").unmodelled);
        // A command substitution in double quotes is not modelled.
        for line in [
            "cat \"$(ls > /tmp/x)\"",
            "cat \"`ls`\"",
            "cat `ls`",
            "ls $(pwd)",
            "ls $((1+1))",
            "(( 1 ))",
            "cat <> f",
            "ls > >(tee x)",
            "f() { rm x; }",
            "ls >",
        ] {
            assert!(ShellLine::parse(line).unmodelled, "{line}");
        }
        // Nor is anything else.
        for line in ["ls -la", "cat 'a $(b)'", "grep \"a\\$(b)\" f", "ls | head"] {
            assert!(!ShellLine::parse(line).unmodelled, "{line}");
        }
    }

    #[test]
    fn an_ampersand_that_backgrounds_is_told_from_the_ones_that_do_not() {
        let backgrounds = |line: &str| ShellLine::parse(line).backgrounds;
        for line in [
            "sleep 30 &",
            "sleep 30 > run.log 2>&1 &",
            "(sleep 30 &) ; echo started",
            "make & echo started",
            "echo a &\necho b",
        ] {
            assert!(backgrounds(line), "{line}");
        }
        for line in [
            "cargo test 2>&1 | tail -n 5",
            "make && echo done",
            "make &> out.log",
            "make > out.log 2>&1",
            "echo '&' \"a & b\" # &",
            "cat <<'EOF'\nsleep 30 &\nEOF",
            "wget \"http://x/?a=1&b=2\"",
            "echo a\\&b",
        ] {
            assert!(!backgrounds(line), "{line}");
        }
    }

    #[test]
    fn a_line_is_taken_apart_into_commands() {
        let line = ShellLine::parse("cd src && cat a b > out; ls | wc -l\nfoo=1 pwd");
        assert_eq!(
            line.commands,
            [
                vec!["cd", "src"],
                vec!["cat", "a", "b"],
                vec!["ls"],
                vec!["wc", "-l"],
                vec!["foo=1", "pwd"],
            ]
        );
    }

    #[test]
    fn a_sole_plain_command_is_one_command_with_no_operator() {
        let words = |line: &str| sole_plain_command(line);
        assert_eq!(
            words("sed -n '1,5p' \"a b.rs\""),
            Some(vec![
                "sed".into(),
                "-n".into(),
                "1,5p".into(),
                "a b.rs".into()
            ])
        );
        for line in [
            "",
            "   ",
            "cat a 2>/dev/null",
            "cat a > b",
            "cat < a",
            "cat a | head",
            "cat a && cat b",
            "cat a; ls",
            "cat a &",
            "cat a\ncat b",
            "(cat a)",
            "cat $(pwd)/a",
            "cat `pwd`/a",
        ] {
            assert_eq!(words(line), None, "{line:?}");
        }
    }

    #[test]
    fn a_word_carries_its_quotes_off() {
        assert_eq!(
            shell_line_words("cat 'a b' \"c\\\"d\" e\\ f > out"),
            ["cat", "a b", "c\"d", "e f", "out"]
        );
        assert_eq!(
            shell_line_words("head -n 400 '/ws/it'\\''s.log' | tail -n 200"),
            ["head", "-n", "400", "/ws/it's.log", "tail", "-n", "200"]
        );
        assert_eq!(shell_line_words("cat a # b"), ["cat", "a"]);
        assert_eq!(shell_line_words("echo a#b"), ["echo", "a#b"]);
        // The body of a heredoc is not among the words, its delimiter is.
        assert_eq!(
            shell_line_words("cat <<EOF\nbody words\nEOF\nls"),
            ["cat", "EOF", "ls"]
        );
        assert_eq!(shell_line_words("a\\\nb"), ["ab"]);
        assert_eq!(shell_line_words("echo ''"), ["echo", ""]);
    }

    #[test]
    fn a_descriptor_in_front_of_a_redirect_is_not_a_word() {
        assert_eq!(shell_line_words("ls 2> e"), ["ls", "e"]);
        assert_eq!(shell_line_words("ls 2>&1"), ["ls", "1"]);
        // Quoted, it is an argument.
        assert_eq!(shell_line_words("ls '2' > e"), ["ls", "2", "e"]);
        assert_eq!(shell_line_words("ls 12> e"), ["ls", "e"]);
        assert_eq!(shell_line_words("ls 12 > e"), ["ls", "12", "e"]);
    }

    #[test]
    fn a_commands_redirects_say_whether_its_stderr_is_sent_away() {
        let away = |line: &str| ShellLine::parse(line).stderr_away;
        assert_eq!(away("grep a . 2>/dev/null | head"), [true, false]);
        assert_eq!(away("grep a . > /dev/null 2>&1"), [true]);
        assert_eq!(away("grep a . &>/dev/null"), [true]);
        assert_eq!(away("grep a . 2>err.txt"), [true]);
        assert_eq!(away("grep a . 2>&-"), [true]);
        // Kept: nothing, stdout only, or stderr put back on a stdout that is
        // not away (in either order).
        assert_eq!(away("grep a . >/dev/null"), [false]);
        assert_eq!(away("grep a . 2>&1 | head"), [false, false]);
        assert_eq!(away("grep a . 2>&1 >/dev/null"), [false]);
        assert_eq!(away("grep a . |& head"), [false, false]);
        // `>&-` and `>&1` on stdout leave an away stderr away; the standard
        // streams by name are no files; `|&` puts stderr in the pipe.
        assert_eq!(away("grep a . 2>/dev/null >&-"), [true]);
        assert_eq!(away("grep a . 2>/dev/null >&1"), [true]);
        assert_eq!(away("grep a . 2>/dev/stderr"), [false]);
        assert_eq!(away("grep a . >/dev/stdout"), [false]);
        assert_eq!(away("grep a . 2>/dev/stdout"), [false]);
        assert_eq!(away("grep a . >/dev/null 2>/dev/stdout"), [true]);
        assert_eq!(away("grep a . 2>/dev/null |& head"), [false, false]);
        // A `2` that is an argument is no descriptor.
        assert_eq!(away("echo 2 >/dev/null"), [false]);
    }

    #[test]
    fn each_pipeline_knows_what_joins_it_to_the_next() {
        let line = ShellLine::parse("cd r && grep a x | head; grep b y || echo no\nls");
        assert_eq!(line.pipeline_ends(), Some(vec!["&&", ";", "||", "\n", ""]));
        let line = ShellLine::parse("grep a x 2>/dev/null | head && ls");
        assert_eq!(line.pipeline_ends(), Some(vec!["&&", ""]));
        assert_eq!(
            line.pipeline_stderr_away(),
            Some(vec![&[true, false][..], &[false][..]])
        );
        assert_eq!(ShellLine::parse("(grep a x) && ls").pipeline_ends(), None);
    }
}
