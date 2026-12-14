//! Cleaning an answer: code blocks left whole, blank runs, control and zero-width text, markup.

use super::*;

fn clean(answer: &str) -> (String, AnswerCleaned) {
    clean_answer(answer).unwrap_or_else(|| (answer.to_string(), AnswerCleaned::default()))
}

/// A fenced block whose blank lines, indentation, trailing spaces, tabs
/// and markup-looking text all matter.
const CODE: &str =
    "```python\ndef f():\n    x = 1   \n\n\n\n\n    return x\t\n# <tool_call>x</tool_call>\n```\n";

#[test]
fn a_code_block_with_blank_lines_comes_out_byte_for_byte_identical() {
    let answer = format!("Here it is:   \n\n\n\n\n{CODE}\n\n\n\nDone.  ");
    let (out, cleaned) = clean(&answer);
    assert_eq!(out, format!("Here it is:\n\n{CODE}\nDone."));
    assert!(out.contains(CODE));
    assert_eq!(cleaned.blank_lines, 3 + 3);
    assert_eq!(cleaned.trailing_spaces, 2);
    assert_eq!(cleaned.markup, 0, "the code block's markup is kept");
}

#[test]
fn an_answer_that_is_all_code_is_untouched() {
    assert_eq!(clean_answer(CODE), None);
    // Unclosed, it runs to the end, as Markdown renders it.
    let unclosed = "Run:\n~~~~\na  \n\n\n\n\nb\n~~~\n";
    assert_eq!(clean_answer(unclosed), None);
}

#[test]
fn indented_and_tilde_fences_protect_their_blocks() {
    let answer = "1. Step:\n\n     ```yaml\n     a:  \n\n\n\n       b: 1\n     ```\n\n\n\n2. Next";
    let (out, cleaned) = clean(answer);
    assert_eq!(
        out,
        "1. Step:\n\n     ```yaml\n     a:  \n\n\n\n       b: 1\n     ```\n\n2. Next"
    );
    assert_eq!(cleaned.blank_lines, 2);
    assert_eq!(cleaned.trailing_spaces, 0);
}

#[test]
fn a_longer_or_other_fence_does_not_close_a_block() {
    // Inside a four-backtick block, a three-backtick line is code.
    let answer = "````md\n```\n\n\n\n```\n````\n\n\n\nafter";
    let (out, _) = clean(answer);
    assert_eq!(out, "````md\n```\n\n\n\n```\n````\n\nafter");
}

#[test]
fn blank_runs_of_three_or_more_collapse_and_shorter_ones_stay() {
    let (out, cleaned) = clean("a\n\nb\n\n\nc\n \t\n\n\n\n\nd\n");
    assert_eq!(out, "a\n\nb\n\n\nc\n\nd\n");
    assert_eq!(cleaned.blank_lines, 4);
    assert_eq!(cleaned.trailing_spaces, 1);
}

#[test]
fn the_blank_lines_of_issue_38_collapse_into_one() {
    let answer = format!(
        "Reading the files.{}The crate has 3 modules.",
        "\n".repeat(37)
    );
    let (out, cleaned) = clean(&answer);
    assert_eq!(out, "Reading the files.\n\nThe crate has 3 modules.");
    assert_eq!(cleaned.blank_lines, 35);
}

#[test]
fn trailing_spaces_are_trimmed_and_leading_ones_kept() {
    let (out, cleaned) = clean("  indented  \nplain\ntab\t\n");
    assert_eq!(out, "  indented\nplain\ntab\n");
    assert_eq!(cleaned.trailing_spaces, 2);
}

#[test]
fn control_characters_and_escape_sequences_are_removed() {
    let (out, cleaned) = clean("a\x07b\x1b[31mred\x1b[0m\r\nc\x7f\u{85}d\te");
    assert_eq!(out, "abred\ncd\te");
    assert_eq!(cleaned.control_chars, 2 + 1 + 1 + 1 + 1);
}

#[test]
fn zero_width_characters_are_removed_but_emoji_and_scripts_keep_their_joiners() {
    let (out, cleaned) = clean("\u{FEFF}ze\u{200B}ro wi\u{2060}dth\u{200D} x");
    assert_eq!(out, "zero width x");
    assert_eq!(cleaned.zero_width, 4);
    // A family emoji and a Persian word keep their joiners.
    let kept = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} \u{0645}\u{06CC}\u{200C}\u{062E}\u{0648}\u{0627}\u{0647}\u{0645}";
    assert_eq!(clean_answer(kept), None);
}

