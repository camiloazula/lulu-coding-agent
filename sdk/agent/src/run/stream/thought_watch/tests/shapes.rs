//! The loops a thought can take: each row of the table of what the exact
//! rule missed (`docs/design/engines.md`, "A thought that repeats itself is
//! stopped before its limit"), and the floods that say nothing. Each is a lead
//! of prose that never repeats (a thought that begins long before it loops)
//! and then the loop, so a shape says where it began.

use std::fmt::Write as _;

/// A thought that looped: its text, where the loop began, and where its
/// third copy began (the first byte that is a word said a third time, where
/// no meter can have seen it looping before).
pub(super) struct Shape {
    pub(super) name: String,
    pub(super) text: String,
    pub(super) loop_at: usize,
    pub(super) third_at: usize,
    /// The bytes one copy takes.
    pub(super) copy_len: usize,
}

impl Shape {
    /// Where the bar counts from: the start of the loop, or the start of its
    /// third copy when one copy takes more than [`LONG_COPY`] bytes (the
    /// second copy is all a meter may wait for, and it cannot wait for less
    /// than two of them).
    pub(super) fn counted_from(&self) -> usize {
        if self.copy_len > LONG_COPY {
            self.third_at
        } else {
            self.loop_at
        }
    }
}

/// The bytes of a copy above which a loop is counted from its third copy.
pub(super) const LONG_COPY: usize = 500;

/// A small deterministic source of numbers, so a jittery loop is the same
/// every run.
pub(super) struct Jitter(u64);

impl Jitter {
    pub(super) fn new() -> Self {
        Self(0x9E37_79B9_7F4A_7C15)
    }

    pub(super) fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % u64::try_from(limit).expect("small")).expect("small")
    }

    pub(super) fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

/// `words` words of prose that never says one run of four twice: made-up
/// words of three syllables, twelve to a sentence, three sentences to a
/// paragraph.
pub(super) fn lead(words: usize) -> String {
    prose(0, words)
}

/// [`lead`] of the words from the `from`th on: more such prose that says
/// nothing the lead said.
pub(super) fn prose(from: usize, words: usize) -> String {
    const CONSONANTS: &[u8] = b"bcdfgklmnprstvz";
    const VOWELS: &[u8] = b"aeiou";
    let syllable = |n: usize| {
        let n = n % 75;
        [char::from(CONSONANTS[n / 5]), char::from(VOWELS[n % 5])]
    };
    let mut text = String::new();
    for word in from..from + words {
        let n = word * 7919 % (75 * 75 * 75);
        for part in [n, n / 75, n / 5625] {
            text.extend(syllable(part));
        }
        text.push_str(match word % 12 {
            11 if word % 36 == 35 => ".\n\n",
            11 => ". ",
            _ => " ",
        });
    }
    text
}

/// A lead and `copies` copies after it, `copy` making each from its number.
pub(super) fn looped(
    name: &str,
    lead: String,
    copies: usize,
    mut copy: impl FnMut(usize) -> String,
) -> Shape {
    let loop_at = lead.len();
    let mut text = lead;
    let mut third_at = loop_at;
    let mut copy_len = 0;
    for number in 0..copies {
        if number == 2 {
            third_at = text.len();
        }
        let before = text.len();
        text.push_str(&copy(number));
        if number == 0 {
            copy_len = text.len() - before;
        }
    }
    Shape {
        name: name.to_string(),
        text,
        loop_at,
        third_at,
        copy_len,
    }
}

const SHORT_A: &str = "Wait, the check says 11.";
const SHORT_B: &str = "But I counted 5 plugins.";
const SHORT_C: &str = "Let me look again.";
const LONG_A: &str =
    "The grounding check says the search found 11 hits for plugins, which is not what I reported.";
const LONG_B: &str =
    "But I counted the plugin crates in the workspace manifest and there are exactly 5 of them.";
const LONG_C: &str =
    "Let me look at the grep output again and work out what pattern would give 11 instead of 5.";

/// How many words a lead has before a loop: past the meter's floor.
pub(super) const LEAD_WORDS: usize = 420;

/// The loop shapes the exact rule missed.
pub(super) fn missed() -> Vec<Shape> {
    let mut shapes = jittery();
    shapes.extend(after_exemptions());
    shapes.extend(unended_lines());
    shapes.extend(scripts());
    shapes
}

