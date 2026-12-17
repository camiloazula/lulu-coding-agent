//! Cutting a shell line into tokens: quotes, substitutions, heredocs and
//! redirects read as a shell reads them.

use super::token::{is_redirect, Token};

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
pub(super) fn tokenize(command: &str) -> (Vec<Token>, bool) {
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
pub(super) fn tokenize_raw(command: &str) -> Tokenized {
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
        let ch = chars[i];
        let (was_in_word, here) = (in_word, i);
        match ch {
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
            ch if ch.is_whitespace() => {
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
                tokens.push(Token::Op(match ch {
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
                word.push(ch);
                in_word = true;
                i += 1;
            }
            '<' | '>' => {
                // A descriptor in front (`2>`) belongs to the redirect.
                let mut fd = None;
                if in_word && bare && word.bytes().all(|byte| byte.is_ascii_digit()) {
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
            ch => {
                word.push(ch);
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
fn skip_heredoc_body(chars: &[char], from: usize, heredoc: &Heredoc) -> usize {
    let mut at = from;
    while at < chars.len() {
        let end = chars[at..]
            .iter()
            .position(|ch| *ch == '\n')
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
