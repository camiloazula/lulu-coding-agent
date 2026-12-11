//! The line of a shell command that says what it does, for a step label and
//! for the task state's command lists.
//!
//! A model writes `cd /path/to/project` on a line of its own, or `echo "=== build
//! ===" && cargo build`, before the command that matters. Both the label and
//! the 80-character cut of the task state used to start at that prelude, so six
//! different calls read `Run cd /Users/…` and a passed command showed only its
//! banner. This reads the line the way a person scans for the verb.

/// The line a command is known by, and whether the command goes on with
/// another line that does something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Headline {
    /// The chosen line, whole (a caller cuts it for its width).
    pub text: String,
    /// A later line has substance: not blank, a comment, only setup or a
    /// banner.
    pub more: bool,
}

/// The separator that ends the first simple command of a line.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sep {
    /// The line ends.
    End,
    /// `&&`, `;` or a line break: what follows runs after it succeeds, or
    /// regardless.
    Then,
    /// `|`, `||` or `&`: what the command is cannot be said from its words.
    Other,
}

/// Where the first simple command of `line` ends and the rest begins, what
/// separates them, and whether the command is plain: no redirect, no command
/// substitution, no subshell. Quotes and escapes are read; `&&`, `||`, `|`,
/// `&`, `;` and a line break outside them end the command.
fn first_command(line: &str) -> (usize, usize, Sep, bool) {
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut plain = true;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        let next = bytes.get(at + 1).copied();
        match quote {
            Some(open) => {
                if byte == b'\\' && open == b'"' {
                    at += 2;
                    continue;
                }
                if byte == open {
                    quote = None;
                } else if open == b'"' && (byte == b'`' || (byte == b'$' && next == Some(b'('))) {
                    plain = false;
                }
            }
            None => match byte {
                b'\\' => {
                    at += 2;
                    continue;
                }
                b'\'' | b'"' => quote = Some(byte),
                b'`' | b'>' | b'<' | b'(' | b')' => plain = false,
                b'&' if next == Some(b'&') => return (at, at + 2, Sep::Then, plain),
                b'&' => return (at, at + 1, Sep::Other, plain),
                b'|' if next == Some(b'|') => return (at, at + 2, Sep::Other, plain),
                b'|' => return (at, at + 1, Sep::Other, plain),
                b';' | b'\n' => return (at, at + 1, Sep::Then, plain),
                _ => {}
            },
        }
        at += 1;
    }
    (bytes.len(), bytes.len(), Sep::End, plain)
}

/// `line` without the `echo` and `printf` commands it starts with, each a
/// banner (`echo "=== build ==="`) when plain and followed by `&&` or `;`.
/// The whole line is a banner when nothing else is on it: then `""`.
#[must_use]
pub fn strip_banners(line: &str) -> &str {
    let mut line = line.trim_start();
    loop {
        let (end, next, sep, plain) = first_command(line);
        let program = line[..end].split_whitespace().next();
        if !(plain && matches!(program, Some("echo" | "printf"))) {
            return line;
        }
        match sep {
            Sep::End => return "",
            Sep::Then => line = line[next..].trim_start(),
            Sep::Other => return line,
        }
    }
}

/// The directory and the rest of a line that starts with `cd <dir>`, the
/// quotes of the directory taken off. The rest is what follows `&&` or `;`
/// (empty when the line is only the `cd`). `None` for a line that does not
/// start with a plain `cd`, or whose `cd` is piped or backgrounded.
fn leading_cd(line: &str) -> Option<(&str, &str)> {
    let line = line.trim_start();
    let (end, next, sep, plain) = first_command(line);
    if !plain || sep == Sep::Other {
        return None;
    }
    let dir = line[..end].strip_prefix("cd")?;
    if !dir.starts_with(char::is_whitespace) {
        return None;
    }
    let dir = dir.trim().trim_matches(['"', '\'']);
    (!dir.is_empty()).then(|| (dir, line[next..].trim_start()))
}

/// `line` without a leading banner and, when `is_root` says so, a leading
/// `cd <dir>` into the workspace root: the part of it that says what runs.
/// A `cd` into any other directory stays, since it tells one run from
/// another (`cd frontend && npm test`).
fn strip_prelude<'a>(line: &'a str, is_root: &dyn Fn(&str) -> bool) -> &'a str {
    let mut line = strip_banners(line);
    while let Some((dir, rest)) = leading_cd(line) {
        if !is_root(dir) {
            break;
        }
        line = strip_banners(rest);
    }
    line
}

/// Whether a line ends a line of a command: `\n`, `\r`, U+2028, U+2029,
/// U+0085, a vertical tab or a form feed.
fn is_line_break(ch: char) -> bool {
    matches!(
        ch,
        '\n' | '\r' | '\u{2028}' | '\u{2029}' | '\u{85}' | '\u{0B}' | '\u{0C}'
    )
}

/// Whether a (trimmed, non-blank) line is only a `cd <dir>` (or ends it with
/// `&&` or `;`), with nothing after it.
fn is_bare_cd(line: &str) -> bool {
    leading_cd(line).is_some_and(|(_, rest)| rest.is_empty())
}

