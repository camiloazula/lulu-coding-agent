//! Tests of the stale meter.

use std::fmt::Write as _;

use super::*;

mod chorus;
mod template;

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
/// space, so the last word ends: the meter, the first fire, and the words
/// that had ended when it fired.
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

fn words_of(text: &str) -> usize {
    meter_after(StalePolicy::THINKING, text, 1000).0.words()
}

fn peak_of(policy: StalePolicy, text: &str) -> StalePeak {
    meter_after(policy, text, 61).0.peak().unwrap_or_default()
}

/// The words that had ended when the meter first fired on `text`.
fn words_at_fire(policy: StalePolicy, text: &str) -> Option<(StaleBar, usize)> {
    let mut meter = StaleMeter::new(policy);
    for ch in text.chars().chain([' ']) {
        if let Some(fire) = meter.feed(ch.encode_utf8(&mut [0; 4])) {
            return Some((fire.bar, meter.words()));
        }
    }
    None
}

/// What a word is: a lowercase run of letters and `_`, or a run of digits;
/// punctuation, markdown and whitespace are dropped.
#[test]
fn words_are_runs_of_letters_and_digits() {
    assert_eq!(words_of("Hello, WORLD! `foo_bar` -- 42 (x1)"), 6);
    assert_eq!(words_of("--- *** ... \n\n"), 0);
    // A letter run and a digit run are words of their own.
    assert_eq!(words_of("abc123def"), 3);
}

/// A run of letters or digits with no break in it is a word every sixteen
/// characters (or 32 bytes, for a letter that takes three or four), so the
/// meter holds no more than that of it.
#[test]
fn a_run_with_no_break_is_a_word_every_sixteen_characters() {
    assert_eq!(words_of(&"a".repeat(16)), 1);
    assert_eq!(words_of(&"a".repeat(17)), 2);
    assert_eq!(words_of(&"a".repeat(40)), 3);
    assert_eq!(words_of(&"7".repeat(33)), 3);
    assert_eq!(
        words_of("known_blind_spot_a_thought_whose_copies_count_up"),
        3
    );
    let mut meter = StaleMeter::new(StalePolicy::THINKING);
    let _ = meter.feed(&"a".repeat(100_000));
    assert!(meter.word.len() <= MAX_WORD_CHARS);
    // A letter of three bytes is ten to a word, one of four is eight.
    assert_eq!(words_of(&"Ⅻ".repeat(10)), 1);
    assert_eq!(words_of(&"Ⅻ".repeat(11)), 2);
    assert_eq!(words_of(&"🅰".repeat(8)), 1);
    assert_eq!(words_of(&"🅰".repeat(9)), 2);
    let mut meter = StaleMeter::new(StalePolicy::THINKING);
    let _ = meter.feed(&"🅰".repeat(100_000));
    assert!(meter.word.len() <= MAX_WORD_BYTES);
    // A capital that lowercases to more bytes than it has (`İ` of two bytes
    // is `i̇` of three) is counted as the word holds it.
    assert_eq!(words_of(&"İ".repeat(10)), 1);
    assert_eq!(words_of(&"İ".repeat(11)), 2);
    let mut meter = StaleMeter::new(StalePolicy::THINKING);
    let _ = meter.feed(&"İ".repeat(100_000));
    assert!(meter.word.len() <= MAX_WORD_BYTES);
}

/// Every digit of every script is a digit: a flood of full-width, circled,
/// superscript or Arabic-Indic digits is words as a flood of `0` is, and
/// reaches the streak within a few kilobytes. (Such a number is the word it
/// is: it is never a count.)
#[test]
fn a_flood_of_digits_of_any_script_reaches_the_streak() {
    assert_eq!(words_of("１２３ ٣٤ ②"), 3);
    for unit in ["１", "①②③", "²", "٣", "Ⅻ", "🅰"] {
        let flood = unit.repeat(40_960 / unit.len());
        let (_, fire) = meter_after(StalePolicy::THINKING, &flood, 61);
        let fire = fire.unwrap_or_else(|| panic!("{unit}: no fire"));
        assert_eq!(fire.bar, StaleBar::Streak, "{unit}");
        assert!(fire.detected <= 3_600, "{unit}: {fire:?}");
    }
    // Written as a count, they are the words they are.
    let counts = ["１", "２", "３", "４", "５", "６"]
        .into_iter()
        .cycle()
        .take(60)
        .fold(String::new(), |mut text, digit| {
            let _ = write!(text, "{digit} ");
            text
        });
    assert_eq!(words_of(&counts), 60);
}