/// Loops with no exact copy of lines: the blank lines move, a counter rises,
/// a word changes, the phrasing changes.
fn jittery() -> Vec<Shape> {
    let lead = || lead(LEAD_WORDS);
    let mut jitter = Jitter::new();
    let mut shapes = vec![
        looped("short lines, one blank line", lead(), 40, |_| {
            format!("{SHORT_A}\n{SHORT_B}\n{SHORT_C}\n\n")
        }),
        looped("short lines, blank lines change", lead(), 40, |_| {
            let blanks = "\n".repeat(1 + jitter.below(3));
            format!("{SHORT_A}\n{SHORT_B}\n{SHORT_C}\n{blanks}")
        }),
        looped("long lines, blank lines change", lead(), 12, |_| {
            let blanks = "\n".repeat(1 + jitter.below(2));
            format!("{LONG_A}\n\n{LONG_B}\n{blanks}{LONG_C}\n\n")
        }),
        looped("a counter on the first line", lead(), 40, |number| {
            format!(
                "Attempt {}: {SHORT_A}\n{SHORT_B}\n{SHORT_C}\n\n",
                number + 1
            )
        }),
        looped("a counter on the last long line", lead(), 12, |number| {
            format!("{LONG_A}\n{LONG_B}\n{LONG_C} (pass {})\n\n", number + 1)
        }),
        looped("one word changes", lead(), 40, |_| {
            let word = jitter.pick(&["again", "once more", "closer", "carefully", "now"]);
            format!("{SHORT_A}\n{SHORT_B}\nLet me look {word}.\n\n")
        }),
        looped("a spiral: a line, then one of two", lead(), 24, |number| {
            let line = [LONG_B, LONG_C][number % 2];
            format!("{LONG_A}\n{line}\n")
        }),
        looped(
            "a spiral: a line, then something new",
            lead(),
            24,
            |number| {
                let name = jitter.pick(&["tokio", "serde", "clap", "regex", "anyhow", "tracing"]);
                let file = 1 + jitter.below(999);
                format!(
                "{LONG_A}\nNovel remark number {number} about {name} and file {file}.rs is new here.\n"
            )
            },
        ),
        looped("the three lines in any order", lead(), 12, |_| {
            let mut lines = [LONG_A, LONG_B, LONG_C];
            for at in (1..lines.len()).rev() {
                lines.swap(at, jitter.below(at + 1));
            }
            format!("{}\n\n", lines.join("\n"))
        }),
        looped("a paraphrase spiral", lead(), 40, |_| {
            paraphrase(&mut jitter)
        }),
    ];
    // The line breaks move: the same sentences, rewrapped.
    let words = [LONG_A, LONG_B, LONG_C].join(" ");
    let mut shape = looped("rewrapped", lead(), 12, |copy| {
        let end = if copy % 5 == 4 { '\n' } else { ' ' };
        format!("{words}{end}")
    });
    shape.third_at = shape.loop_at + 2 * (words.len() + 1);
    shapes.push(shape);
    shapes
}

/// One round of three ideas, each in one of five phrasings.
fn paraphrase(jitter: &mut Jitter) -> String {
    const FIRST: [&str; 5] = [
        "Wait, the check says it found 11 hits.",
        "Hmm, the grounding check reports 11 hits.",
        "The check keeps saying 11 hits were found.",
        "But the check claims the search found 11.",
        "Still, the check insists on 11 hits.",
    ];
    const SECOND: [&str; 5] = [
        "But I counted 5 plugins in the manifest.",
        "I only see 5 plugins listed there.",
        "My count of the plugins is 5.",
        "There are 5 plugin crates as far as I can tell.",
        "Counting again gives 5 plugins.",
    ];
    const THIRD: [&str; 5] = [
        "Let me reconsider what pattern gives 11.",
        "Let me think about what pattern the check used.",
        "Maybe the pattern matches more lines than I thought.",
        "Let me look again at the grep pattern.",
        "What pattern would produce 11 matches?",
    ];
    format!(
        "{} {} {}\n\n",
        jitter.pick(&FIRST),
        jitter.pick(&SECOND),
        jitter.pick(&THIRD)
    )
}

