//! Reading Markdown line by line: prose, links and their targets, headings and slugs, citations.

use super::*;

/// `text`'s lines with their numbers (from 1), without the lines of a fenced
/// code block or its fences. A fence is three or more backticks or tildes; it
/// closes on a line of the same character, at least as long, and nothing else.
pub(super) fn prose_lines(text: &str) -> Vec<(usize, &str)> {
    let mut lines = Vec::new();
    let mut open: Option<(char, usize)> = None;
    for (index, line) in text.lines().enumerate() {
        let number = index + 1;
        let trimmed = line.trim_start();
        let marker = trimmed.chars().next().filter(|ch| matches!(ch, '`' | '~'));
        let run = marker.map_or(0, |opening| {
            trimmed.chars().take_while(|ch| *ch == opening).count()
        });
        match (open, marker) {
            (Some((fence, length)), Some(opening)) if opening == fence && run >= length => {
                if trimmed[run..].trim().is_empty() {
                    open = None;
                }
            }
            (Some(_), _) => {}
            (None, Some(opening))
                if run >= 3 && !(opening == '`' && trimmed[run..].contains('`')) =>
            {
                open = Some((opening, run));
            }
            _ => lines.push((number, line)),
        }
    }
    lines
}

/// `line` with each inline code span emptied: a span opens on a run of
/// backticks and closes on the next run of the same length.
fn without_code_spans(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'`' {
            let next = line[at..]
                .find('`')
                .map_or(bytes.len(), |offset| at + offset);
            out.push_str(&line[at..next]);
            at = next;
            continue;
        }
        let length = bytes[at..].iter().take_while(|byte| **byte == b'`').count();
        let after = at + length;
        let mut search = after;
        let mut close = None;
        while let Some(offset) = line[search..].find('`') {
            let start = search + offset;
            let run = bytes[start..]
                .iter()
                .take_while(|byte| **byte == b'`')
                .count();
            if run == length {
                close = Some(start + run);
                break;
            }
            search = start + run;
        }
        if let Some(end) = close {
            at = end;
        } else {
            out.push_str(&line[at..after]);
            at = after;
        }
    }
    out
}

/// The targets a prose line points at: inline links, a reference definition,
/// and the `src` / `href` of an `<img>` or `<a>`.
pub(super) fn link_targets(line: &str) -> Vec<String> {
    let line = without_code_spans(line);
    let mut targets = Vec::new();
    for (open, _) in line.match_indices("](") {
        if let Some(target) = inline_destination(&line[open + 2..]) {
            targets.push(target);
        }
    }
    if let Some(target) = definition_destination(&line) {
        targets.push(target);
    }
    for tag in html_tags(&line, &["<img", "<a"]) {
        for attribute in ["src=\"", "href=\""] {
            if let Some(value) = attribute_value(tag, attribute) {
                targets.push(value.to_string());
            }
        }
    }
    targets
}

/// The destination of an inline link, given the text after `](`: a bare
/// word or one in `<>`, then an optional `"title"`, then `)`. Anything else is
/// not a link.
fn inline_destination(rest: &str) -> Option<String> {
    let rest = rest.trim_start();
    let (destination, after) = if let Some(inner) = rest.strip_prefix('<') {
        let end = inner.find('>')?;
        (&inner[..end], &inner[end + 1..])
    } else {
        let end = rest
            .find(|ch: char| ch.is_whitespace() || ch == ')')
            .unwrap_or(rest.len());
        (&rest[..end], &rest[end..])
    };
    let mut after = after.trim_start();
    if let Some(title) = after.strip_prefix('"') {
        after = title[title.find('"')? + 1..].trim_start();
    }
    after.starts_with(')').then(|| destination.to_string())
}

/// The destination of a reference definition (`[label]: target`), if the line
/// is one. A footnote (`[^1]: text`) is not.
fn definition_destination(line: &str) -> Option<String> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = line.trim_start_matches(' ').strip_prefix('[')?;
    let end = rest.find(']')?;
    let label = &rest[..end];
    if label.is_empty() || label.starts_with('^') {
        return None;
    }
    let target = rest[end + 1..]
        .strip_prefix(':')?
        .split_whitespace()
        .next()?;
    Some(target.trim_matches(['<', '>']).to_string())
}

