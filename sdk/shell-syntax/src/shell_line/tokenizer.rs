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
pub(super) fn tokenize_raw(command: &str) -> Tokenized {
    let mut tokenizer = Tokenizer::new(command);
    while tokenizer.at < tokenizer.chars.len() {
        tokenizer.step();
    }
    tokenizer.finish()
}

/// A shell line being cut into tokens: where the reading is, and what it has
/// read so far.
struct Tokenizer {
    chars: Vec<char>,
    /// The next character to read.
    at: usize,
    tokens: Vec<Token>,
    raws: Vec<String>,
    /// The descriptor written in front of a redirect, by the index of its token.
    fds: Vec<(usize, String)>,
    word: String,
    /// Where the word being read starts in `chars`.
    word_start: usize,
    unmodelled: bool,
    /// Whether a word is being read (it may be empty: `''`).
    in_word: bool,
    /// Every character of the word was bare (not quoted, not escaped): only
    /// such a word of digits is a file descriptor in front of a redirect.
    bare: bool,
    /// Inside `[[ … ]]`, where `<` and `>` compare.
    in_test: bool,
    /// The next word is a heredoc's delimiter.
    expect_delimiter: Option<bool>,
    heredocs: Vec<Heredoc>,
}

impl Tokenizer {
    fn new(command: &str) -> Self {
        Self {
            chars: command.chars().collect(),
            at: 0,
            tokens: Vec::new(),
            raws: Vec::new(),
            fds: Vec::new(),
            word: String::new(),
            word_start: 0,
            unmodelled: false,
            in_word: false,
            bare: true,
            in_test: false,
            expect_delimiter: None,
            heredocs: Vec::new(),
        }
    }

    /// The character `ahead` places after the one being read.
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    /// Reads the character at `at` and what belongs with it.
    fn step(&mut self) {
        let ch = self.chars[self.at];
        let (was_in_word, here) = (self.in_word, self.at);
        match ch {
            '\\' => self.backslash(),
            '\'' => self.single_quoted(),
            '"' => self.double_quoted(),
            '`' => self.backtick(),
            '$' => self.dollar(),
            '#' if !self.in_word => self.comment(),
            '\n' => self.newline(),
            ch if ch.is_whitespace() => {
                self.flush();
                self.at += 1;
            }
            '(' if !self.in_word && self.peek(1) == Some('(') && at_command_start(&self.tokens) => {
                self.arithmetic_command();
            }
            ';' | '(' | ')' => self.separator(ch),
            '|' => self.pipe(),
            '&' => self.ampersand(),
            // Inside `[[ … ]]` a `<` or `>` compares: it is part of a word.
            '<' | '>' if self.in_test => self.plain(ch),
            '<' | '>' => self.redirect(),
            ch => self.plain(ch),
        }
        if self.in_word && !was_in_word {
            self.word_start = here;
        }
    }

    /// Ends the word being read.
    fn flush(&mut self) {
        if !self.in_word {
            return;
        }
        let text = std::mem::take(&mut self.word);
        if let Some(strip_tabs) = self.expect_delimiter.take() {
            self.heredocs.push(Heredoc {
                delimiter: text.clone(),
                strip_tabs,
            });
        }
        if text == "[[" && at_test_start(&self.tokens) {
            self.in_test = true;
        } else if text == "]]" {
            self.in_test = false;
        }
        let end = self.at.min(self.chars.len());
        self.raws
            .push(self.chars[self.word_start..end].iter().collect());
        self.tokens.push(Token::Word(text));
        self.in_word = false;
        self.bare = true;
    }

    /// The tokens read, once the line has no character left: a word still
    /// being read is the last token.
    fn finish(mut self) -> Tokenized {
        if self.in_word {
            self.raws
                .push(self.chars[self.word_start..].iter().collect());
            self.tokens.push(Token::Word(self.word));
        }
        (self.tokens, self.unmodelled, self.raws, self.fds)
    }

    /// A `\`: the character after it is part of the word as it is.
    fn backslash(&mut self) {
        match self.peek(1) {
            // A backslash before a newline joins the lines.
            Some('\n') => self.at += 2,
            Some(next) => {
                self.word.push(next);
                self.in_word = true;
                self.bare = false;
                self.at += 2;
            }
            None => self.at += 1,
        }
    }

    /// A `'…'`: everything up to the closing quote, as it is.
    fn single_quoted(&mut self) {
        self.in_word = true;
        self.bare = false;
        self.at += 1;
        while self.at < self.chars.len() && self.chars[self.at] != '\'' {
            self.word.push(self.chars[self.at]);
            self.at += 1;
        }
        self.at += 1;
    }

