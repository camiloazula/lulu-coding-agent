//! The live filter reads text as prose and code, as the sanitizer does the
//! final answer: markup in a fenced block or an inline span is a quote and
//! passes, a mention that never closes takes nothing with it, and none of it
//! depends on where the stream was cut into pieces.
use super::*;
use capabilities_core::TURN_MARKER_TAGS;

/// What the screen gets of `pieces` streamed in order and then flushed.
fn streamed(pieces: &[&str]) -> String {
    let mut filter = StreamFilter::new();
    let mut shown: String = pieces.iter().map(|piece| filter.push(piece)).collect();
    shown.push_str(&filter.flush());
    shown
}

/// Every way to cut `text` in two or three, and one character at a time, must
/// show the screen what the whole text does; returns that.
fn shown(text: &str) -> String {
    let expected = streamed(&[text]);
    let cuts: Vec<usize> = text
        .char_indices()
        .map(|(at, _)| at)
        .chain([text.len()])
        .collect();
    for &first in &cuts {
        let (head, rest) = text.split_at(first);
        assert_eq!(
            streamed(&[head, rest]),
            expected,
            "cut at {first} of {text:?}"
        );
        for &second in cuts.iter().filter(|second| **second >= first) {
            let (middle, tail) = rest.split_at(second - first);
            assert_eq!(
                streamed(&[head, middle, tail]),
                expected,
                "cut at {first} and {second} of {text:?}"
            );
        }
    }
    let chars: Vec<String> = text.chars().map(String::from).collect();
    let pieces: Vec<&str> = chars.iter().map(String::as_str).collect();
    assert_eq!(streamed(&pieces), expected, "one char at a time: {text:?}");
    expected
}

/// Text that passes through whole, whatever the cuts.
fn assert_passes(text: &str) {
    assert_eq!(shown(text), text);
}

#[test]
fn a_tag_in_an_inline_span_passes() {
    assert_passes("Write `<thinking>` to think and `</thinking>` to stop.");
    assert_passes("A call is `<tool_call>{}</tool_call>` or `<function=x>`.");
    assert_passes("The `<tool_call>` tag opens a call, and the reply goes on.");
    assert_passes("Run ``a ` <thinking> b`` now.");
    assert_passes("The marker `[Calling tool x]` is stripped.");
}

#[test]
fn a_tag_in_an_inline_span_that_runs_over_a_line_passes() {
    assert_passes("Write `<thinking>\nand more` here.");
}

#[test]
fn a_tag_in_a_fenced_block_passes() {
    assert_passes("Example:\n```\n<thinking>x</thinking>\n</think>\n```\nDone.");
    assert_passes("```xml\n<tool_call>\n{}\n```\n");
    assert_passes("~~~\n<function=x>\n~~~\n");
    assert_passes("  ```\n  <thinking>\n  ```\n");
    assert_passes("````\n```\n<thinking>\n```\n````\n");
    assert_passes("```\n[Calling tool x]\n```\n");
}

#[test]
fn a_block_that_never_closes_runs_to_the_end_as_code() {
    assert_passes("```\n<thinking>quoted, and the reply is cut off");
}

#[test]
fn a_fence_closes_on_its_own_character_and_length() {
    assert_eq!(
        shown("```\n~~~\n<thinking>a</thinking>\n```\n<thinking>b</thinking>c"),
        "```\n~~~\n<thinking>a</thinking>\n```\nc"
    );
    assert_eq!(
        shown("````\n```\n<thinking>a</thinking>\n````\n<thinking>b</thinking>c"),
        "````\n```\n<thinking>a</thinking>\n````\nc"
    );
}

#[test]
fn a_tag_outside_code_is_hidden() {
    assert_eq!(
        shown("```\ncode\n```\nthen <thinking>x</thinking>done"),
        "```\ncode\n```\nthen done"
    );
    assert_eq!(
        shown("`code` then <thinking>x</thinking>done and `more`"),
        "`code` then done and `more`"
    );
    assert_eq!(shown("a [Calling tool x] b"), "a  b");
}

#[test]
fn a_backtick_line_that_is_no_fence_is_prose() {
    // A backtick fence's info string holds no backtick: this line is text.
    assert_eq!(
        shown("```a`b <thinking>x</thinking>y"),
        "```a`b y",
        "its tag is hidden"
    );
    assert_eq!(shown("``\n<thinking>x</thinking>y"), "``\ny");
}