/// The text of each `<name ...>` tag in `line` for the opening `names`
/// (`"<img"`, `"<a"`), from the name to the closing `>`.
fn html_tags<'a>(line: &'a str, names: &[&str]) -> Vec<&'a str> {
    let mut tags = Vec::new();
    for name in names {
        for (start, _) in line.match_indices(name) {
            let rest = &line[start..];
            let after_name = &rest[name.len()..];
            if !after_name.starts_with(char::is_whitespace) {
                continue;
            }
            tags.push(&rest[..rest.find('>').unwrap_or(rest.len())]);
        }
    }
    tags
}

/// The value of `attribute` (given with its `="`) in `tag`.
fn attribute_value<'a>(tag: &'a str, attribute: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(offset) = tag[from..].find(attribute) {
        let start = from + offset;
        let after = start + attribute.len();
        // A whole attribute name, not the tail of `data-src`.
        let whole = tag[..start]
            .chars()
            .next_back()
            .is_none_or(char::is_whitespace);
        if whole {
            return tag[after..].find('"').map(|end| &tag[after..after + end]);
        }
        from = after;
    }
    None
}

/// `text` as plain words: a link or image keeps its label, an HTML tag goes.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(['[', '<']) {
        out.push_str(&rest[..at]);
        let here = &rest[at..];
        rest = &here[1..];
        if here.starts_with('<') {
            if let Some(end) = here.find('>') {
                rest = &here[end + 1..];
            } else {
                out.push('<');
            }
        } else if let Some(label_end) = here.find(']') {
            let after = &here[label_end + 1..];
            let (open, close) = if after.starts_with('(') {
                ('(', ')')
            } else {
                ('[', ']')
            };
            if after.starts_with(open) {
                if let Some(end) = after.find(close) {
                    out.push_str(&here[1..label_end]);
                    rest = &after[end + 1..];
                    continue;
                }
            }
            out.push('[');
        } else {
            out.push('[');
        }
    }
    out.push_str(rest);
    out
}

/// GitHub's anchor for a heading: its words without links and tags, trimmed,
/// lowercased, every character dropped that is not a letter, a digit, `-` or
/// `_` (a space becomes `-`).
pub(super) fn slug(heading: &str) -> String {
    plain(heading)
        .trim()
        .to_lowercase()
        .chars()
        .filter_map(|ch| match ch {
            ' ' => Some('-'),
            '-' | '_' => Some(ch),
            ch if ch.is_alphanumeric() => Some(ch),
            _ => None,
        })
        .collect()
}

/// The text of an ATX heading line (`## Title ##`), if it is one.
pub(super) fn heading_text(line: &str) -> Option<&str> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = line.trim_start_matches(' ');
    let hashes = rest.chars().take_while(|ch| *ch == '#').count();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let text = &rest[hashes..];
    if !text.starts_with(char::is_whitespace) {
        return None;
    }
    let text = text.trim();
    let closed = text.trim_end_matches('#');
    Some(
        if closed.is_empty() || closed.ends_with(char::is_whitespace) {
            closed.trim_end()
        } else {
            text
        },
    )
}

/// A Markdown file's headings and every anchor that reaches into it.
pub(super) struct Page {
    pub(super) headings: Vec<String>,
    pub(super) anchors: HashSet<String>,
}

pub(super) fn page(path: &Path) -> Page {
    let text = read(path);
    let mut headings = Vec::new();
    let mut anchors = HashSet::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (_, line) in prose_lines(&text) {
        if let Some(heading) = heading_text(line) {
            headings.push(heading.to_string());
            let base = slug(heading);
            let count = seen.entry(base.clone()).or_insert(0);
            anchors.insert(if *count == 0 {
                base
            } else {
                format!("{base}-{count}")
            });
            *count += 1;
        }
        for tag in html_tags(line, &["<a"]) {
            for attribute in ["id=\"", "name=\""] {
                if let Some(value) = attribute_value(tag, attribute) {
                    anchors.insert(value.to_lowercase());
                }
            }
        }
    }
    Page { headings, anchors }
}