/// A flood of one unbroken run (a letter, `haha`, `hmm`, zeros, base64 of one
/// unit) is the same words again and again, and the streak reaches its bar
/// within two kilobytes.
#[test]
fn a_flood_with_no_break_in_it_reaches_the_streak() {
    for unit in ["a", "ha", "hmm", "0", "QUJD"] {
        let flood = unit.repeat(40_960 / unit.len());
        let (_, fire) = meter_after(StalePolicy::THINKING, &flood, 61);
        let fire = fire.unwrap_or_else(|| panic!("{unit}: no fire"));
        assert_eq!(fire.bar, StaleBar::Streak, "{unit}");
        assert!(fire.detected <= 2_048, "{unit}: {fire:?}");
    }
}

/// A character of a script written without spaces is a word of its own, and
/// so is the next, whatever stands between.
#[test]
fn each_character_of_a_script_with_no_spaces_is_a_word() {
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
        let words = words_of(text);
        assert!(
            words >= letters.saturating_sub(letters / 3) && words <= letters,
            "{text}: {words} of {letters}"
        );
    }
    assert_eq!(words_of("字abc"), 2);
    assert_eq!(words_of("abc字"), 2);
    assert_eq!(words_of("字，字。字"), 3);
}

/// Such a character counts half a word on every bar: the same sentence
/// again and again reaches the streak at 200 of them where it takes 100 words.
#[test]
fn a_character_of_such_a_script_counts_half_a_word() {
    let english = "the plan is to check the config and then read it ".repeat(60);
    let chinese = "我先检查一下配置文件的读取方式然后再确认".repeat(60);
    let (bar, words) = words_at_fire(StalePolicy::THINKING, &english).expect("a fire");
    assert_eq!((bar, words), (StaleBar::Streak, 147));
    // Twenty characters a copy: said four times at the 84th, and 200 more.
    let (bar, words) = words_at_fire(StalePolicy::THINKING, &chinese).expect("a fire");
    assert_eq!((bar, words), (StaleBar::Streak, 283));
    assert_eq!(
        peak_of(StalePolicy::THINKING, &"我先检查一下配置文件".repeat(12)).streak,
        38,
        "in words: half of the 77 characters said a fifth time"
    );
}

/// The streak: a hundred words in a row, each closing a gram said four times
/// already. One sentence of eleven words said again and again is said four
/// times after 44 words, its first three words a copy later, and the streak is
/// reached a hundred words on.
#[test]
fn the_streak_is_a_hundred_words_said_four_times_already() {
    let sentence = "the plan is to check the config and then read it ";
    let (meter, fire) = meter_after(StalePolicy::THINKING, &sentence.repeat(60), 7);
    let fire = fire.expect("a fire");
    assert_eq!(fire.bar, StaleBar::Streak);
    assert_eq!(fire.words, 100);
    // The run began with the fourth word of the fifth copy.
    assert_eq!(fire.from, 4 * sentence.len() + "the plan is ".len());
    assert!(meter.peak().is_some_and(|peak| peak.streak >= 100));
    // Thirteen copies are 143 words: not yet.
    assert_eq!(
        meter_after(StalePolicy::THINKING, &sentence.repeat(13), 7).1,
        None
    );
    // One new word in every copy and the streak never is: four grams of each
    // copy are new.
    let mut named = String::new();
    for copy in 0..200 {
        let _ = write!(named, "{sentence}{} ", spelled(1000 + copy));
    }
    assert!(peak_of(StalePolicy::THINKING, &named).streak < 20);
}