#[test]
fn a_stray_backtick_protects_nothing() {
    // The span never closes, so the tag after it is markup.
    assert_eq!(
        shown("It's a ` mark <thinking>x</thinking>done"),
        "It's a ` mark done"
    );
    // A span does not cross a blank line.
    assert_eq!(
        shown("a ` b <thinking>x</thinking>\n\nnext `code <thinking>y</thinking>` end"),
        "a ` b \n\nnext `code <thinking>y</thinking>` end"
    );
    // Nor a fence line.
    assert_eq!(
        shown("a ` <thinking>x</thinking>\n```\nc\n```\n"),
        "a ` \n```\nc\n```\n"
    );
}

#[test]
fn the_text_after_a_stray_backtick_is_not_held_until_the_stream_ends() {
    let mut filter = StreamFilter::new();
    // No tag in sight: it streams.
    assert_eq!(filter.push("It's a ` mark and "), "It's a ` mark and ");
    // A tag may be a quote or markup: held until the span is settled.
    assert_eq!(filter.push("<thinking>x</thinking> "), "");
    // The paragraph ends: it was markup, and the held text is let go.
    assert_eq!(filter.push("more\n\nnext"), " more\n\nnext");
}

#[test]
fn a_span_closing_in_a_later_piece_keeps_what_it_held() {
    let mut filter = StreamFilter::new();
    // The run of backticks may grow with the next piece.
    assert_eq!(filter.push("Use `"), "Use ");
    assert_eq!(filter.push("<think"), "`");
    assert_eq!(filter.push("ing> to"), "");
    assert_eq!(filter.push(" think` ok"), "<thinking> to think` ok");
}

#[test]
fn an_unclosed_mention_takes_nothing_with_it() {
    let mut filter = StreamFilter::new();
    // Held, for it may open a block; let go minus the tag at the end.
    assert_eq!(
        filter.push("Models write <thinking> in text, and the reply goes on."),
        "Models write "
    );
    assert_eq!(filter.flush(), " in text, and the reply goes on.");

    for tag in ["thinking", "reasoning", "tool_call", "function"] {
        let text = format!("Before <{tag}> and after, with `code` too.");
        assert_eq!(shown(&text), "Before  and after, with `code` too.", "{tag}");
    }
    // Without a `>` it is no tag.
    assert_eq!(
        shown("The <function keyword is text."),
        "The <function keyword is text."
    );
    assert_eq!(shown("a < b and a <thinking"), "a < b and a ");
}

/// The sanitizer reads the prose on each side of a fence apart: a block that
/// is still open at a fence is a mention, and its closing tag after the fence
/// is a stray one.
#[test]
fn a_block_does_not_cross_a_fence() {
    assert_eq!(
        shown("a <thinking>x\n\n```\ny\n```\n</thinking>b"),
        "a x\n\n```\ny\n```\nb"
    );
    assert_eq!(
        shown("<thinking>\n```\n</thinking>\n```\nafter <thinking>y</thinking>z"),
        "\n```\n</thinking>\n```\nafter z"
    );
}

/// A mention that never closes still lets a block inside it go, and a later
/// block of another kind is a block, not a mention: the cap (and nothing
/// else) makes blocks mentions for the rest of the stream.
#[test]
fn a_block_inside_an_unclosed_mention_is_hidden() {
    assert_eq!(
        shown("The <thinking> tag. Then `code` and <reasoning>r</reasoning> done"),
        "The  tag. Then `code` and  done"
    );
    // A recovered call whose outer tag never closed, as the sanitizer reads it.
    assert_eq!(
        shown("<tool_call>\n<function=read>\n<parameter=path>\nx\n</parameter>\n</function>\n"),
        "\n\n"
    );
    // Many openers of one tag with no closer: each is a mention.
    let text = "<thinking>a ".repeat(50);
    assert_eq!(shown(&text[..text.len().min(60)]), "a ".repeat(5));
}

/// A closing tag in an inline span inside a block is code: the block goes on
/// to its real end. A span that never closes protects nothing.
#[test]
fn a_closing_tag_in_a_span_inside_a_block_does_not_end_it() {
    assert_eq!(shown("A<thinking>see `</thinking>` here</thinking>B"), "AB");
    assert_eq!(
        shown("A<thinking>a ` b</thinking> c\n\nd</thinking>B"),
        "A c\n\ndB"
    );
    assert_eq!(shown("A<thinking>a ` b</thinking> c"), "A c");
}

#[test]
fn a_block_that_outgrows_its_cap_is_a_mention() {
    let mut filter = StreamFilter::new();
    assert_eq!(filter.push("start <thinking>"), "start ");
    let long = "x".repeat(MAX_HELD_LEN + 10);
    // Past the cap the held text goes out without its opening tag, and the
    // stream is live again.
    assert_eq!(filter.push(&long), long);
    assert_eq!(filter.push(" and on"), " and on");
    // A block opening now is hidden alone, its text shown.
    assert_eq!(filter.push("<thinking>y</thinking>z"), "yz");
    assert!(filter.had_leaked);
}

