//! The lines of a file's inline modules, read from its text: `syn` without
//! span locations knows a module's items but not the lines it spans, so a
//! small lexer finds each `mod name {` and its closing brace, past comments,
//! strings and character literals. The lexer passes over a macro's body, as
//! `syn` does; what the two read otherwise must agree, module for module, or
//! the file cannot be read and the scan fails. The same lexer gives the
//! rules that read comments each comment's text.

use super::items::InlineModule;

/// An inline test module may have at most this many lines, its `mod` line
/// and its closing brace included.
pub(crate) const MAX_TEST_MODULE_LINES: usize = 80;

/// A `mod name { .. }` the lexer found: the modules it is in, outermost
/// first, its name (`r#name` for a raw one) and the lines from `mod` to its
/// closing brace.
#[derive(Debug, PartialEq)]
pub(crate) struct Lexed {
    pub(crate) within: Vec<String>,
    pub(crate) name: String,
    pub(crate) lines: usize,
}

/// How many of `modules` (each inline module `syn` found, in source order)
/// are test modules over [`MAX_TEST_MODULE_LINES`] lines of `text`; an error
/// when the lexer cannot read `text`, or finds other modules than `syn`.
pub(crate) fn long_test_modules(text: &str, modules: &[InlineModule]) -> Result<usize, String> {
    let lexed = lex(text)?;
    let path = |within: &[String], name: &str| {
        within
            .iter()
            .chain(std::iter::once(&name.to_string()))
            .cloned()
            .collect::<Vec<_>>()
            .join("::")
    };
    let mut long = 0;
    for at in 0..modules.len().max(lexed.len()) {
        match (modules.get(at), lexed.get(at)) {
            (Some(module), Some(found))
                if module.within == found.within && module.name == found.name =>
            {
                if module.test && found.lines > MAX_TEST_MODULE_LINES {
                    long += 1;
                }
            }
            (module, found) => {
                let module = module.map_or("nothing".into(), |module| {
                    format!("`{}`", path(&module.within, &module.name))
                });
                let found = found.map_or("nothing".into(), |found| {
                    format!("`{}`", path(&found.within, &found.name))
                });
                return Err(format!(
                    "inline module {} cannot be read: syn finds {module} there, the lexer \
                     {found} (a module in a nested block or a constant is not read)",
                    at + 1
                ));
            }
        }
    }
    Ok(long)
}

/// A token the lexer keeps: a word, a punctuation mark, or a literal.
#[derive(Clone, PartialEq)]
enum Token {
    Word(String),
    Mark(char),
    Literal,
}

/// An open delimiter: the one that closes it, the index in `found` of the
/// module it opens, the line it opens on, and whether it is in a macro.
struct Open {
    closer: char,
    module: Option<usize>,
    line: usize,
    in_macro: bool,
}

/// Every `mod name {` of `text`, but those in a macro's body, with the lines
/// to its closing brace, in the order they open; an error when a delimiter is
/// left unmatched.
pub(crate) fn lex(text: &str) -> Result<Vec<Lexed>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut found: Vec<Lexed> = Vec::new();
    let mut open: Vec<Open> = Vec::new();
    // The last three tokens, the latest last.
    let mut recent: [Token; 3] = [Token::Literal, Token::Literal, Token::Literal];
    let mut line = 1;
    let mut at = 0;
    while let Some(&next) = chars.get(at) {
        let start = at;
        at = skip_quiet(&chars, at);
        let token = if at != start {
            line += chars[start..at].iter().filter(|&&ch| ch == '\n').count();
            if chars[start].is_whitespace() || chars[start] == '/' {
                continue;
            }
            Token::Literal
        } else if is_word(next) {
            let (word, end) = word(&chars, at);
            at = end;
            Token::Word(word)
        } else {
            at += 1;
            match next {
                '{' | '(' | '[' => {
                    let in_macro =
                        open.last().is_some_and(|outer| outer.in_macro) || opens_macro(&recent);
                    let module = match &recent[1..] {
                        [Token::Word(keyword), Token::Word(name)]
                            if next == '{' && keyword == "mod" && !in_macro =>
                        {
                            found.push(Lexed {
                                within: open
                                    .iter()
                                    .filter_map(|outer| outer.module)
                                    .map(|index| found[index].name.clone())
                                    .collect(),
                                name: name.clone(),
                                lines: 0,
                            });
                            Some(found.len() - 1)
                        }
                        _ => None,
                    };
                    let closer = match next {
                        '{' => '}',
                        '(' => ')',
                        _ => ']',
                    };
                    open.push(Open {
                        closer,
                        module,
                        line,
                        in_macro,
                    });
                }
                '}' | ')' | ']' => match open.pop() {
                    Some(opened) if opened.closer == next => {
                        if let Some(index) = opened.module {
                            found[index].lines = line - opened.line + 1;
                        }
                    }
                    _ => return Err(format!("line {line}: an unmatched `{next}`")),
                },
                _ => {}
            }
            Token::Mark(next)
        };
        recent = [recent[1].clone(), recent[2].clone(), token];
    }
    match open.last() {
        Some(unclosed) => Err(format!(
            "line {}: a `{}` left open",
            unclosed.line, unclosed.closer
        )),
        None => Ok(found),
    }
}

