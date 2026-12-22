//! Tests of the stale meter's third bar, the chorus.

use super::*;

/// The smallest chorus: lines of three words, which count at the fourth
/// saying, and a bar of five; the word bars out of the way.
const SMALL: StalePolicy = StalePolicy {
    chorus_bar: 5,
    streak_words: usize::MAX / 4,
    tally_words: usize::MAX / 4,
    ..StalePolicy::THINKING
};

/// The chorus score of `text`, which ends in a line break.
fn score_of(policy: StalePolicy, text: &str) -> usize {
    meter_after(policy, text, 1).0.chorus.amount
}

/// A line of three words said three times already adds one to the score,
/// a line never said takes one off, a line said once or twice leaves it, and
/// it is never under nothing.
#[test]
fn a_line_said_before_adds_a_new_line_takes_one_away() {
    let policy = StalePolicy {
        chorus_bar: 1000,
        ..SMALL
    };
    assert_eq!(
        score_of(policy, "wait the check\n"),
        0,
        "the first saying is new"
    );
    assert_eq!(score_of(policy, &"wait the check\n".repeat(3)), 0);
    assert_eq!(score_of(policy, &"wait the check\n".repeat(4)), 1);
    assert_eq!(score_of(policy, &"wait the check\n".repeat(7)), 4);
    let said_four_times = "wait the check\n".repeat(7);
    assert_eq!(
        score_of(policy, &format!("{said_four_times}a new line here\n")),
        3
    );
    assert_eq!(
        score_of(
            policy,
            &format!("{said_four_times}another new one\nand one more\n")
        ),
        2
    );
    // Said once or twice: the score stays where it is.
    assert_eq!(
        score_of(
            policy,
            &format!("{said_four_times}a new line here\na new line here\n")
        ),
        3
    );
    assert_eq!(
        score_of(policy, "one new line\nand another\nand a third\n"),
        0,
        "never under nothing"
    );
}

/// A line adds to the score from three words: its words as the grams read
/// them (punctuation, markdown and case are not words, a character of a script
/// written without spaces is half a word). A line of fewer never adds, but a
/// new one takes one off all the same, as a heading or a name does in a walk;
/// a line with no word in it is nothing.
#[test]
fn a_line_of_fewer_than_three_words_never_adds_and_a_new_one_takes_one_off() {
    let policy = StalePolicy {
        chorus_bar: 1000,
        ..SMALL
    };
    assert_eq!(score_of(policy, &"ok then\n".repeat(30)), 0);
    assert_eq!(score_of(policy, &"- **ok**, then...\n".repeat(30)), 0);
    assert_eq!(score_of(policy, &"- ok then yes\n".repeat(30)), 27);
    assert_eq!(peak_of(policy, &"ok then\n".repeat(30)).chorus, 0);
    // Six characters of Chinese are three words, four are two.
    assert_eq!(score_of(policy, &"我先检查一下\n".repeat(30)), 27);
    assert_eq!(score_of(policy, &"我先检查\n".repeat(30)), 0);
    // A line of one long run is a word every sixteen letters.
    assert_eq!(
        score_of(policy, &format!("{}\n", "a".repeat(40)).repeat(30)),
        27
    );
    // A short line that is new takes one off, one said again does not, and
    // a line of no words (a rule, a blank line) is not a line.
    let said_often = "wait the check\n".repeat(10);
    assert_eq!(score_of(policy, &said_often), 7);
    assert_eq!(score_of(policy, &format!("{said_often}### io\n")), 6);
    assert_eq!(
        score_of(policy, &format!("{said_often}### io\n### io\n")),
        6
    );
    assert_eq!(
        score_of(policy, &format!("{said_often}### io\n- mcp:\n")),
        5
    );
    assert_eq!(score_of(policy, &format!("{said_often}---\n\n***\n")), 7);
}

/// A walk that puts a new short heading over each of a few fixed lines is
/// cut when the fixed lines outnumber the headings, and only then: the heading
/// takes off what one fixed line adds.
#[test]
fn a_new_short_heading_takes_off_what_one_fixed_line_adds() {
    let walk = |fixed: usize, headings: usize| {
        (0..headings).fold(String::new(), |mut text, heading| {
            let _ = writeln!(text, "### {}", spelled(heading));
            for line in ["wait the check", "but i counted", "let me look"]
                .iter()
                .take(fixed)
            {
                let _ = writeln!(text, "- {line}");
            }
            text
        })
    };
    let policy = StalePolicy {
        chorus_bar: 1000,
        ..SMALL
    };
    assert_eq!(peak_of(policy, &walk(1, 200)).chorus, 1);
    assert_eq!(peak_of(policy, &walk(2, 40)).chorus, 38);
    assert_eq!(peak_of(policy, &walk(3, 40)).chorus, 75);
}

/// The same line is the same words whatever the case, the punctuation, the
/// markdown or the spaces; a number is the word it is, so a counter makes
/// another line.
#[test]
fn a_line_is_its_words_with_numbers_as_written() {
    let policy = StalePolicy {
        chorus_bar: 1000,
        ..SMALL
    };
    let text =
        "Wait, the check says 11.\n- wait the CHECK says 11\n**Wait**: the   check says 11!\n\
        > wait the check says 11\nwait the check says 11\n";
    assert_eq!(score_of(policy, text), 2);
    let counting = (1..=30).fold(String::new(), |mut text, n| {
        let _ = writeln!(text, "Attempt {n}: the check says 11");
        text
    });
    assert_eq!(score_of(policy, &counting), 0);
    assert_eq!(peak_of(policy, &counting).chorus, 0);
    // Where numbers are folded for the grams, the lines still are not.
    assert_eq!(policy.numbers, Numbers::CountsFolded);
    assert_eq!(StalePolicy::REPLY.numbers, Numbers::AsWritten);
    assert_eq!(
        StalePolicy::REPLY.chorus_bar,
        StalePolicy::THINKING.chorus_bar
    );
}