/// Whether a (trimmed, non-blank) line of a command says nothing about what
/// the command does: a comment or shebang, or only a `cd`, `set`, `export`,
/// `source`, `.` or environment assignment (after a leading `cd <dir> &&`). A
/// line that goes on with `&&`, `;`, `|` or `&` does something.
fn is_setup_line(line: &str) -> bool {
    if line.starts_with('#') {
        return true;
    }
    let rest = match leading_cd(line) {
        Some((_, rest)) => rest,
        None => line,
    };
    if rest.is_empty() {
        return true;
    }
    if rest.contains(['&', ';', '|']) {
        return false;
    }
    let mut words = rest.split_whitespace();
    matches!(words.next(), Some("set" | "export" | "source" | "."))
        || rest.split_whitespace().all(is_assignment)
}

/// Whether `word` is `NAME=value`, an environment assignment.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// The line that identifies `command`: the first that is not blank, a comment
/// (a shebang too), only setup (`cd`, `set`, `export`, `source`, `.`, an
/// environment assignment) or a banner (`echo "=== x ==="`), as it ran. A
/// `cd` into the workspace root (`is_root` says which directories are it) and
/// a banner at the start of a line are dropped from it. Any other directory
/// is kept: a leading `cd <dir> &&` on the chosen line stays, and when the
/// chosen line follows a line that was only `cd <dir>`, the last such line is
/// put before it (`cd <dir> && <line>`), so `cd frontend && npm test` and `cd
/// backend && npm test` read differently. A command with nothing left shows
/// its first non-blank line. Lines end at the characters of
/// [`is_line_break`].
#[must_use]
pub fn command_headline(command: &str, is_root: &dyn Fn(&str) -> bool) -> Headline {
    let all: Vec<&str> = command
        .trim()
        .split(is_line_break)
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let lines: Vec<&str> = all
        .iter()
        .map(|line| strip_prelude(line, is_root))
        .filter(|line| !line.is_empty())
        .collect();
    let Some(at) = lines.iter().position(|line| !is_setup_line(line)) else {
        return Headline {
            text: all.first().copied().unwrap_or("").to_string(),
            more: false,
        };
    };
    let text = match lines[..at].iter().rev().find(|line| is_bare_cd(line)) {
        Some(cd) => format!(
            "{} && {}",
            cd.trim_end_matches([';', '&']).trim_end(),
            lines[at]
        ),
        None => lines[at].to_string(),
    };
    // Lines after it that only set up or comment add nothing to show.
    let more = lines[at + 1..].iter().any(|line| !is_setup_line(line));
    Headline { text, more }
}

/// The directory a label takes for the workspace root without knowing it: an
/// absolute path, `~`, or the current directory. A relative `cd` into a
/// sub-folder is kept.
fn looks_like_root(dir: &str) -> bool {
    dir.starts_with(['/', '~']) || dir == "." || dir == "./"
}

/// What a step label shows of a shell command: [`command_headline`] with every
/// `cd` into an absolute directory dropped (a label cannot know the
/// workspace root, and a model that spells a folder out nearly always means
/// the project's).
#[must_use]
pub fn command_label(command: &str) -> String {
    command_headline(command, &looks_like_root).text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(command: &str) -> String {
        command_label(command)
    }

    #[test]
    fn a_banner_is_not_the_command() {
        assert_eq!(
            strip_banners(r#"echo "=== a ===" && grep -rn x ."#),
            "grep -rn x ."
        );
        assert_eq!(strip_banners("echo a; printf 'b\\n'; ls"), "ls");
        assert_eq!(strip_banners("echo only"), "");
        // Not a banner: a pipe, a redirect, a substitution, an `||`.
        for line in [
            "echo a | tr a b",
            "echo a > f",
            "echo $(date) && ls",
            "echo `date`; ls",
            "echo a || ls",
        ] {
            assert_eq!(strip_banners(line), line, "{line}");
        }
        // A `;` inside quotes does not end it.
        assert_eq!(strip_banners(r#"echo "a; b" && ls"#), "ls");
    }

    #[test]
    fn a_label_skips_the_prelude_and_names_what_ran() {
        assert_eq!(
            label("cd /Users/x/proj\ngrep -rn foo src"),
            "grep -rn foo src"
        );
        assert_eq!(
            label("cd /Users/x/proj && echo \"=== A ===\" && cargo test"),
            "cargo test"
        );
        assert_eq!(label("echo \"=== A ===\"\ncargo build\nls"), "cargo build");
        assert_eq!(
            label("# why\ncargo test --workspace"),
            "cargo test --workspace"
        );
        // A sub-folder is part of what ran.
        assert_eq!(label("cd frontend && npm test"), "cd frontend && npm test");
        assert_eq!(label("cd frontend\nnpm test"), "cd frontend && npm test");
        // Nothing but a prelude: the first line, as it is.
        assert_eq!(label("cd /Users/x/proj"), "cd /Users/x/proj");
        assert_eq!(label("echo done"), "echo done");
        assert_eq!(label(""), "");
    }

    #[test]
    fn a_workspace_root_is_dropped_only_where_the_caller_knows_it() {
        let root = |dir: &str| dir == "/ws";
        let shown = |command: &str| command_headline(command, &root).text;
        assert_eq!(shown("cd /ws && echo \"=== x ===\" && make"), "make");
        assert_eq!(shown("cd /ws\nmake"), "make");
        assert_eq!(shown("cd \"/ws\" && make"), "make");
        // Another directory, even an absolute one, tells one run from another.
        assert_eq!(shown("cd /other && make"), "cd /other && make");
        assert_eq!(shown("cd /other\nmake"), "cd /other && make");
    }
}
