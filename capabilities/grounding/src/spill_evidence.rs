use serde_json::Value;

use super::rules::unread_spill::{MAX_QUOTED_SPANS, MIN_QUOTED_SPAN_CHARS};

/// Text visible in a `read` result. Retains the exact displayed excerpt (which
/// matters when the char clamp starts its tail in the middle of a huge line)
/// plus a line-number-free reconstruction for matching normal multi-line code.
/// An empty vector means the read returned metadata only.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn read_excerpt_evidence(result: &str) -> Option<Vec<String>> {
    let value: Value = serde_json::from_str(result).ok()?;
    let excerpt = value.get("data")?.get("excerpt")?.as_str()?;
    if excerpt.is_empty() {
        return Some(Vec::new());
    }
    let stripped = excerpt
        .lines()
        .filter_map(|line| {
            let (number, content) = line.split_once(": ")?;
            let number = number.trim();
            (!number.is_empty() && number.chars().all(|c| c.is_ascii_digit())).then_some(content)
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut evidence = vec![excerpt.to_string()];
    if !stripped.is_empty() && stripped != excerpt {
        evidence.push(stripped);
    }
    Some(evidence)
}

/// Text a `bash` result showed the model: its `data.output`, plus a copy with
/// line-number prefixes (`grep -n`'s `12:` / `12-`, `cat -n`'s `    12\t`)
/// stripped, so a quote of the underlying line still matches. `None` when the
/// result carries no output, or when it is over `budget`: an offloaded result
/// reached the model only as head + tail, so crediting all of it would
/// overstate what was seen.
pub(super) fn shell_output_evidence(result: &str, budget: usize) -> Option<Vec<String>> {
    if result.chars().count() > budget {
        return None;
    }
    let value: Value = serde_json::from_str(result).ok()?;
    let output = value.get("data")?.get("output")?.as_str()?;
    if output.is_empty() {
        return None;
    }
    let stripped = output
        .lines()
        .map(strip_line_number)
        .collect::<Vec<_>>()
        .join("\n");
    let mut evidence = vec![output.to_string()];
    if stripped != output {
        evidence.push(stripped);
    }
    Some(evidence)
}

/// A shell listing's leading line number and its separator, if any.
fn strip_line_number(line: &str) -> &str {
    let trimmed = line.trim_start_matches(' ');
    let digits = trimmed.bytes().take_while(u8::is_ascii_digit).count();
    if digits == 0 {
        return line;
    }
    match trimmed.as_bytes().get(digits) {
        Some(b':' | b'-' | b'\t') => &trimmed[digits + 1..],
        _ => line,
    }
}

/// Verbatim-looking spans in a final answer: fenced code-block bodies (with
/// the language info line dropped) and inline `code`, each at least
/// [`MIN_QUOTED_SPAN_CHARS`] chars, first [`MAX_QUOTED_SPANS`] in order of
/// appearance. Only quote-shaped text is checked — plain prose is never
/// treated as a verbatim citation.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn verbatim_spans(text: &str) -> Vec<&str> {
    let mut spans = Vec::new();
    let mut outside_fences = Vec::new();
    let mut rest = text;
    loop {
        let Some(start) = rest.find("```") else {
            outside_fences.push(rest);
            break;
        };
        outside_fences.push(&rest[..start]);
        let after = &rest[start + 3..];
        let Some(end) = after.find("```") else {
            break; // unclosed fence — ignore the remainder
        };
        let block = &after[..end];
        let body = block.split_once('\n').map_or(block, |(_, b)| b).trim();
        if body.chars().count() >= MIN_QUOTED_SPAN_CHARS {
            spans.push(body);
        }
        rest = &after[end + 3..];
    }
    for zone in outside_fences {
        // Odd split-segments sit between backtick pairs. An unpaired trailing
        // backtick yields a bogus candidate at worst — it still has to match
        // spill-file content to mean anything.
        for (i, seg) in zone.split('`').enumerate() {
            if i % 2 == 1 {
                let seg = seg.trim();
                if seg.chars().count() >= MIN_QUOTED_SPAN_CHARS {
                    spans.push(seg);
                }
            }
        }
    }
    spans.truncate(MAX_QUOTED_SPANS);
    spans
}