/// A short block with one line that is new in every copy: three fixed lines
/// and a new one add three and take one off, and the bar is reached
/// where the tally is not (the new line is a few words in a block of twenty).
/// It fires at the line break that ends the line that makes the bar, from
/// the line the score last rose from nothing at.
#[test]
fn a_fixed_block_with_a_new_line_in_each_copy_reaches_the_bar() {
    let block = "wait the check says eleven\nbut i counted five plugins\nlet me look again\n";
    let mut text = String::new();
    for copy in 0..40 {
        let _ = write!(text, "{block}maybe it is {} too\n\n", spelled(copy));
    }
    let policy = StalePolicy {
        chorus_bar: 10,
        ..SMALL
    };
    let (meter, fire) = meter_after(policy, &text, 61);
    let fire = fire.expect("a fire");
    assert_eq!((fire.bar, fire.words), (StaleBar::Chorus, 10));
    // Three copies are said, the fourth is the first to add: its first line.
    let copy_bytes = block.len() + "maybe it is a too\n\n".len();
    assert_eq!(fire.from, 3 * copy_bytes);
    assert!(text[..fire.detected].ends_with('\n'));
    assert!(meter
        .peak()
        .is_some_and(|peak| peak.chorus >= 10 && peak.chorus_at >= fire.from));
    // The tally does not see it (a new line in every copy is 5 new grams
    // of 30), and the streak never does.
    let peak = peak_of(StalePolicy::THINKING, &text);
    assert!(peak.streak < 20, "{peak:?}");
}

/// A line is judged when its break arrives: the verdict and its place are
/// the same in every size of piece, and a line with no break is not judged.
#[test]
fn a_line_is_judged_at_its_break_whatever_the_pieces() {
    let block = "wait the check says eleven\nbut i counted five plugins\nlet me look again\n";
    let mut text = String::new();
    for copy in 0..40 {
        let _ = write!(text, "{block}maybe it is {} too\n\n", spelled(copy));
    }
    let policy = StalePolicy {
        chorus_bar: 10,
        ..SMALL
    };
    let whole = meter_after(policy, &text, text.len()).1;
    assert_eq!(whole.map(|fire| fire.bar), Some(StaleBar::Chorus));
    for step in [1, 3, 7, 64] {
        assert_eq!(
            meter_after(policy, &text, step).1,
            whole,
            "pieces of {step}"
        );
    }
    let say = "say it three times\n";
    let mut meter = StaleMeter::new(SMALL);
    assert_eq!(meter.feed(&say.repeat(5)), None);
    assert_eq!(
        meter.chorus.amount, 2,
        "the fourth saying adds one, the fifth another"
    );
    assert_eq!(meter.feed("say it three times"), None);
    assert_eq!(meter.chorus.amount, 2, "the line is not over");
    let fire = StaleMeter::new(StalePolicy {
        chorus_bar: 1,
        ..SMALL
    })
    .feed(&say.repeat(4))
    .expect("a fire at the fourth break");
    assert_eq!(fire.detected, 4 * say.len());
    assert_eq!(fire.from, 3 * say.len());
}

/// The bytes between lines that are not read are not a line: a line begins
/// again where the text goes on, and the places are the stream's.
#[test]
fn skipping_ahead_begins_the_line_again() {
    let policy = StalePolicy {
        chorus_bar: 1,
        chorus_said: 1,
        ..SMALL
    };
    let mut meter = StaleMeter::new(policy);
    assert_eq!(meter.feed("one two three\n"), None);
    meter.skip_to(100);
    // The two words left of no line do not join the next.
    assert_eq!(meter.feed("one two "), None);
    meter.skip_to(200);
    assert_eq!(
        meter.feed("one two three\n").map(|fire| fire.from),
        Some(200)
    );
    assert_eq!(meter.peak().map(|peak| peak.chorus_at), Some(200));
    meter.forget_peak();
    assert_eq!(meter.peak(), None);
}

/// A thought and a reply are held to the same chorus, and the counts of
/// lines are bounded as the grams' are.
#[test]
fn the_reply_records_the_chorus_and_the_lines_are_bounded() {
    let block = "wait the check says eleven\nbut i counted five plugins\nlet me look again\n";
    let mut text = String::new();
    for copy in 0..60 {
        let _ = write!(text, "{block}maybe it is {} too\n\n", spelled(copy));
    }
    let reply = meter_after(StalePolicy::REPLY, &text, 61);
    assert_eq!(reply.1.map(|fire| fire.bar), Some(StaleBar::Chorus));
    let mut meter = StaleMeter::new(StalePolicy::THINKING);
    for line in 0..MAX_LINES + 500 {
        let _ = meter.feed(&format!("{} said once\n", spelled(line)));
    }
    assert!(
        meter.said_lines.len() <= MAX_LINES,
        "{}",
        meter.said_lines.len()
    );
    assert!(meter.said_lines.len() < 1_000, "the counts started again");
}
