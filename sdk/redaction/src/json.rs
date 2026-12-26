//! The scrub of a text that begins with JSON objects or arrays, such as a
//! tool result, one with a note after it, or a log of one document a line.
//! Each must be followed by a line end or the end of the text; what follows
//! the last of them is scrubbed as plain text.
//!
//! In the text of such a document a line end is the two characters `\n` and
//! not white space, so a plain scan reads a value on into the next line, masks
//! it and fuses the two. Here each string is decoded and scrubbed as the text
//! it stands for (one that is itself a JSON document is read the same way),
//! and written back encoded only when something in it was taken out. Every
//! other byte of the document stays as it was: its layout, its key order, a
//! key written twice and the spelling of a number.
//!
//! A string alone has lost the name that made it a secret
//! (`"password": "…"`), so a value under a key is read with its key first.
//! And a secret may be seen only across strings (a private key split over an
//! array, a secret access key after its id), so the whole text is read for
//! those shapes before any string is (`spans::scrub_across_strings`).

use std::ops::Range;

use serde_json::Value;

use crate::marks::mark;
use crate::spans::{self, Matched};

/// The shortest string that can hold anything scrubbed (`a@b.io`): most keys
/// and many values are shorter, and are not scanned.
const SHORTEST_FINDING: usize = 6;

/// The shortest number scrubbed with no key to name it: a payment card's
/// digits, the one thing the guard finds in a bare number.
const MIN_CARD_DIGITS: usize = 13;

/// Scrub `text`, `nesting` strings deep, as the documents it begins with and
/// the plain text after them. Returns `false`, with the text left for a plain
/// scan, when it does not begin with one.
pub(crate) fn scrub(text: &mut String, matched: &mut Matched, nesting: u8) -> bool {
    let mut end = documents_end(text);
    if end == 0 {
        return false;
    }
    if spans::scrub_across_strings(text, matched) {
        // The marks just put in have moved what follows them.
        end = documents_end(text);
    }
    let mut rest = text.split_off(end);
    let mut rewrite = Rewrite {
        text,
        nesting,
        scrubbed: String::new(),
        copied: 0,
    };
    if rewrite.tokens(matched).is_none() {
        text.push_str(&rest);
        return false;
    }
    if let Some(scrubbed) = rewrite.finish() {
        *text = scrubbed;
    }
    spans::scrub_plain(&mut rest, matched);
    text.push_str(&rest);
    true
}

/// Where the documents that begin `text` end: a run of JSON objects and
/// arrays, each followed by a line end or the end of the text. 0 if it does
/// not begin with one.
fn documents_end(text: &str) -> usize {
    let mut values = serde_json::Deserializer::from_str(text).into_iter::<Value>();
    let mut end = 0;
    while text[end..].trim_start().starts_with(['{', '[']) && matches!(values.next(), Some(Ok(_))) {
        let after = values.byte_offset();
        let line = text[after..].trim_start_matches([' ', '\t', '\r']);
        if !line.is_empty() && !line.starts_with('\n') {
            break;
        }
        end = after;
    }
    end
}

/// A run of documents being rewritten: `scrubbed` holds `text` up to
/// `copied`, with each changed token replaced.
struct Rewrite<'text> {
    text: &'text str,
    nesting: u8,
    scrubbed: String,
    copied: usize,
}

impl Rewrite<'_> {
    /// Scrub each string and number of the documents, in one pass over their
    /// bytes. `None` if a string cannot be decoded.
    fn tokens(&mut self, matched: &mut Matched) -> Option<()> {
        let bytes = self.text.as_bytes();
        // Where the key of the value that comes next begins.
        let mut key_at = None;
        let mut at = 0;
        while let Some(&byte) = bytes.get(at) {
            let end = match byte {
                b'"' => string_end(bytes, at),
                b'-' | b'0'..=b'9' => number_end(bytes, at),
                _ => {
                    // An object, an array, `true`, `false` or `null` is the
                    // key's value instead.
                    if matches!(byte, b'{' | b'[' | b't' | b'f' | b'n') {
                        key_at = None;
                    }
                    at += 1;
                    continue;
                }
            };
            if byte == b'"' && is_followed_by_colon(bytes, end) {
                let key = serde_json::from_str(&self.text[at..end]).ok()?;
                self.leaf(at..end, key, matched);
                key_at = Some(at);
            } else {
                self.value(at..end, key_at.take(), matched)?;
            }
            at = end;
        }
        Some(())
    }

    /// Scrub the string or number at `token`, the value of the key that
    /// begins at `key_at`.
    fn value(
        &mut self,
        token: Range<usize>,
        key_at: Option<usize>,
        matched: &mut Matched,
    ) -> Option<()> {
        let raw = &self.text[token.clone()];
        let quote = usize::from(raw.starts_with('"'));
        let decoded = if quote == 1 {
            serde_json::from_str::<String>(raw).ok()?
        } else {
            raw.to_owned()
        };
        // The guard reads no quoted phrase as a secret. The token is judged as
        // written: a line end or tab that is escaped does not make a phrase.
        let named = decoded.len() >= SHORTEST_FINDING && !raw.contains(' ');
        if let Some(key_at) = key_at.filter(|_| named) {
            let assignment = &self.text[key_at..token.end];
            let value = token.start - key_at + quote..token.end - key_at - quote;
            if let Some(rule) = spans::named_secret(assignment, &value) {
                matched.add(rule);
                self.replace(token, &mark(rule.name()));
                return Some(());
            }
        }
        if quote == 1 || raw.len() >= MIN_CARD_DIGITS {
            self.leaf(token, decoded, matched);
        }
        Some(())
    }

    /// Scrub `decoded`, the text of the token at `token`, as a text of its
    /// own.
    fn leaf(&mut self, token: Range<usize>, mut decoded: String, matched: &mut Matched) {
        if decoded.len() < SHORTEST_FINDING {
            return;
        }
        let mut found = Matched::default();
        spans::scrub(&mut decoded, &mut found, self.nesting + 1);
        if !found.is_empty() {
            self.replace(token, &decoded);
            matched.merge(found);
        }
    }

    /// Put `string`, encoded, where the token at `token` was.
    fn replace(&mut self, token: Range<usize>, string: &str) {
        self.scrubbed.push_str(&self.text[self.copied..token.start]);
        self.scrubbed.push_str(&Value::from(string).to_string());
        self.copied = token.end;
    }

    /// The rewritten documents, or `None` if nothing in them changed.
    fn finish(mut self) -> Option<String> {
        if self.copied == 0 {
            return None;
        }
        self.scrubbed.push_str(&self.text[self.copied..]);
        Some(self.scrubbed)
    }
}

/// The byte after the string that opens at `at`.
fn string_end(bytes: &[u8], at: usize) -> usize {
    let mut end = at + 1;
    while let Some(&byte) = bytes.get(end) {
        match byte {
            b'\\' => end += 2,
            b'"' => return end + 1,
            _ => end += 1,
        }
    }
    bytes.len()
}

/// The byte after the number that begins at `at`.
fn number_end(bytes: &[u8], at: usize) -> usize {
    bytes[at..]
        .iter()
        .position(|byte| !matches!(byte, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'))
        .map_or(bytes.len(), |length| at + length)
}

fn is_followed_by_colon(bytes: &[u8], from: usize) -> bool {
    bytes
        .get(from..)
        .and_then(|rest| rest.iter().find(|byte| !byte.is_ascii_whitespace()))
        == Some(&b':')
}

#[cfg(test)]
mod tests;
