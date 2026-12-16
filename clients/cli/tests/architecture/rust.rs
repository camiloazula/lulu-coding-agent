//! A small Rust scanner over bytes: comments and literals blanked, items, brackets and words.

// ---------------------------------------------------------------------------
// A small Rust scanner: enough to find items, never a parser.
// ---------------------------------------------------------------------------

/// `source` with the contents of comments and string and char literals
/// replaced by spaces (newlines kept), so offsets and lines still match.
pub(super) fn blank_comments_and_literals(source: &str) -> Vec<u8> {
    let bytes = source.as_bytes();
    let mut code = bytes.to_vec();
    let blank = |code: &mut Vec<u8>, from: usize, to: usize| {
        for byte in &mut code[from..to.min(bytes.len())] {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    };
    let mut i = 0;
    while i < bytes.len() {
        let prev_is_ident = i > 0 && is_ident(bytes[i - 1]);
        match bytes[i] {
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                let end = bytes[i..]
                    .iter()
                    .position(|next_byte| *next_byte == b'\n')
                    .map_or(bytes.len(), |n| i + n);
                blank(&mut code, i, end);
                i = end;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                let mut depth = 0usize;
                let mut j = i;
                while j < bytes.len() {
                    if bytes[j..].starts_with(b"/*") {
                        depth += 1;
                        j += 2;
                    } else if bytes[j..].starts_with(b"*/") {
                        depth -= 1;
                        j += 2;
                        if depth == 0 {
                            break;
                        }
                    } else {
                        j += 1;
                    }
                }
                blank(&mut code, i, j);
                i = j;
            }
            b'"' => {
                let end = string_end(bytes, i + 1);
                blank(&mut code, i + 1, end - 1);
                i = end;
            }
            b'\'' => match char_literal_end(bytes, i) {
                Some(end) => {
                    blank(&mut code, i + 1, end - 1);
                    i = end;
                }
                None => i += 1, // a lifetime or a label
            },
            b'r' | b'b' | b'c' if !prev_is_ident => {
                let mut j = i;
                if matches!(bytes[j], b'b' | b'c') {
                    j += 1;
                }
                if bytes.get(j) == Some(&b'r') {
                    j += 1;
                    let hashes = bytes[j..]
                        .iter()
                        .take_while(|next_byte| **next_byte == b'#')
                        .count();
                    j += hashes;
                    if bytes.get(j) == Some(&b'"') {
                        let mut terminator = vec![b'"'];
                        terminator.extend(std::iter::repeat_n(b'#', hashes));
                        let end = bytes[j + 1..]
                            .windows(terminator.len())
                            .position(|window| window == terminator.as_slice())
                            .map_or(bytes.len(), |n| j + 1 + n);
                        blank(&mut code, j + 1, end);
                        i = end + terminator.len();
                        continue;
                    }
                } else if j > i && matches!(bytes.get(j), Some(b'"' | b'\'')) {
                    i = j; // `b"..."`, `c"..."`, `b'x'`: scan the literal itself
                    continue;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    code
}

/// The offset just past the `"` closing a string whose contents start at `from`.
fn string_end(bytes: &[u8], from: usize) -> usize {
    let mut i = from;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

/// The offset just past a char literal opening at `open`, or `None` for a
/// lifetime.
fn char_literal_end(bytes: &[u8], open: usize) -> Option<usize> {
    if bytes.get(open + 1) == Some(&b'\\') {
        let close = bytes[open + 3..].iter().position(|byte| *byte == b'\'')?;
        return Some(open + 3 + close + 1);
    }
    let first = *bytes.get(open + 1)?;
    let width = match first {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        _ => 4,
    };
    (bytes.get(open + 1 + width) == Some(&b'\'')).then_some(open + 2 + width)
}

/// Where the item after its attributes (from `from`) ends: after its body's
/// closing `}`, after its `;`, or at the `,` or `}` that ends a field,
/// variant or arm.
pub(super) fn item_end(code: &[u8], from: usize) -> usize {
    let mut depth = 0usize;
    let mut i = from;
    while i < code.len() {
        match code[i] {
            b'(' | b'[' => depth += 1,
            b')' | b']' => depth = depth.saturating_sub(1),
            b';' if depth == 0 => return i + 1,
            b',' if depth == 0 => return i,
            b'}' if depth == 0 => return i,
            b'{' if depth == 0 => return matching_close(code, i) + 1,
            _ => {}
        }
        i += 1;
    }
    code.len()
}

/// The offset of the `}` matching the `{` at `open`.
pub(super) fn matching_close(code: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    for (i, byte) in code.iter().enumerate().skip(open) {
        match byte {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    code.len().saturating_sub(1)
}

/// The offset just past a balanced `<...>` opening at `open`; `->` inside
/// (as in `F: Fn() -> T`) doesn't close it.
pub(super) fn skip_generics(code: &[u8], open: usize) -> usize {
    let mut depth = 0usize;
    let mut i = open;
    while i < code.len() {
        match code[i] {
            b'-' if code.get(i + 1) == Some(&b'>') => i += 1,
            b'<' => depth += 1,
            b'>' => {
                depth -= 1;
                if depth == 0 {
                    return i + 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    code.len()
}

/// Matches `tokens` at `at`, allowing whitespace before each; returns the
/// offset just past the last one.
pub(super) fn match_tokens(code: &[u8], at: usize, tokens: &[&str]) -> Option<usize> {
    let mut i = at;
    for (n, token) in tokens.iter().enumerate() {
        if n > 0 {
            i = skip_whitespace(code, i);
        }
        if !code[i..].starts_with(token.as_bytes()) {
            return None;
        }
        i += token.len();
    }
    Some(i)
}

/// Offsets where `word` stands as a whole identifier.
pub(super) fn word_offsets(code: &[u8], word: &[u8]) -> Vec<usize> {
    (0..code.len())
        .filter(|i| (*i == 0 || !is_ident(code[i - 1])) && starts_word(code, *i, word))
        .collect()
}

pub(super) fn starts_word(code: &[u8], at: usize, word: &[u8]) -> bool {
    code[at.min(code.len())..].starts_with(word)
        && code
            .get(at + word.len())
            .is_none_or(|byte| !is_ident(*byte))
}

pub(super) fn skip_whitespace(code: &[u8], mut at: usize) -> usize {
    while at < code.len() && code[at].is_ascii_whitespace() {
        at += 1;
    }
    at
}

pub(super) fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}