/// The tally: a gram said three times already adds a word, any other takes
/// three away, never under nothing. A loop that names something new in
/// every copy is cut by it, where the streak never is.
#[test]
fn the_tally_reads_a_loop_that_says_a_little_new_in_every_copy() {
    let block = "wait the check says eleven but i counted five plugins in the manifest \
                 so let me look at the output again and maybe it also counts ";
    let mut text = fresh_words(0, 200);
    for copy in 0..80 {
        let _ = write!(text, "{block}{} ", spelled(5000 + copy));
    }
    let (meter, fire) = meter_after(StalePolicy::THINKING, &text, 64);
    let fire = fire.expect("a fire");
    assert_eq!(fire.bar, StaleBar::Tally);
    assert_eq!(fire.words, 300);
    let peak = meter.peak().expect("a peak");
    assert!(peak.streak < 30 && peak.tally >= 300, "{peak:?}");
    // Each copy is 25 words: 21 grams said before and 4 that hold the new
    // word, so a copy adds 21 and takes 12. With six such words in a copy
    // of thirteen it never rises.
    let mut list = fresh_words(0, 200);
    for copy in 0..400 {
        let _ = write!(
            list,
            "maybe the check also counts {} as one of them ",
            spelled(5000 + copy)
        );
    }
    assert_eq!(meter_after(StalePolicy::THINKING, &list, 64).1, None);
    assert!(peak_of(StalePolicy::THINKING, &list).tally < 20);
}

/// The tally's arithmetic, on the smallest policy: grams of one word, stale
/// at the second saying, three off for a new one, never under nothing.
#[test]
fn the_tally_rises_by_one_falls_by_three_and_stops_at_nothing() {
    let policy = StalePolicy {
        gram: 1,
        tally_said: 1,
        tally_words: 5,
        streak_words: usize::MAX / 4,
        ..StalePolicy::THINKING
    };
    let tally_after = |text: &str| {
        let (meter, _) = meter_after(policy, text, 1);
        meter.tally.amount / WORD_HALVES
    };
    assert_eq!(tally_after("a"), 0, "the first saying is new");
    assert_eq!(tally_after("a a a a"), 3);
    assert_eq!(tally_after("a a a a b"), 0);
    assert_eq!(tally_after("a a a a a b"), 1);
    assert_eq!(tally_after("a a a a a b a"), 2);
    assert_eq!(tally_after("a b c d"), 0, "never under nothing");
    let (_, fire) = meter_after(policy, "a a a a a a", 1);
    assert_eq!(
        fire.map(|fire| (fire.bar, fire.words)),
        Some((StaleBar::Tally, 5))
    );
}

/// A number is the word it is: a trace, a table of cases and a log say
/// something in every row, and no bar moves.
#[test]
fn rows_of_numbers_say_something_each() {
    let mut trace = fresh_words(0, 200);
    let mut total = 0;
    for i in 1..=60 {
        total += i * i;
        let _ = writeln!(trace, "i = {i}: i*i = {}, so sum becomes {total}.", i * i);
    }
    let peak = peak_of(StalePolicy::THINKING, &trace);
    assert!(peak.streak <= 4 && peak.tally <= 4, "{peak:?}");
    let mut table = fresh_words(0, 200);
    for row in 0..60 {
        let _ = writeln!(table, "{row} / {} / {} / {}", row * 7, row * 13, row * 31);
    }
    let peak = peak_of(StalePolicy::THINKING, &table);
    assert!(peak.streak <= 4 && peak.tally <= 4, "{peak:?}");
}

/// A number one above one of the last six said is a count, one word whatever
/// its value, so a loop with a counter in it is the same words; where
/// numbers are read as written it says something each time.
#[test]
fn a_number_that_counts_up_is_one_word_where_counts_are_folded() {
    let rota: String = (1..=120)
        .map(|day| format!("On day {day} the team reviews the queue and files the report.\n"))
        .collect::<Vec<_>>()
        .concat();
    let (_, fire) = meter_after(StalePolicy::THINKING, &rota, 61);
    assert_eq!(fire.map(|fire| fire.bar), Some(StaleBar::Streak));
    let (meter, fire) = meter_after(StalePolicy::REPLY, &rota, 61);
    assert_eq!(fire, None, "a rota is not a loop to the reply's meter");
    assert!(meter
        .peak()
        .is_some_and(|peak| peak.streak <= 8 && peak.tally <= 8));
    // The counter may stand among other numbers: up to five between two of
    // its values.
    let mut text = String::new();
    for copy in 1..=60 {
        let _ = writeln!(
            text,
            "The check says 11 and I count 5, so 11 is not 5. (pass {copy})"
        );
    }
    let (_, fire) = meter_after(StalePolicy::THINKING, &text, 61);
    assert_eq!(fire.map(|fire| fire.bar), Some(StaleBar::Streak));
    // Counting and nothing else is a loop.
    let counting: String = (1..=400)
        .map(|n| format!("{n}, "))
        .collect::<Vec<_>>()
        .concat();
    let (_, fire) = meter_after(StalePolicy::THINKING, &counting, 61);
    assert_eq!(fire.map(|fire| fire.bar), Some(StaleBar::Streak));
}