/// Loops after what switched the exact rule off or made it need far more
/// copies, or that its block limits did not read.
fn after_exemptions() -> Vec<Shape> {
    let copy = |_: usize| format!("{SHORT_A}\n{SHORT_B}\n{SHORT_C}\n\n");
    let mut shapes = Vec::new();
    for (name, opener) in [
        (
            "after a tool call opener",
            "I could write <tool_call> here.\n\n",
        ),
        (
            "after a function opener",
            "Maybe <function=write_file> next.\n\n",
        ),
        (
            "after an unclosed fence",
            "Here is the file:\n```rust\nfn main() {}\n\n",
        ),
    ] {
        let lead = format!("{}{opener}", lead(LEAD_WORDS));
        shapes.push(looped(name, lead, 40, copy));
    }
    // A block with a table row in it, and one of more than 24 lines.
    shapes.push(looped(
        "a block with a table row",
        lead(LEAD_WORDS),
        40,
        |_| format!("| a | b |\n{SHORT_A}\n{SHORT_B}\n{SHORT_C}\n\n"),
    ));
    shapes.push(looped("a block of 28 lines", lead(LEAD_WORDS), 14, |_| {
        let mut block = String::new();
        for line in 0..14 {
            let word = prose(5000 + line, 1);
            let _ = write!(block, "Step {} is checked.\n\n", word.trim());
        }
        block
    }));
    shapes
}

/// One line that never ends, said again and again: opening with a character
/// the exact rule did not search, holding an escape, or with a unit over
/// 1.6 KB.
fn unended_lines() -> Vec<Shape> {
    let sentence = "The retry budget is read from the session settings when a turn starts, \
        so changing it mid-turn has no effect until the next one. ";
    let mut shapes = Vec::new();
    for opener in ["`", "[", "{", "~", "|"] {
        let lead = format!("{}\n{opener} ", lead(LEAD_WORDS));
        shapes.push(looped(
            &format!("one line opening with {opener}"),
            lead,
            12,
            |_| sentence.to_string(),
        ));
    }
    for (name, unit) in [
        (
            "one line with an escaped quote",
            "He said \\\"the retry budget is read when a turn starts\\\" and moved on. ",
        ),
        (
            "one line with an escaped newline",
            "The retry budget is read when a turn starts.\\nThe settings are read once. ",
        ),
    ] {
        let lead = format!("{}\n", lead(LEAD_WORDS));
        shapes.push(looped(name, lead, 14, |_| unit.to_string()));
    }
    let big = prose(10_000, 285).replace('\n', " ");
    shapes.push(looped(
        "one line, a unit over 1.6 KB",
        format!("{}\n", lead(LEAD_WORDS)),
        6,
        |_| big.clone(),
    ));
    shapes
}

/// `count` characters of a script, none repeating a run of four.
fn script_lead(from: u32, span: usize, count: usize) -> String {
    let mut jitter = Jitter::new();
    (0..count)
        .map(|_| {
            let offset = u32::try_from(jitter.below(span)).expect("small");
            char::from_u32(from + offset).expect("a character")
        })
        .collect()
}

/// Text in scripts with no spaces, a loop with a counter.
fn scripts() -> Vec<Shape> {
    let mut shapes = Vec::new();
    for (name, from, span, unit) in [
        (
            "Chinese",
            0x4E00,
            3000,
            "我先检查一下配置文件的读取方式，然后再确认重试次数是否正确。",
        ),
        (
            "Japanese",
            0x3041,
            80,
            "設定ファイルは起動時に一度だけ読み込まれるので、変更には再起動が必要です。",
        ),
        (
            "Thai",
            0x0E01,
            46,
            "ฉันต้องตรวจสอบไฟล์การตั้งค่าอีกครั้งเพื่อความแน่ใจว่าถูกต้อง",
        ),
        (
            "Korean",
            0xAC00,
            2000,
            "설정 파일은 시작할 때 한 번만 읽히므로 변경하려면 다시 시작해야 합니다.",
        ),
    ] {
        let lead = format!("{}\n", script_lead(from, span, LEAD_WORDS));
        shapes.push(looped(&format!("{name}, a counter"), lead, 40, |number| {
            format!("({}) {unit}\n", number + 1)
        }));
    }
    shapes
}

/// Floods of nothing: 40 KB of one thing.
pub(super) fn floods() -> Vec<Shape> {
    let mut shapes = Vec::new();
    for (name, unit) in [
        ("dots", "."),
        ("stars", "*"),
        ("dashes", "- "),
        ("ellipsis", "…"),
        ("checks", "✅"),
        ("newlines", "\n"),
        ("spaces", " "),
        ("a rule", "-"),
    ] {
        let flood = unit.repeat(40_960 / unit.len());
        shapes.push(looped(name, lead(LEAD_WORDS), 1, |_| flood.clone()));
    }
    shapes
}
