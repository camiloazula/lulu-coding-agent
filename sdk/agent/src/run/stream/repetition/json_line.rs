//! Whether the line being streamed really is JSON, so far: the test that
//! exempts a minified array or object from the search for a repeating unit.
//!
//! JSON repeats for good reasons (an array of equal records, a tool call
//! written as text whose file is one escaped line), and a line that merely
//! opens with `{` or `[` is not that: `[Let me check this again. [Let me
//! check this again.` is a loop. The line is read as JSON when it is a valid
//! prefix of one JSON value in its tokens and its brackets: every string
//! closes the way JSON strings do, every bare token is a number or `true`,
//! `false`, `null`, `NaN`, `Infinity` or `-Infinity` (the last three are what
//! the encoders of Python and JavaScript write for a float), the brackets nest
//! and close in order, and nothing but space follows the value once it closes.
//! (Where the commas and colons stand is not read: a loop is words, and a word
//! outside a string is not JSON.)
//!
//! Only that is read. Other one-line data that opens with `[` or `{` is
//! searched like prose: a Python repr (`'` quotes, `True`, `None`), a Rust
//! `Debug` print, a JavaScript literal with bare keys, JSON with comments, two
//! objects glued together, a value nested more than 64 deep, a number of more
//! than 40 characters.

/// Brackets open at once past which a line is not read as JSON.
const MAX_DEPTH: usize = 64;

/// The longest bare token (a number) that is read as one.
const MAX_TOKEN: usize = 40;

/// What the line streamed so far says, as JSON.
#[derive(Default)]
pub(super) struct JsonLine {
    /// The brackets that are open, innermost last.
    open: Vec<char>,
    started: bool,
    in_string: bool,
    escaped: bool,
    /// The value has closed: only space may follow.
    done: bool,
    broken: bool,
    /// The bare token being read (a number, `true`, `false`, `null`).
    token: String,
}

impl JsonLine {
    /// Take the next character of the line.
    pub(super) fn feed(&mut self, ch: char) {
        if self.broken || self.done && ch.is_whitespace() {
            return;
        }
        if self.in_string {
            match (self.escaped, ch) {
                (true, _) => self.escaped = false,
                (false, '\\') => self.escaped = true,
                (false, '"') => self.in_string = false,
                _ => {}
            }
            return;
        }
        if !self.started && !ch.is_whitespace() {
            self.started = true;
            if !matches!(ch, '{' | '[') {
                self.broken = true;
                return;
            }
        }
        match ch {
            '{' | '[' | '"' => {
                self.end_token();
                self.broken |= self.done;
                if ch == '"' {
                    self.in_string = true;
                } else if self.open.len() >= MAX_DEPTH {
                    self.broken = true;
                } else {
                    self.open.push(ch);
                }
            }
            '}' | ']' => {
                self.end_token();
                let opener = if ch == '}' { '{' } else { '[' };
                if self.open.pop() == Some(opener) {
                    self.done = self.open.is_empty();
                } else {
                    self.broken = true;
                }
            }
            ',' | ':' => {
                self.end_token();
                self.broken |= self.open.is_empty();
            }
            _ if ch.is_whitespace() => self.end_token(),
            _ => {
                self.broken |= self.done || self.token.len() >= MAX_TOKEN;
                self.token.push(ch);
            }
        }
    }

    /// Whether the line so far is the start of one JSON value (or all of it).
    pub(super) fn is_json(&self) -> bool {
        self.started && !self.broken && (self.token.is_empty() || token_so_far(&self.token))
    }

    /// A bare token ends: it must be a whole one.
    fn end_token(&mut self) {
        if !self.token.is_empty() {
            self.broken |= !token_whole(&self.token);
            self.token.clear();
        }
    }
}

/// Whether `token` is a number's characters.
fn number(token: &str) -> bool {
    token
        .chars()
        .all(|ch| ch.is_ascii_digit() || matches!(ch, '+' | '-' | '.' | 'e' | 'E'))
}

/// The bare words a value may be: JSON's own, and the three that the
/// encoders of Python, JavaScript and others write for a float.
const KEYWORDS: [&str; 6] = ["true", "false", "null", "NaN", "Infinity", "-Infinity"];

/// Whether `token` is a whole token of JSON: a number, or a keyword.
fn token_whole(token: &str) -> bool {
    number(token) || KEYWORDS.contains(&token)
}

/// Whether `token`, still being streamed, can still become one.
fn token_so_far(token: &str) -> bool {
    number(token) || KEYWORDS.iter().any(|word| word.starts_with(token))
}
