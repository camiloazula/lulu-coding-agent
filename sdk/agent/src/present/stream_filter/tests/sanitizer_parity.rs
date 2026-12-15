//! What the screen shows of a reply against what the sanitizer leaves of the
//! final answer: for the cases the filter follows they are the same text.

use super::*;

/// The text with each line's trailing spaces gone: the sanitizer trims them,
/// and a removed tag leaves some behind.
fn trimmed(text: &str) -> String {
    text.split('\n')
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
}

async fn sanitized(text: &str) -> String {
    let mut answer = text.to_string();
    let sanitizer = capability_sanitizer::register();
    sanitizer
        .hooks()
        .finish
        .expect("the sanitizer names its finish hooks")
        .after_finish(
            &capabilities_core::CapabilityContext::detached(),
            &mut answer,
        )
        .await;
    answer
}

fn streamed_in_pieces(text: &str, size: usize) -> String {
    let mut filter = StreamFilter::new();
    let chars: Vec<char> = text.chars().collect();
    let mut shown = String::new();
    for piece in chars.chunks(size) {
        shown.push_str(&filter.push(&piece.iter().collect::<String>()));
    }
    shown.push_str(&filter.flush());
    shown
}

const AGREED: &[&str] = &[
    "plain text, `code`, and a [link](x)",
    "The <thinking> tag. Then `code` and <reasoning>r</reasoning> done",
    "<tool_call>\n<function=read>\n<parameter=path>\nx\n</parameter>\n</function>\n",
    "A<thinking>see `</thinking>` here</thinking>B",
    "A<thinking>a ` b</thinking> c\n\nd</thinking>B",
    "a <thinking>x\n\n```\ny\n```\n</thinking>b",
    "<thinking>\n```\n</thinking>\n```\nafter <thinking>y</thinking>z",
    "Write `<thinking>` to think and `</thinking>` to stop.",
    "Example:\n```\n<thinking>x</thinking>\n</think>\n```\nDone.",
    "~~~\n<function=x>\n~~~\nthen <tool_call>{}</tool_call>after",
    "It's a ` mark <thinking>x</thinking>done",
    "a ` b <thinking>x</thinking>\n\nnext `code <thinking>y</thinking>` end",
    "a <thinking>x <thinking>y</thinking> z</thinking> b",
    "a </thinking> b </think> c </tool_call> d </function> e </parameter> f",
    "a [Calling tool x] b `[Calling tool y]` c",
    "a <turn_cancelled>stop</turn_cancelled> b <unfinished_turn>x</unfinished_turn> c",
    "a <turn_incomplete reason=\"stalled\">x</turn_incomplete> b `<turn_errored>` c",
    "a <lulu_notice kind=\"work_done\">\nDone so far\n</lulu_notice> b `<lulu_notice kind=\"context\">` c",
    "a </lulu_notice> b <lulu_notice kind=\"answer_sent_back\"> c <lulu_noticed> d",
    "a < lulu_notice kind=\"x\">\nDone\n< / lulu_notice > b < /lulu_notice> c </ lulu_notice> d",
    "a < turn_cancelled>stop</ turn_cancelled> b with x < y z",
    "The <functions> and <thinking_mode> are text.",
    "The <function keyword is text.",
    "``a ` <thinking> b`` then <thinking>c</thinking>d",
    "a <parameter=path>x</parameter> b <parameter>y",
    "<tool_call>\n<parameter=path>\nx\n</parameter>\n",
    "```a`b <thinking>x</thinking>y",
];

#[tokio::test]
async fn the_screen_shows_what_the_sanitizer_leaves() {
    for text in AGREED {
        let expected = trimmed(&sanitized(text).await);
        assert_eq!(
            trimmed(&streamed_in_pieces(text, usize::MAX)),
            expected,
            "{text:?}"
        );
        assert_eq!(
            trimmed(&streamed_in_pieces(text, 1)),
            expected,
            "{text:?}, by character"
        );
        assert_eq!(
            trimmed(&streamed_in_pieces(text, 5)),
            expected,
            "{text:?}, by five"
        );
    }
}
