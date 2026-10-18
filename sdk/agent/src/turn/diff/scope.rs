//! The definition a hunk sits in, for its header (`⋯ fn client · lines
//! 38–43`, design spec §9.7). A language-blind heuristic: the nearest line at
//! or above the hunk's first line that opens a definition (`fn`, `def`,
//! `class`, `impl` …) and is indented less than everything between it and
//! the hunk, so a function that already ended is never named.

/// Words that open a definition; the header shows the word and the name.
const OPENERS: [&str; 12] = [
    "fn",
    "func",
    "def",
    "function",
    "class",
    "struct",
    "enum",
    "trait",
    "impl",
    "mod",
    "interface",
    "module",
];

/// Words that may come before an opener (`pub(crate) async fn`).
const MODIFIERS: [&str; 13] = [
    "pub",
    "export",
    "default",
    "async",
    "unsafe",
    "extern",
    "static",
    "const",
    "public",
    "private",
    "protected",
    "abstract",
    "final",
];

/// The definition enclosing `lines[at]` (0-based), as `fn client`.
pub(super) fn enclosing(lines: &[&str], at: usize) -> Option<String> {
    let mut indent = usize::MAX;
    for index in (0..=at.min(lines.len().checked_sub(1)?)).rev() {
        let line = lines[index];
        if line.trim().is_empty() {
            continue;
        }
        let own = line.len() - line.trim_start().len();
        if index == at || own < indent {
            if let Some(name) = definition(line) {
                return Some(name);
            }
        }
        indent = indent.min(own);
        if indent == 0 && index != at {
            return None;
        }
    }
    None
}

/// `line`'s opener and name, if it opens a definition.
fn definition(line: &str) -> Option<String> {
    let mut rest = line.trim_start();
    loop {
        let word = leading_word(rest);
        if MODIFIERS.contains(&word) {
            rest = skip_group(rest[word.len()..].trim_start(), '(', ')').trim_start();
            continue;
        }
        if !OPENERS.contains(&word) {
            return None;
        }
        let tail = &rest[word.len()..];
        let after = skip_group(tail.trim_start(), '<', '>').trim_start();
        let after = skip_group(after, '(', ')').trim_start();
        let name = leading_word(after);
        let separated = tail.starts_with(|ch: char| ch.is_whitespace() || ch == '<');
        return (separated && !name.is_empty()).then(|| format!("{word} {name}"));
    }
}

fn leading_word(text: &str) -> &str {
    let end = text
        .find(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '$'))
        .unwrap_or(text.len());
    &text[..end]
}

/// `text` after a leading `open … close` group (`(crate)`, `<T>`, a Go
/// receiver), or `text` itself.
fn skip_group(text: &str, open: char, close: char) -> &str {
    if !text.starts_with(open) {
        return text;
    }
    let mut depth = 0usize;
    for (at, ch) in text.char_indices() {
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return &text[at + ch.len_utf8()..];
            }
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn definitions_are_named_by_opener_and_name() {
        for (line, name) in [
            (
                "pub(crate) fn client(cfg: &Config) -> Result<Client> {",
                "fn client",
            ),
            ("    async def fetch(self):", "def fetch"),
            ("export default function render() {", "function render"),
            ("impl<T: Send> Queue<T> {", "impl Queue"),
            ("func (s *Server) Serve() error {", "func Serve"),
            ("pub const fn new() -> Self {", "fn new"),
            ("class Parser:", "class Parser"),
        ] {
            assert_eq!(definition(line).as_deref(), Some(name), "{line}");
        }
        for line in [
            "let timeout = 30;",
            "pub const LIMIT: u64 = 5;",
            "fn(x)",
            "classify(x)",
        ] {
            assert_eq!(definition(line), None, "{line}");
        }
    }

    #[test]
    fn the_hunk_is_named_by_the_definition_it_sits_in() {
        let lines = [
            "impl Client {",
            "    fn a() {",
            "        one();",
            "    }",
            "",
            "    fn b() {",
            "        two();",
            "    }",
            "}",
            "const X: u8 = 1;",
        ];
        // Inside `b`, and on `b`'s own first line.
        assert_eq!(enclosing(&lines, 6).as_deref(), Some("fn b"));
        assert_eq!(enclosing(&lines, 5).as_deref(), Some("fn b"));
        // Between two methods: `a` has ended, so the impl.
        assert_eq!(enclosing(&lines, 4).as_deref(), Some("impl Client"));
        assert_eq!(enclosing(&lines, 3).as_deref(), Some("impl Client"));
        // At the top level, after the impl: nothing encloses it.
        assert_eq!(enclosing(&lines, 9), None);
        assert_eq!(enclosing(&[], 0), None);
    }
}