/// `%20` and its kind, undone.
pub(super) fn percent_decoded(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        let hex = |i: usize| bytes.get(i).and_then(|byte| (*byte as char).to_digit(16));
        if bytes[at] == b'%' {
            if let (Some(high), Some(low)) = (hex(at + 1), hex(at + 2)) {
                out.push(u8::try_from(high * 16 + low).expect("two hex digits fit a byte"));
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Whether `target` names another scheme (`https:`, `mailto:`): not a file here.
pub(super) fn has_scheme(target: &str) -> bool {
    let mut chars = target.chars();
    chars.next().is_some_and(|ch| ch.is_ascii_alphabetic())
        && target.split_once(':').is_some_and(|(scheme, _)| {
            scheme
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '+' | '.' | '-'))
        })
}

/// `#L10` and `#L10-L20`: a line of a file, not a heading.
pub(super) fn is_line_anchor(fragment: &str) -> bool {
    let Some(range) = fragment.strip_prefix('L') else {
        return false;
    };
    let mut ends = range.splitn(2, '-');
    let digits = |text: &str| !text.is_empty() && text.chars().all(|ch| ch.is_ascii_digit());
    ends.next().is_some_and(digits)
        && ends
            .next()
            .is_none_or(|end| digits(end.strip_prefix('L').unwrap_or(end)))
}

/// Skips white space from `at`; the new offset.
fn skip_space(text: &str, at: usize) -> usize {
    at + (text[at..].len() - text[at..].trim_start().len())
}

/// Skips one comment marker (`//`, `///`, `//!`, `#`, `*`) and the space after
/// it, if there is one.
fn skip_marker(text: &str, at: usize) -> usize {
    let rest = &text[at..];
    let marker = if let Some(slashes) = rest.strip_prefix("//") {
        2 + usize::from(slashes.starts_with(['/', '!']))
    } else {
        usize::from(rest.starts_with(['#', '*']))
    };
    skip_space(text, at + marker)
}

/// `§` and a section number (`9`, `9.16`) at `at`: the number and where it ends.
fn section_at(text: &str, at: usize) -> Option<(String, usize)> {
    text[at..].strip_prefix('§')?;
    let start = skip_space(text, at + '§'.len_utf8());
    let bytes = text.as_bytes();
    let digits = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
    };
    let mut end = start + digits(start);
    if end == start {
        return None;
    }
    while bytes.get(end) == Some(&b'.') && digits(end + 1) > 0 {
        end += 1 + digits(end + 1);
    }
    Some((text[start..end].to_string(), end))
}

/// The separator of a list of sections (`,`, `and`, `, and`, `/`) from `at`:
/// where the next section's sign may start.
fn list_separator(text: &str, at: usize) -> Option<usize> {
    let mut at = skip_space(text, at);
    if text[at..].starts_with('/') {
        return Some(skip_marker(text, at + 1));
    }
    let comma = text[at..].starts_with(',');
    if comma {
        at = skip_space(text, at + 1);
    }
    let rest = &text[at..];
    if rest.starts_with("and") && rest[3..].starts_with(char::is_whitespace) {
        at += 3;
    } else if !comma {
        return None;
    }
    Some(skip_marker(text, at))
}

/// Every section of the app's design that `text` cites, with the byte offset of
/// the citation: the file name `app.md`, then (past closing quotes and
/// brackets, white space and one comment marker) `§N` or `§N.M`, then any more
/// sections the list goes on with.
pub(super) fn citations(text: &str) -> Vec<(usize, String)> {
    let name = "app.md";
    let mut found = Vec::new();
    for (start, _) in text.match_indices(name) {
        let after = start + name.len();
        let closed = text[after..].trim_start_matches(['`', ')', ']']);
        let at = after + (text[after..].len() - closed.len());
        let at = skip_marker(text, skip_space(text, at));
        let Some((first, mut end)) = section_at(text, at) else {
            continue;
        };
        found.push((start, first));
        while let Some((next, next_end)) =
            list_separator(text, end).and_then(|from| section_at(text, from))
        {
            found.push((start, next));
            end = next_end;
        }
    }
    found
}

/// Whether `line` opens as a status: `Status:`, `**Status**` or `**Status:**`,
/// in any case, past a quote marker.
pub(super) fn is_status_line(line: &str) -> bool {
    let line = line.trim_start().trim_start_matches('>').trim_start();
    let lower = line.to_lowercase();
    lower.starts_with("status:") || lower.starts_with("**status")
}