/// Every comment of `text`, doc comments included, each from its `//` or
/// `/*` to the end of its line or its `*/`, past strings, character literals
/// and raw strings; an error when a comment or a string is left open.
pub(crate) fn comments(text: &str) -> Result<Vec<String>, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut found = Vec::new();
    let mut at = 0;
    while let Some(&next) = chars.get(at) {
        let end = skip_quiet(&chars, at);
        if end == at {
            at = if is_word(next) {
                word(&chars, at).1
            } else {
                at + 1
            };
            continue;
        }
        if next.is_whitespace() {
            at = end;
            continue;
        }
        let quiet: String = chars[at..end].iter().collect();
        let open = match next {
            '/' if quiet.starts_with("/*") => !quiet.ends_with("*/") || quiet.len() < 4,
            '"' => quiet.len() < 2 || !quiet.ends_with('"'),
            'r' | 'b' | 'c' => !quiet.ends_with(['"', '#']),
            _ => false,
        };
        if open {
            let line = 1 + chars[..at].iter().filter(|&&ch| ch == '\n').count();
            return Err(format!("line {line}: a comment or a string left open"));
        }
        if next == '/' {
            found.push(quiet);
        }
        at = end;
    }
    Ok(found)
}

/// Whether a delimiter after `recent` opens a macro's body: `name!(`,
/// `name! {` or `macro_rules! name {`.
fn opens_macro(recent: &[Token; 3]) -> bool {
    match recent {
        [_, Token::Word(_), Token::Mark('!')] => true,
        [Token::Word(rules), Token::Mark('!'), Token::Word(_)] => rules == "macro_rules",
        _ => false,
    }
}

fn is_word(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// The word at `at` (`r#name` for a raw identifier) and the index past it.
fn word(chars: &[char], at: usize) -> (String, usize) {
    let length = |from: usize| chars[from..].iter().take_while(|&&ch| is_word(ch)).count();
    let end = at + length(at);
    let raw = chars[at..end] == ['r']
        && chars.get(end) == Some(&'#')
        && chars.get(end + 1).is_some_and(|&ch| is_word(ch));
    let end = if raw { end + 1 + length(end + 1) } else { end };
    (chars[at..end].iter().collect(), end)
}

/// The index past whitespace, a comment, a string or a character literal at
/// `at`, or `at` when none starts there.
fn skip_quiet(chars: &[char], at: usize) -> usize {
    let is = |offset: usize, expected: char| chars.get(at + offset) == Some(&expected);
    match chars[at] {
        ch if ch.is_whitespace() => at + 1,
        '/' if is(1, '/') => chars[at..]
            .iter()
            .position(|&ch| ch == '\n')
            .map_or(chars.len(), |end| at + end),
        '/' if is(1, '*') => block_comment(chars, at),
        '"' => string(chars, at + 1),
        '\'' => character(chars, at),
        'r' | 'b' | 'c' => raw_string(chars, at).unwrap_or(at),
        _ => at,
    }
}

/// Past a block comment at `at`, nested ones inside it too.
fn block_comment(chars: &[char], mut at: usize) -> usize {
    let mut depth = 0;
    while at < chars.len() {
        match (chars[at], chars.get(at + 1)) {
            ('/', Some('*')) => {
                depth += 1;
                at += 2;
            }
            ('*', Some('/')) => {
                depth -= 1;
                at += 2;
                if depth == 0 {
                    return at;
                }
            }
            _ => at += 1,
        }
    }
    at
}

/// Past a string whose text starts at `at`, to its closing quote.
fn string(chars: &[char], mut at: usize) -> usize {
    while let Some(&ch) = chars.get(at) {
        at += match ch {
            '\\' => 2,
            '"' => return at + 1,
            _ => 1,
        };
    }
    at
}

/// Past a character literal at `at` (`'x'`, `'\n'`, `'\u{1F600}'`), or past
/// the quote of a lifetime or a label.
fn character(chars: &[char], at: usize) -> usize {
    match chars.get(at + 1) {
        Some('\\') => chars[at + 2..]
            .iter()
            .skip(1)
            .position(|&ch| ch == '\'')
            .map_or(chars.len(), |end| at + 2 + 1 + end + 1),
        Some(_) if chars.get(at + 2) == Some(&'\'') => at + 3,
        _ => at + 1,
    }
}

/// Past a raw string at `at` (`r"…"`, `r#"…"#`, `br#"…"#`, `cr"…"`), or
/// `None` when none starts there.
fn raw_string(chars: &[char], at: usize) -> Option<usize> {
    let mut after = at;
    if chars[after] != 'r' {
        after += 1;
        if chars.get(after) != Some(&'r') {
            return None;
        }
    }
    after += 1;
    let hashes = chars[after..].iter().take_while(|&&ch| ch == '#').count();
    after += hashes;
    if chars.get(after) != Some(&'"') {
        return None;
    }
    after += 1;
    let closing: Vec<char> = std::iter::once('"')
        .chain(std::iter::repeat_n('#', hashes))
        .collect();
    let end = chars[after..]
        .windows(closing.len())
        .position(|window| window == closing.as_slice())
        .map_or(chars.len(), |end| after + end + closing.len());
    Some(end)
}
