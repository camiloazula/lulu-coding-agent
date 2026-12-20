//! Tests of the stale meter.

use std::fmt::Write as _;

use super::*;

/// A word for `number`, in letters, no two alike.
fn spelled(mut number: usize) -> String {
    let mut word = String::new();
    loop {
        word.push(char::from(
            b'a' + u8::try_from(number % 26).expect("a letter"),
        ));
        number /= 26;
        if number == 0 {
            return word;
        }
    }
}

/// `count` words that say nothing twice.
fn fresh_words(from: usize, count: usize) -> String {
    (from..from + count).fold(String::new(), |mut text, number| {
        let _ = write!(text, "{} ", spelled(number));
        text
    })
}

/// The meter on `text`, fed in pieces of `step` characters and then a
/// space, so the last word ends.
fn meter_after(policy: StalePolicy, text: &str, step: usize) -> (StaleMeter, Option<StaleFire>) {
    let mut meter = StaleMeter::new(policy);
    let mut fire = None;
    let chars: Vec<char> = text.chars().chain([' ']).collect();
    for piece in chars.chunks(step) {
        let piece: String = piece.iter().collect();
        fire = fire.or(meter.feed(&piece));
    }
    (meter, fire)
}

fn words_of(policy: StalePolicy, text: &str) -> usize {
    meter_after(policy, text, 1000).0.words()
}

/// What a word is: a lowercase run of letters and `_`, or a run of digits;
/// punctuation, markdown and whitespace are dropped.
#[test]
fn words_are_runs_of_letters_and_digits() {
    let thinking = StalePolicy::THINKING;
    assert_eq!(words_of(thinking, "Hello, WORLD! `foo_bar` -- 42 (x1)"), 6);
    assert_eq!(words_of(thinking, "--- *** ... \n\n"), 0);
    // A letter run and a digit run are words of their own.
    assert_eq!(words_of(thinking, "abc123def"), 3);
}

/// With digits folded a counter is one word whatever the number; kept, a
/// number is the word it is.
#[test]
fn a_run_of_digits_is_one_word_and_may_be_folded() {
    let text = "pass 1 pass 22 pass 333 pass 4444 pass 5";
    let folded = |policy| {
        let mut meter = StaleMeter::new(policy);
        let _ = meter.feed(&format!("{text} "));
        meter.known.len()
    };
    assert_eq!(folded(StalePolicy::THINKING), 2, "pass and 0");
    assert_eq!(folded(StalePolicy::REPLY), 6, "pass, 1, 22, 333, 4444, 5");
}

/// A character of a script written without spaces is a word of its own, and
/// so is the next, whatever stands between.
#[test]
fn each_character_of_a_script_with_no_spaces_is_a_word() {
    let thinking = StalePolicy::THINKING;
    for text in [
        "我先检查一下",
        "設定ファイル",
        "설정파일을",
        "ฉันต้องตรวจ",
        "ຂ້ອຍຕ້ອງກວດ",
        "ខ្ញុំត្រូវពិនិត្យ",
        "ကျွန်ုပ်စစ်ဆေး",
    ] {
        let letters = text.chars().filter(|ch| ch.is_alphabetic()).count();
        let words = words_of(thinking, text);
        assert!(
            words >= letters.saturating_sub(letters / 3) && words <= letters,
            "{text}: {words} of {letters}"
        );
    }
    // A Latin word after a character of one is a word too: "字abc" is two.
    assert_eq!(words_of(thinking, "字abc"), 2);
    assert_eq!(words_of(thinking, "abc字"), 2);
    // Punctuation of the script is dropped.
    assert_eq!(words_of(thinking, "字，字。字"), 3);
}

/// Where the meter fires, and from where, does not depend on how the stream
/// was cut into pieces.
#[test]
fn the_verdict_is_the_same_in_every_piece_size() {
    let sentence = "the retry budget is read from the session settings when a turn starts ";
    let mut text = fresh_words(0, 420);
    text.push_str(&sentence.repeat(30));
    let whole = meter_after(StalePolicy::THINKING, &text, text.len()).1;
    assert!(whole.is_some());
    for step in [1, 3, 7, 64] {
        let fire = meter_after(StalePolicy::THINKING, &text, step).1;
        assert_eq!(
            fire.map(|fire| fire.from),
            whole.map(|fire| fire.from),
            "pieces of {step}"
        );
    }
}