#[test]
fn lulus_turn_markers_are_hidden_outside_code() {
    for tag in TURN_MARKER_TAGS {
        let text = format!("a <{tag}>\nnote\n</{tag}> b");
        assert_eq!(shown(&text), "a  b", "{tag}");
        // Quoted in code, they pass.
        assert_passes(&format!("a `<{tag}>` b `</{tag}>` c"));
        assert_passes(&format!("```\n<{tag}>\nnote\n</{tag}>\n```\n"));
        // A stray closer or an unclosed opener goes alone.
        assert_eq!(shown(&format!("a </{tag}> b")), "a  b", "{tag}");
        assert_eq!(shown(&format!("a <{tag}> b")), "a  b", "{tag}");
        // Lowercase only, as the sanitizer reads them.
        let loud = format!("a <{}>x</{}> b", tag.to_uppercase(), tag.to_uppercase());
        assert_passes(&loud);
    }
    assert_eq!(
        shown("a <turn_incomplete reason=\"stalled\">\nnote\n</turn_incomplete> b"),
        "a  b"
    );
}

#[test]
fn the_markers_are_hidden_as_the_sanitizer_removes_them() {
    let text =
        "The note is <turn_cancelled>stop</turn_cancelled>, and an unclosed <turn_errored goes on.";
    // An opener with no `>` is no tag, as for the sanitizer.
    assert_eq!(
        shown(text),
        "The note is , and an unclosed <turn_errored goes on."
    );
}

#[test]
fn a_tag_that_is_part_of_a_longer_name_is_text() {
    assert_passes("The <functions> and <thinking_mode> and <toolbar> are text.");
}

#[test]
fn leaked_tags_inside_a_block_do_not_end_it() {
    assert_eq!(
        shown("a <tool_call><function=x><parameter=p>v</parameter></function></tool_call> b"),
        "a  b"
    );
    // The first closing tag of its own name ends a block.
    assert_eq!(
        shown("a <thinking>x <thinking>y</thinking> z</thinking> b"),
        "a  z b"
    );
}

#[test]
fn text_with_multibyte_characters_around_markup_is_cut_cleanly() {
    assert_eq!(
        shown("é`ü<thinking>é</thinking>` ñ <thinking>日本</thinking>語 `🙂"),
        "é`ü<thinking>é</thinking>` ñ 語 `🙂"
    );
}

#[test]
fn what_was_hidden_is_flagged() {
    let mut filter = StreamFilter::new();
    let _ = filter.push("a `<thinking>` b\n```\n<tool_call>\n```\n");
    let _ = filter.flush();
    assert!(!filter.had_leaked, "quotes are no leak");

    let mut filter = StreamFilter::new();
    let _ = filter.push("a <thinking>x</thinking> b");
    assert!(filter.had_leaked);
}

#[test]
fn fence_state_does_not_survive_a_flush() {
    let mut filter = StreamFilter::new();
    assert_eq!(filter.push("```\n<thinking>"), "```\n<thinking>");
    assert_eq!(filter.flush(), "");
    // A new response starts as prose.
    assert_eq!(filter.push("<thinking>x</thinking>y"), "y");
}

#[test]
fn a_long_reply_with_many_blocks_is_read_in_one_pass() {
    let unit = "word `<tool_call>` more\n```\n<thinking>\n```\n<thinking>x</thinking>";
    let text = unit.repeat(2000);
    let expected = "word `<tool_call>` more\n```\n<thinking>\n```\n".repeat(2000);
    let mut filter = StreamFilter::new();
    let mut shown = String::new();
    for piece in text.as_bytes().chunks(7) {
        shown.push_str(&filter.push(std::str::from_utf8(piece).expect("ascii")));
    }
    shown.push_str(&filter.flush());
    assert_eq!(shown, expected);
}

/// A `<parameter=…>` tag with no call around it is hidden alone, as its
/// closing tag is; one in code passes.
#[test]
fn a_stray_parameter_tag_is_hidden_alone() {
    assert_eq!(
        shown("a <parameter=path>x</parameter> b <parameter>y"),
        "a x b y"
    );
    assert_eq!(
        shown("<tool_call>\n<parameter=path>\nx\n</parameter>\n"),
        "\n\nx\n\n"
    );
    assert_passes("Use `<parameter=path>` for it.");
}
