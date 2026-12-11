//! Lightweight syntax coloring for code blocks and diffs.
//!
//! This is intentionally small and dependency-free. It is not a parser; it
//! recognizes common language labels/extensions and colors comments, strings,
//! numbers, and a compact keyword set. Unknown / unlabeled fences return
//! `None`, and callers render plain dim text.

use std::path::Path;

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};

use crate::theme::theme;

#[derive(Clone, Copy)]
enum Lang {
    Bash,
    Json,
    Markdown,
    Python,
    Rust,
    Sql,
    Toml,
    TypeScript,
    Yaml,
}

fn keyword_style() -> Style {
    Style::new()
        .fg(theme().syn_keyword)
        .add_modifier(Modifier::BOLD)
}

fn string_style() -> Style {
    Style::new().fg(theme().syn_string)
}

fn comment_style() -> Style {
    Style::new().fg(theme().syn_comment)
}

fn number_style() -> Style {
    Style::new().fg(theme().syn_number)
}

fn punct_style() -> Style {
    Style::new().fg(theme().syn_punct)
}

/// Markdown headings in a highlighted fence read as keywords.
fn heading_style() -> Style {
    keyword_style()
}

pub(crate) fn highlight(code: &str, lang: Option<&str>) -> Option<Vec<Line<'static>>> {
    let lang = lang.and_then(lang_from_label)?;
    Some(
        lines_with_endings(code)
            .map(|line| Line::from(highlight_line(line, lang)))
            .collect(),
    )
}

pub(crate) fn highlight_per_line_for_path(
    code: &str,
    path: &Path,
) -> Option<Vec<Vec<Span<'static>>>> {
    let ext = path.extension()?.to_str()?;
    let lang = lang_from_label(ext)?;
    Some(
        lines_with_endings(code)
            .map(|line| highlight_line(line, lang))
            .collect(),
    )
}

fn lines_with_endings(code: &str) -> impl Iterator<Item = &str> {
    code.split_inclusive('\n')
        .map(|line| line.trim_end_matches('\n'))
}

fn lang_from_label(label: &str) -> Option<Lang> {
    match label.trim().to_ascii_lowercase().as_str() {
        "bash" | "fish" | "sh" | "shell" | "zsh" => Some(Lang::Bash),
        "json" | "jsonc" => Some(Lang::Json),
        "markdown" | "md" => Some(Lang::Markdown),
        "py" | "python" => Some(Lang::Python),
        "rs" | "rust" => Some(Lang::Rust),
        "sql" => Some(Lang::Sql),
        "toml" => Some(Lang::Toml),
        "js" | "jsx" | "ts" | "tsx" | "javascript" | "typescript" => Some(Lang::TypeScript),
        "yaml" | "yml" => Some(Lang::Yaml),
        _ => None,
    }
}

fn highlight_line(line: &str, lang: Lang) -> Vec<Span<'static>> {
    match lang {
        Lang::Markdown if line.trim_start().starts_with('#') => {
            vec![Span::styled(line.to_string(), heading_style())]
        }
        Lang::Json | Lang::Toml | Lang::Yaml => highlight_data_line(line, lang),
        _ => highlight_code_line(line, lang),
    }
}

fn highlight_data_line(line: &str, lang: Lang) -> Vec<Span<'static>> {
    let trimmed = line.trim_start();
    if matches!(lang, Lang::Yaml | Lang::Toml) && trimmed.starts_with('#') {
        return vec![Span::styled(line.to_string(), comment_style())];
    }
    highlight_code_line(line, lang)
}