    /// A `"…"`: up to the closing quote, a backslash escaping only `"`, `\`,
    /// `$` and `` ` ``.
    fn double_quoted(&mut self) {
        self.in_word = true;
        self.bare = false;
        self.at += 1;
        while self.at < self.chars.len() && self.chars[self.at] != '"' {
            let ch = self.chars[self.at];
            // A substitution inside double quotes runs a command.
            if ch == '`' || (ch == '$' && self.peek(1) == Some('(')) {
                self.unmodelled = true;
            }
            let escaped = ch == '\\'
                && self
                    .peek(1)
                    .is_some_and(|next| matches!(next, '"' | '\\' | '$' | '`'));
            if escaped {
                self.at += 1;
            }
            self.word.push(self.chars[self.at]);
            self.at += 1;
        }
        self.at += 1;
    }

    /// A `` ` ``: a command substitution, not modelled.
    fn backtick(&mut self) {
        self.unmodelled = true;
        self.word.push('`');
        self.in_word = true;
        self.at += 1;
    }

    /// A `$`: arithmetic, a substitution, a `$'…'` string or a plain `$`.
    fn dollar(&mut self) {
        match (self.peek(1), self.peek(2)) {
            // `$(( … ))`: arithmetic, whose `<<` is a shift.
            (Some('('), Some('(')) => {
                self.unmodelled = true;
                let end = skip_parenthesised(&self.chars, self.at + 1);
                self.word.extend(&self.chars[self.at..end]);
                self.in_word = true;
                self.bare = false;
                self.at = end;
            }
            (Some('('), _) => {
                self.unmodelled = true;
                self.word.push('$');
                self.in_word = true;
                self.at += 1;
            }
            // `$'…'`: a backslash escapes the character after it, a
            // quote included.
            (Some('\''), _) => {
                self.unmodelled = true;
                self.in_word = true;
                self.bare = false;
                self.at += 2;
                while self.at < self.chars.len() && self.chars[self.at] != '\'' {
                    if self.chars[self.at] == '\\' && self.at + 1 < self.chars.len() {
                        self.at += 1;
                    }
                    self.word.push(self.chars[self.at]);
                    self.at += 1;
                }
                self.at += 1;
            }
            _ => {
                self.word.push('$');
                self.in_word = true;
                self.at += 1;
            }
        }
    }

    /// A `#` that starts a word: a comment, to the end of the line.
    fn comment(&mut self) {
        while self.at < self.chars.len() && self.chars[self.at] != '\n' {
            self.at += 1;
        }
    }

    /// A newline: it ends the command, and the bodies of the line's heredocs
    /// follow it.
    fn newline(&mut self) {
        self.flush();
        self.tokens.push(Token::Op("\n"));
        self.at += 1;
        for heredoc in self.heredocs.drain(..) {
            self.at = skip_heredoc_body(&self.chars, self.at, &heredoc);
        }
    }

    /// `(( … ))` where a command starts: an arithmetic command, one word.
    fn arithmetic_command(&mut self) {
        self.unmodelled = true;
        let end = skip_parenthesised(&self.chars, self.at);
        let text: String = self.chars[self.at..end].iter().collect();
        self.raws.push(text.clone());
        self.tokens.push(Token::Word(text));
        self.at = end;
    }

    /// A `;`, `(` or `)`.
    fn separator(&mut self, ch: char) {
        self.flush();
        self.tokens.push(Token::Op(match ch {
            ';' => ";",
            '(' => "(",
            _ => ")",
        }));
        self.at += 1;
    }

    /// A `|`, `||` or `|&`.
    fn pipe(&mut self) {
        self.flush();
        let (op, len) = match self.peek(1) {
            Some('|') => ("||", 2),
            Some('&') => ("|&", 2),
            _ => ("|", 1),
        };
        self.tokens.push(Token::Op(op));
        self.at += len;
    }

    /// A `&`, `&&`, `&>` or `&>>`.
    fn ampersand(&mut self) {
        self.flush();
        let (op, len) = match (self.peek(1), self.peek(2)) {
            (Some('&'), _) => ("&&", 2),
            (Some('>'), Some('>')) => ("&>>", 3),
            (Some('>'), _) => ("&>", 2),
            _ => ("&", 1),
        };
        self.tokens.push(Token::Op(op));
        self.at += len;
    }

    /// A redirect, with the descriptor written in front of it (`2>`).
    fn redirect(&mut self) {
        let mut fd = None;
        if self.in_word && self.bare && self.word.bytes().all(|byte| byte.is_ascii_digit()) {
            fd = Some(std::mem::take(&mut self.word));
            self.in_word = false;
        }
        self.flush();
        let (op, len) = redirect_at(&self.chars, self.at);
        if op == "<<" || op == "<<-" {
            self.expect_delimiter = Some(op == "<<-");
        }
        // Read and write at once: not modelled.
        if op == "<>" {
            self.unmodelled = true;
        }
        if let Some(fd) = fd.filter(|fd| !fd.is_empty()) {
            self.fds.push((self.tokens.len(), fd));
        }
        self.tokens.push(Token::Op(op));
        self.at += len;
    }

    /// Any other character: part of the word.
    fn plain(&mut self, ch: char) {
        self.word.push(ch);
        self.in_word = true;
        self.at += 1;
    }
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