/// Where the meter fires, and from where, does not depend on how the stream
/// was cut into pieces.
#[test]
fn the_verdict_is_the_same_in_every_piece_size() {
    let sentence = "the retry budget is read from the session settings when a turn starts ";
    let mut run_text = fresh_words(0, 420);
    run_text.push_str(&sentence.repeat(30));
    let mut tally_text = fresh_words(0, 420);
    for copy in 0..80 {
        let _ = write!(tally_text, "{sentence}{sentence}{} ", spelled(9000 + copy));
    }
    for (text, bar) in [(run_text, StaleBar::Streak), (tally_text, StaleBar::Tally)] {
        let whole = meter_after(StalePolicy::THINKING, &text, text.len()).1;
        assert_eq!(whole.map(|fire| fire.bar), Some(bar));
        for step in [1, 3, 7, 64] {
            assert_eq!(
                meter_after(StalePolicy::THINKING, &text, step).1,
                whole,
                "pieces of {step}"
            );
        }
    }
}

/// The peak is the most each bar counted, whether or not it was reached,
/// and where: nothing is left out of it.
#[test]
fn the_peak_is_what_each_bar_counted_cut_or_not() {
    assert_eq!(
        meter_after(StalePolicy::THINKING, &fresh_words(0, 300), 61)
            .0
            .peak(),
        None
    );
    let sentence = "the plan is to check the config and then read it ";
    let text = format!("{}{}", fresh_words(0, 50), sentence.repeat(8));
    let (meter, fire) = meter_after(StalePolicy::THINKING, &text, 61);
    assert_eq!(fire, None);
    let peak = meter.peak().expect("a peak");
    // Said four times from the fourth word of the fifth copy on: 41 words.
    assert_eq!(peak.streak, 41);
    // Said three times from the fourth word of the fourth copy on: 52.
    assert_eq!(peak.tally, 52);
    assert!(peak.streak_at > 0 && peak.streak_at < text.len());
    assert_eq!(peak.streak_at, peak.tally_at);
}

/// No more counts are kept than the bound: a text of more different grams
/// than that leaves the meter no larger (the counts start again), and a loop
/// that begins after it is read all the same.
#[test]
fn the_counts_are_bounded() {
    let mut meter = StaleMeter::new(StalePolicy::THINKING);
    let _ = meter.feed(&fresh_words(0, MAX_GRAMS + 5_000));
    assert!(meter.said.len() <= MAX_GRAMS, "{}", meter.said.len());
    assert!(meter.said.len() < 6_000, "the counts started again");
    let sentence = "the plan is to check the config and then read it ";
    let fire = meter.feed(&sentence.repeat(40)).expect("a loop this late");
    assert_eq!(fire.bar, StaleBar::Streak);
}

/// Where the text goes on at a later byte, the bytes between are not read and
/// a word does not run across them; the places are the stream's.
#[test]
fn skipping_ahead_ends_the_word_and_keeps_the_places() {
    let policy = StalePolicy {
        gram: 1,
        streak_said: 1,
        streak_words: 2,
        ..StalePolicy::THINKING
    };
    let mut meter = StaleMeter::new(policy);
    assert_eq!(meter.feed("same "), None);
    meter.skip_to(100);
    assert_eq!(meter.feed("same "), None, "one word of the streak");
    meter.skip_to(200);
    let fire = meter.feed("same ").expect("the second is the streak");
    assert_eq!(
        (fire.bar, fire.from, fire.words),
        (StaleBar::Streak, 100, 2)
    );
    assert_eq!(meter.peak().map(|peak| peak.streak_at), Some(200));
    meter.forget_peak();
    assert_eq!(meter.peak(), None);
}
