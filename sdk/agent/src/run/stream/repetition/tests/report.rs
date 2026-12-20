//! Repetition tests of what the watch tells the request's report: the rule
//! that found a loop, and what the watch had seen when the stream ended.

use super::loops::{OTHER, SHORT_LINES, UNBROKEN};
use super::*;
use crate::run::stream::watch_report::{RepeatRule, RuleHit, WatchOff, WatchOffWhy};

/// The watch after `reply`, fed in pieces of `step` characters, up to the
/// first loop (as the stream is: it stops there).
fn watched(reply: &str, step: usize) -> RepeatWatch {
    let mut watch = RepeatWatch::default();
    let chars: Vec<char> = reply.chars().collect();
    for piece in chars.chunks(step) {
        if watch.feed(&piece.iter().collect::<String>()).is_some() {
            break;
        }
    }
    watch
}

/// The rule that found the loop in `reply`, however it is cut into pieces.
fn rule_of(reply: &str) -> RuleHit {
    let whole = watched(reply, reply.len()).fired().expect("a loop");
    for step in [1, 7, 64] {
        assert_eq!(
            watched(reply, step).fired(),
            Some(whole),
            "pieces of {step}"
        );
    }
    whole
}

#[test]
fn each_rule_names_itself_with_its_period_and_copies() {
    let paragraph = format!("Here is the answer.\n\n{PARAGRAPH}\n\n{PARAGRAPH}\n\n{PARAGRAPH}\n\n");
    assert_eq!(
        rule_of(&paragraph),
        RuleHit {
            rule: RepeatRule::Paragraph,
            period: PARAGRAPH.len() + 2,
            copies: COPIES,
        }
    );
    let block = "Let me check the lockfile first.\nThe versions there may not match the manifest.\nThen I will run the build again and compare.\n";
    assert_eq!(
        rule_of(SHORT_LINES),
        RuleHit {
            rule: RepeatRule::ShortBlock,
            period: block.len(),
            copies: COPIES,
        }
    );
    let sentence = "The retry budget is read from the session settings when a turn starts, so changing it mid-turn has no effect until the next one. ";
    let unended = rule_of(UNBROKEN);
    assert_eq!(unended.rule, RepeatRule::UnendedLine);
    assert_eq!(unended.period, sentence.len());
    assert!(unended.copies >= UNBROKEN_COPIES, "{unended:?}");
    let flood = format!("The answer is 42.{}", "\n".repeat(5_000));
    assert_eq!(
        rule_of(&flood),
        RuleHit {
            rule: RepeatRule::BlankRun,
            period: MAX_BLANK_RUN,
            copies: 1,
        }
    );
}

#[test]
fn a_reply_that_is_not_a_loop_names_no_rule_and_a_carried_loop_is_not_this_streams() {
    assert_eq!(
        watched(&format!("{PARAGRAPH}\n{PARAGRAPH}\n"), 7).fired(),
        None
    );
    let carried = format!("{PARAGRAPH}\n").repeat(4);
    assert_eq!(RepeatWatch::after(&carried).fired(), None);
}

#[test]
fn the_view_names_the_line_said_most_and_the_longest_blank_run() {
    let said = format!("{PARAGRAPH}\n{OTHER}\n{PARAGRAPH}\n{OTHER}\nOnce, and only once, said at some length here, in a line.\n\n \n\t\nend");
    let view = watched(&said, 5).view();
    let top = view.top_line.expect("a line said twice");
    assert_eq!(top.copies, 2);
    assert_eq!(
        top.text,
        PARAGRAPH.chars().take(TOP_LINE_CHARS).collect::<String>(),
        "of two said as often, the one said first"
    );
    assert_eq!(view.blank_run, 6);
    assert_eq!(view.off, None);
    assert!(!view.in_fence);
    assert_eq!(watched("One line.\nAnother.\n", 3).view().top_line, None);
}

#[test]
fn the_view_says_where_a_tool_call_written_as_text_switched_the_watch_off() {
    let off = |at| {
        Some(WatchOff {
            why: WatchOffWhy::ToolCallText,
            at,
        })
    };
    let lead = "Plan.\n";
    for call in ["<tool_call>\nbody\n", "<function=write>\nbody\n"] {
        let reply = format!("{lead}{call}");
        for step in [1, 4, reply.len()] {
            assert_eq!(watched(&reply, step).view().off, off(lead.len()), "{call}");
        }
    }
    // A line that has not ended, whose opener has come: off already.
    assert_eq!(watched("Plan.\nthen <tool_call", 3).view().off, off(6));
    // A mention in inline code is not a call.
    assert_eq!(
        watched("Plan.\nwrite `<tool_call>` here\n", 3).view().off,
        None
    );
}

#[test]
fn the_view_says_a_call_in_a_fence_until_it_closes_and_a_fence_that_is_open() {
    let open = "Plan.\n```\n<function=write>\nbody\n";
    assert_eq!(
        watched(open, 5).view().off,
        Some(WatchOff {
            why: WatchOffWhy::FencedCallText,
            at: 10,
        })
    );
    let closed = format!("{open}</function>\n```\n");
    let view = watched(&closed, 5).view();
    assert_eq!(view.off, None);
    assert!(!view.in_fence);
    assert!(watched("```\ncode\n", 5).view().in_fence);
}

#[test]
fn the_view_of_a_continuation_counts_only_what_the_stream_said() {
    // The carried text says two lines twice (a loop's first two copies) and ends in a long run of
    // whitespace; the stream says another line twice and a short run.
    let carried = format!("{PARAGRAPH}\n{OTHER}\n{PARAGRAPH}\n{OTHER}\n\n\n\n\n\n\n\n");
    let mut watch = RepeatWatch::after(&carried);
    assert_eq!(watch.view().top_line, None, "the carried text is not its");
    assert_eq!(watch.view().blank_run, 0);
    let own = "A line that the stream says itself, long enough to count as a line of prose for the watch.\n";
    assert_eq!(watch.feed(&format!("{own}{own}  \nend")), None);
    let view = watch.view();
    let top = view.top_line.expect("a line said twice");
    assert_eq!(top.copies, 2);
    assert!(own.starts_with(&top.text), "{}", top.text);
    assert!(top.cut);
    // The line break that ends the second copy and the three after it: the
    // eight the carried text ends in are not counted.
    assert_eq!(view.blank_run, 4);
    // The rules still read the carried lines: a third copy of the carried
    // paragraph is a loop.
    let looping = format!("{PARAGRAPH}\n{OTHER}\n{PARAGRAPH}\n{OTHER}\n");
    let mut watch = RepeatWatch::after(&looping);
    assert!(watch.feed(&format!("{PARAGRAPH}\n")).is_some());
}