fn highlight_code_line(line: &str, lang: Lang) -> Vec<Span<'static>> {
    let comment_at = comment_start(line, lang);
    let (body, comment) = match comment_at {
        Some(idx) => line.split_at(idx),
        None => (line, ""),
    };

    let mut spans = tokenize_body(body, lang);
    if !comment.is_empty() {
        spans.push(Span::styled(comment.to_string(), comment_style()));
    }
    spans
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn comment_start(line: &str, lang: Lang) -> Option<usize> {
    let marker = match lang {
        Lang::Bash | Lang::Python | Lang::Yaml | Lang::Toml => "#",
        Lang::Rust | Lang::TypeScript => "//",
        Lang::Sql => "--",
        Lang::Json | Lang::Markdown => return None,
    };

    let mut quote: Option<char> = None;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if quote.is_some() && ch == '\\' {
            escaped = true;
            continue;
        }
        if matches!(ch, '"' | '\'') {
            quote = match quote {
                Some(q) if q == ch => None,
                None => Some(ch),
                other => other,
            };
            continue;
        }
        if quote.is_none() && line[idx..].starts_with(marker) {
            return Some(idx);
        }
    }
    None
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn tokenize_body(body: &str, lang: Lang) -> Vec<Span<'static>> {
    let mut spans = Vec::new();
    let mut chars = body.char_indices().peekable();
    let mut plain_start = 0;

    while let Some((idx, ch)) = chars.next() {
        if matches!(ch, '"' | '\'') {
            push_plain(&mut spans, body, plain_start, idx);
            let end = quoted_end(body, idx, ch);
            spans.push(Span::styled(body[idx..end].to_string(), string_style()));
            plain_start = end;
            while chars.peek().is_some_and(|(next, _)| *next < end) {
                chars.next();
            }
            continue;
        }

        if ch.is_ascii_digit() {
            push_plain(&mut spans, body, plain_start, idx);
            let end = token_end(body, idx, |c| {
                c.is_ascii_alphanumeric() || matches!(c, '.' | '_')
            });
            spans.push(Span::styled(body[idx..end].to_string(), number_style()));
            plain_start = end;
            while chars.peek().is_some_and(|(next, _)| *next < end) {
                chars.next();
            }
            continue;
        }

        if is_ident_start(ch) {
            let end = token_end(body, idx, is_ident_continue);
            let word = &body[idx..end];
            if is_keyword(word, lang) {
                push_plain(&mut spans, body, plain_start, idx);
                spans.push(Span::styled(word.to_string(), keyword_style()));
                plain_start = end;
            }
            while chars.peek().is_some_and(|(next, _)| *next < end) {
                chars.next();
            }
            continue;
        }

        if matches!(
            ch,
            '{' | '}' | '[' | ']' | '(' | ')' | ':' | '=' | ',' | ';'
        ) {
            push_plain(&mut spans, body, plain_start, idx);
            let end = idx + ch.len_utf8();
            spans.push(Span::styled(ch.to_string(), punct_style()));
            plain_start = end;
        }
    }

    push_plain(&mut spans, body, plain_start, body.len());
    spans
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn push_plain(spans: &mut Vec<Span<'static>>, s: &str, start: usize, end: usize) {
    if start < end {
        spans.push(Span::raw(s[start..end].to_string()));
    }
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn quoted_end(s: &str, start: usize, quote: char) -> usize {
    let mut escaped = false;
    for (idx, ch) in s[start + quote.len_utf8()..].char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if ch == quote {
            return start + quote.len_utf8() + idx + quote.len_utf8();
        }
    }
    s.len()
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn token_end(s: &str, start: usize, keep: impl Fn(char) -> bool) -> usize {
    for (offset, ch) in s[start..].char_indices() {
        if offset > 0 && !keep(ch) {
            return start + offset;
        }
    }
    s.len()
}

fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphabetic()
}

fn is_ident_continue(ch: char) -> bool {
    ch == '_' || ch == '-' || ch.is_ascii_alphanumeric()
}

#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn is_keyword(word: &str, lang: Lang) -> bool {
    match lang {
        Lang::Bash => matches!(
            word,
            "case"
                | "do"
                | "done"
                | "elif"
                | "else"
                | "esac"
                | "fi"
                | "for"
                | "function"
                | "if"
                | "in"
                | "then"
                | "while"
        ),
        Lang::Json => matches!(word, "false" | "null" | "true"),
        Lang::Markdown => false,
        Lang::Python => matches!(
            word,
            "and"
                | "as"
                | "async"
                | "await"
                | "class"
                | "def"
                | "elif"
                | "else"
                | "except"
                | "False"
                | "finally"
                | "for"
                | "from"
                | "if"
                | "import"
                | "in"
                | "is"
                | "None"
                | "not"
                | "or"
                | "pass"
                | "raise"
                | "return"
                | "True"
                | "try"
                | "while"
                | "with"
                | "yield"
        ),
        Lang::Rust => matches!(
            word,
            "as" | "async"
                | "await"
                | "const"
                | "crate"
                | "dyn"
                | "else"
                | "enum"
                | "false"
                | "fn"
                | "for"
                | "if"
                | "impl"
                | "in"
                | "let"
                | "match"
                | "mod"
                | "move"
                | "mut"
                | "pub"
                | "ref"
                | "return"
                | "self"
                | "Self"
                | "static"
                | "struct"
                | "super"
                | "trait"
                | "true"
                | "type"
                | "use"
                | "where"
                | "while"
        ),
        Lang::Sql => matches!(
            word.to_ascii_uppercase().as_str(),
            "AND"
                | "AS"
                | "BY"
                | "DELETE"
                | "FROM"
                | "GROUP"
                | "INSERT"
                | "INTO"
                | "JOIN"
                | "LEFT"
                | "LIMIT"
                | "NOT"
                | "NULL"
                | "ON"
                | "OR"
                | "ORDER"
                | "RIGHT"
                | "SELECT"
                | "SET"
                | "UPDATE"
                | "VALUES"
                | "WHERE"
        ),
        Lang::Toml | Lang::Yaml => matches!(word, "false" | "null" | "true"),
        Lang::TypeScript => matches!(
            word,
            "async"
                | "await"
                | "break"
                | "case"
                | "catch"
                | "class"
                | "const"
                | "continue"
                | "default"
                | "else"
                | "export"
                | "extends"
                | "false"
                | "finally"
                | "for"
                | "from"
                | "function"
                | "if"
                | "import"
                | "interface"
                | "let"
                | "new"
                | "null"
                | "return"
                | "throw"
                | "true"
                | "try"
                | "type"
                | "undefined"
                | "while"
        ),
    }
}