/// The meter reads words, not lines: the same words with the line breaks
/// moved, a counter changing, or one word swapped, are as stale as the
/// words are.
#[test]
fn a_loop_with_nothing_exact_in_it_is_stale() {
    let mut text = fresh_words(0, 420);
    for copy in 0..40 {
        let _ = write!(
            text,
            "Attempt {copy}: the plan is to check the config\n\nand then read the {} file again. ",
            ["first", "second", "third"][copy % 3]
        );
    }
    let (meter, fire) = meter_after(StalePolicy::THINKING, &text, 7);
    assert!(fire.is_some(), "peak {:?}", meter.peak());
    assert!(meter.peak().is_some_and(|peak| peak.percent >= 80));
}

/// A text with a new word in the window is not judged: the window of a list
/// of distinct names holds a name it never said.
#[test]
fn a_window_with_a_word_never_said_before_is_not_judged() {
    let mut text = fresh_words(0, 420);
    for name in 0..60 {
        let _ = write!(
            text,
            "check the file at src run {} rs and move on ",
            spelled(10_000 + name)
        );
    }
    let (meter, fire) = meter_after(StalePolicy::THINKING, &text, 64);
    assert_eq!(fire, None);
    assert_eq!(meter.peak(), None, "no window was judged");
    // Without the condition the same text is a score of its own.
    let open = StalePolicy {
        needs_nothing_new: false,
        ..StalePolicy::THINKING
    };
    let (open, _) = meter_after(open, &text, 64);
    assert!(
        open.peak().is_some_and(|peak| peak.percent > 50),
        "{:?}",
        open.peak()
    );
}

/// A run of numbers alone says nothing and is never stale: a table of them
/// is no loop.
#[test]
fn a_table_of_numbers_is_never_stale() {
    let mut text = fresh_words(0, 420);
    for row in 0..60 {
        let _ = writeln!(text, "{row} / {} / {} / {}", row * 7, row * 13, row * 31);
    }
    let (meter, fire) = meter_after(StalePolicy::THINKING, &text, 61);
    assert_eq!(fire, None);
    assert!(
        meter.peak().is_none_or(|peak| peak.percent < 50),
        "{:?}",
        meter.peak()
    );
}

/// The meter does not fire before the floor of words, though it measures.
#[test]
fn the_floor_of_words_holds_the_meter_but_not_the_measure() {
    let text = "the plan is to check the config and then read the file again ".repeat(25);
    assert!(words_of(StalePolicy::THINKING, &text) < StalePolicy::THINKING.min_words);
    let (meter, fire) = meter_after(StalePolicy::THINKING, &text, 61);
    assert_eq!(fire, None);
    assert!(meter.peak().is_some_and(|peak| peak.percent >= 80));
    let longer = text.repeat(2);
    assert!(meter_after(StalePolicy::THINKING, &longer, 61).1.is_some());
}

/// The reply's policy reads the same text as a share and fires on nothing
/// that is less than its own line: 90% of 300 runs, digits as they are.
#[test]
fn the_reply_policy_keeps_its_numbers_and_its_wider_window() {
    let rota: String = (1..=120)
        .map(|day| format!("On day {day} the team reviews the queue and files the report.\n"))
        .collect::<Vec<_>>()
        .concat();
    let (meter, fire) = meter_after(StalePolicy::REPLY, &rota, 61);
    assert_eq!(fire, None, "a rota is not a loop to the reply's meter");
    let folded = StalePolicy {
        fold_digits: true,
        ..StalePolicy::REPLY
    };
    let (meter_folded, _) = meter_after(folded, &rota, 61);
    assert!(
        meter_folded.peak().map_or(0, |peak| peak.percent)
            > meter.peak().map_or(0, |peak| peak.percent),
        "folded {:?}, kept {:?}",
        meter_folded.peak(),
        meter.peak()
    );
}

/// Where the text goes on at a later byte, the bytes between are not read and
/// a word does not run across them; the peak says where it was.
#[test]
fn skipping_ahead_ends_the_word_and_keeps_the_places() {
    let mut meter = StaleMeter::new(StalePolicy {
        gram: 1,
        window: 2,
        said_before: 1,
        percent: 100,
        min_words: 0,
        fold_digits: false,
        needs_nothing_new: false,
    });
    assert_eq!(meter.feed("same "), None);
    meter.skip_to(100);
    assert_eq!(
        meter.feed("same "),
        None,
        "the first copy of the run is not stale"
    );
    meter.skip_to(200);
    let fire = meter.feed("same ").expect("the third is");
    assert_eq!(fire.from, 100);
    assert_eq!(meter.peak().map(|peak| peak.at), Some(200));
    meter.forget_peak();
    assert_eq!(meter.peak(), None);
}
