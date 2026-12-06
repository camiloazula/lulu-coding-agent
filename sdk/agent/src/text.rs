//! Text measured in terminal cells, and a path made safe to print: what the
//! words a frontend says (`present`) are cut and cleaned with, the same in
//! the terminal and in a window.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// `text` without its leading and trailing blank lines, which a model writes
/// before and after its answer. The indentation of the first line that has
/// text stays: a reply that opens on an indented code block keeps it.
pub fn trim_blank_lines(text: &str) -> &str {
    let mut offset = 0;
    for line in text.split_inclusive('\n') {
        if !line.trim().is_empty() {
            return text[offset..].trim_end();
        }
        offset += line.len();
    }
    ""
}

/// How many terminal cells `text` takes.
pub fn display_width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// Truncate text to a terminal-cell budget and mark clipped content with `…`.
pub fn truncate_to_width(text: &str, max_width: usize) -> String {
    if display_width(text) <= max_width {
        return text.to_string();
    }
    if max_width == 0 {
        return String::new();
    }

    let target = max_width - 1;
    let mut used = 0usize;
    let mut out = String::new();
    for ch in text.chars() {
        let width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + width > target {
            break;
        }
        out.push(ch);
        used += width;
    }
    out.push('…');
    out
}

/// Keep the tail of text within a terminal-cell budget, marking a clipped
/// prefix with `…`. This is used by single-line editors so the characters next
/// to the caret remain visible while a long value is being entered.
pub fn truncate_start_to_width(text: &str, max_width: usize) -> String {
    if display_width(text) <= max_width {
        return text.to_string();
    }
    if max_width == 0 {
        return String::new();
    }

    let target = max_width - 1;
    let mut used = 0usize;
    let mut tail = Vec::new();
    for ch in text.chars().rev() {
        let width = UnicodeWidthChar::width(ch).unwrap_or(0);
        if used + width > target {
            break;
        }
        tail.push(ch);
        used += width;
    }
    tail.reverse();
    let mut out = String::from("…");
    out.extend(tail);
    out
}

/// A file path as a notice shows it: each terminal control character shown as
/// U+FFFD, not removed. Removing one could read as another real directory
/// (`/tmp/a<RLO>b` as `/tmp/ab`).
pub fn path_text(path: &std::path::Path) -> String {
    capabilities_core::mark_hostile(&path.display().to_string()).into_owned()
}

/// A label in the one style the design spec (§8) allows: sentence case, words
/// apart, no trailing colon. `context_window` and `Max results:` become
/// `Context window` and `Max results`; an acronym keeps its capitals (`MCP
/// server`).
#[must_use]
pub fn label(text: &str) -> String {
    let words = text.trim().trim_end_matches(':').replace('_', " ");
    let mut chars = words.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncation_uses_terminal_cells_for_wide_glyphs() {
        assert_eq!(truncate_to_width("ab你好", 5), "ab你…");
        assert_eq!(display_width(&truncate_to_width("ab你好", 5)), 5);
    }

    #[test]
    fn tail_truncation_keeps_text_next_to_the_caret() {
        assert_eq!(truncate_start_to_width("ab你好cd", 6), "…好cd");
        assert_eq!(display_width(&truncate_start_to_width("ab你好cd", 6)), 5);
        assert_eq!(truncate_start_to_width("abcdef", 1), "…");
        assert_eq!(truncate_start_to_width("abcdef", 0), "");
    }

    #[test]
    fn labels_are_sentence_case_without_colons_or_snake_case() {
        assert_eq!(label("context_window"), "Context window");
        assert_eq!(label("Max results per search:"), "Max results per search");
        assert_eq!(label("top_p"), "Top p");
        assert_eq!(label("Experiment ID"), "Experiment ID");
        assert_eq!(label(""), "");
    }

    #[test]
    fn blank_lines_around_an_answer_go_and_its_indentation_stays() {
        assert_eq!(trim_blank_lines("\n\nHello.\n\n"), "Hello.");
        assert_eq!(
            trim_blank_lines("  \n\n    code\nmore  \n \n"),
            "    code\nmore"
        );
        assert_eq!(trim_blank_lines("a\n\nb"), "a\n\nb");
        assert_eq!(trim_blank_lines("\n \n"), "");
        assert_eq!(trim_blank_lines(""), "");
    }
}