#[test]
fn leftover_tool_markup_is_dropped_and_its_blank_lines_collapse() {
    let answer = "Done.\n\n<tool_call>{\"name\": \"read\", \"arguments\": {}}</tool_call>\n\n<function=read>\n<parameter=path>\na\n</parameter>\n</function>\n\nAll good. [Calling tool read] </parameter><|tool_call_end|>[TOOL_CALLS]";
    let (out, cleaned) = clean(answer);
    assert_eq!(out, "Done.\n\nAll good.");
    assert_eq!(cleaned.markup, 2 + 4);
    assert!(cleaned.blank_lines > 0);
}

#[test]
fn leaked_reasoning_blocks_and_stray_closers_are_dropped() {
    let (out, cleaned) = clean("<thinking>plan</thinking>Answer.</think></reasoning>");
    assert_eq!(out, "Answer.");
    assert_eq!(cleaned.markup, 3);
}

#[test]
fn inline_code_that_looks_like_markup_is_kept() {
    for answer in [
        "It returns `Vec<Parameter>` now.",
        "Use `Option<Think>`.",
        "Use `Vec<parameter>` or `Box<think>`.",
        "the `<invoke>` tag",
        "the `<invoke>` element wraps each call, closed by `</invoke>`.",
        "Write ``<tool_call>`x`</tool_call>`` literally.",
        "A span `a <think>\nb` may cross a line.",
    ] {
        assert_eq!(clean_answer(answer), None, "{answer:?}");
    }
}

#[test]
fn a_block_holding_inline_code_is_dropped_whole() {
    for (answer, kept) in [
        (
            "Answer.<thinking>I should check `foo` first</thinking>",
            "Answer.",
        ),
        (
            "Done.\n<tool_call>{\"name\":\"bash\",\"arguments\":{\"command\":\"ls `pwd`\"}}</tool_call>",
            "Done.\n",
        ),
        (
            "Done.<function=bash><parameter=command>echo `date`</parameter></function>",
            "Done.",
        ),
        ("A<think>`x` and `y`</think>B", "AB"),
        ("A<reasoning>\n`a`\n\n`b`\n</reasoning>B", "AB"),
    ] {
        let (out, cleaned) = clean(answer);
        assert_eq!(out, kept, "{answer:?}");
        assert_eq!(cleaned.markup, 1, "{answer:?}");
    }
}

#[test]
fn a_tag_inside_inline_code_neither_opens_nor_closes_a_block() {
    // The `<think>` in the span opens nothing, so the block after it is
    // still found whole.
    let (out, cleaned) = clean("Use `<think>` tags.<think>plan</think> Done.");
    assert_eq!(out, "Use `<think>` tags. Done.");
    assert_eq!(cleaned.markup, 1);
    // A closer in a span is text: the block ends at the real closer.
    let (out, cleaned) = clean("A<think>see `</think>` here</think>B `</think>`");
    assert_eq!(out, "AB `</think>`");
    assert_eq!(cleaned.markup, 1);
}

#[test]
fn markup_is_matched_case_sensitively() {
    // A type in prose is not markup.
    assert_eq!(clean_answer("It returns Vec<Parameter> now."), None);
    assert_eq!(clean_answer("<Thinking>kept</Thinking>"), None);
}

#[test]
fn markup_around_inline_code_is_still_dropped() {
    let (out, cleaned) =
        clean("Use `Vec<Parameter>`.<tool_call>{}</tool_call> Then `x`</parameter>\u{200B}.");
    assert_eq!(out, "Use `Vec<Parameter>`. Then `x`.");
    assert_eq!(cleaned.markup, 2);
    assert_eq!(cleaned.zero_width, 1);
}

#[test]
fn a_span_never_crosses_a_blank_line_and_an_unmatched_backtick_is_prose() {
    // The first backtick has no match before the blank line, so the
    // markup after it is prose and goes.
    let (out, cleaned) = clean("a ` <think>x</think>\n\nb ` c");
    assert_eq!(out, "a `\n\nb ` c");
    assert_eq!(cleaned.markup, 1);
    // A line end inside a span keeps its trailing spaces.
    assert_eq!(clean_answer("`a  \nb` done"), None);
    assert_eq!(code_spans("x ``a`b`` `c` ``d"), [2..9, 10..13]);
}

#[test]
fn a_clean_answer_is_left_alone() {
    let answer = "The fix:\n\n- trim `x`\n- keep <b>bold</b>\n\n```rust\nlet a = 1;\n```\n";
    assert_eq!(clean_answer(answer), None);
    assert_eq!(clean_answer(""), None);
}

#[test]
fn segments_cover_the_whole_answer() {
    let answer = "a\n```\nb\n```\nc\n```x\nd";
    let parts = segments(answer);
    assert_eq!(
        parts,
        [
            Segment::Prose("a\n"),
            Segment::Code("```\nb\n```\n"),
            Segment::Prose("c\n"),
            Segment::Code("```x\nd"),
        ]
    );
}
