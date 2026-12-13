//! The lines of a file's inline modules, read from its text: `syn` without
//! span locations knows a module's items but not the lines it spans, so a
//! small lexer finds each `mod name {` and its closing brace, past comments,
//! strings and character literals.

use super::items::InlineModule;

/// An inline test module may have at most this many lines, its `mod` line
/// and its closing brace included.
pub(crate) const MAX_TEST_MODULE_LINES: usize = 80;

/// A `mod name { .. }` the lexer found: the modules it is in, outermost
/// first, its name and the lines from `mod` to its closing brace.
#[derive(Debug, PartialEq)]
pub(crate) struct Lexed {
    pub(crate) within: Vec<String>,
    pub(crate) name: String,
    pub(crate) lines: usize,
}

/// How many of `modules` (each inline module `syn` found, in source order)
/// are test modules over [`MAX_TEST_MODULE_LINES`] lines of `text`. A module
/// is matched to the lexer's by where it is, its name and how many of the
/// same came before it.
pub(crate) fn long_test_modules(text: &str, modules: &[InlineModule]) -> usize {
    let lexed = lex(text);
    let mut long = 0;
    for (at, module) in modules.iter().enumerate() {
        if !module.test {
            continue;
        }
        let same = |within: &[String], name: &str| within == module.within && name == module.name;
        let before = modules[..at]
            .iter()
            .filter(|earlier| same(&earlier.within, &earlier.name))
            .count();
        let found = lexed
            .iter()
            .filter(|candidate| same(&candidate.within, &candidate.name))
            .nth(before);
        if found.is_some_and(|candidate| candidate.lines > MAX_TEST_MODULE_LINES) {
            long += 1;
        }
    }
    long
}

/// Every `mod name {` of `text` with the lines to its closing brace, in the
/// order they open.
pub(crate) fn lex(text: &str) -> Vec<Lexed> {
    let chars: Vec<char> = text.chars().collect();
    let mut found: Vec<Lexed> = Vec::new();
    // For each open brace: the index in `found` of the module it opens, and
    // the line it opens on.
    let mut open: Vec<(Option<usize>, usize)> = Vec::new();
    let mut words: [String; 2] = [String::new(), String::new()];
    let mut line = 1;
    let mut at = 0;
    while let Some(&next) = chars.get(at) {
        let start = at;
        at = skip_quiet(&chars, at);
        if at != start {
            line += chars[start..at].iter().filter(|&&ch| ch == '\n').count();
            if !chars[start].is_whitespace() && chars[start] != '/' {
                words = [String::new(), String::new()];
            }
            continue;
        }
        if next.is_alphanumeric() || next == '_' {
            let word: String = chars[at..]
                .iter()
                .take_while(|ch| ch.is_alphanumeric() || **ch == '_')
                .collect();
            at += word.chars().count();
            let [_, last] = words;
            words = [last, word];
            continue;
        }
        at += 1;
        match next {
            '{' => {
                let module = (words[0] == "mod").then(|| {
                    let within = open
                        .iter()
                        .filter_map(|(module, _)| *module)
                        .map(|index: usize| found[index].name.clone())
                        .collect();
                    found.push(Lexed {
                        within,
                        name: words[1].clone(),
                        lines: 0,
                    });
                    found.len() - 1
                });
                open.push((module, line));
            }
            '}' => {
                if let Some((Some(index), opened)) = open.pop() {
                    found[index].lines = line - opened + 1;
                }
            }
            _ => {}
        }
        words = [String::new(), String::new()];
    }
    found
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
