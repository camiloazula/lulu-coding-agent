//! The loops a thought can take: each shape the exact rule missed
//! (`docs/design/engines.md`, "A thought that repeats itself is stopped before
//! its limit"), and the floods that say nothing. Each is a lead of real prose
//! (the leads are files of `run/tests/thoughts/leads/`) and then the loop, so
//! a shape says where it began, and how soon after that it has to be cut.
//!
//! Every loop runs to at least 16 KB, and no name in one comes round again:
//! the meter is held to loops that go on, and not to the ones it could only
//! read by waiting for a copy it has not been given.

use std::fmt::Write as _;

/// The leads: about 225 words each, in the voice of a thought, none of them
/// a thought that repeats.
pub(super) const LEAD_GROUNDING: &str =
    include_str!("../../../tests/thoughts/leads/lead_grounding.txt");
pub(super) const LEAD_WATCH: &str = include_str!("../../../tests/thoughts/leads/lead_watch.txt");
pub(super) const LEAD_CONFIG: &str = include_str!("../../../tests/thoughts/leads/lead_config.txt");
pub(super) const LEAD_ZH: &str = include_str!("../../../tests/thoughts/leads/lead_zh.txt");

/// How far into a loop a loop that the streak reads is cut at the latest, in
/// bytes: a hundred words said four times, and the copies it takes to say
/// them that many times.
pub(super) const STREAK_ROOM: usize = 2_500;

/// How far into a loop a loop that the tally reads is cut at the latest, in
/// bytes (it says a little that is new in every copy, and the tally has to
/// wait for what falls away from it).
pub(super) const TALLY_ROOM: usize = 8_500;

/// How far into a loop a short block with a thing or two that is new in each
/// copy is cut at the latest, in bytes: the chorus (or the tally, where the
/// lines are long) reads it once the block has been said three times and the
/// new lines have been outweighed.
pub(super) const NEW_ROOM: usize = 3_200;

/// What a flood of one letter or digit of three or four bytes takes: a word
/// is ten or eight of them, so a hundred words said four times is as many
/// bytes as a flood of `a` takes in characters, and more.
pub(super) const MULTIBYTE_ROOM: usize = 3_600;

/// What a flood of nothing takes: the wordless run, and the character that
/// ends it.
pub(super) const FLOOD_ROOM: usize = 2048 + 4;

/// How far into its loop a unit of 37 letters is cut at the latest: the streak
/// needs a hundred words of it said four times, and a word is 16 of its
/// letters.
const UNIT_ROOM: usize = 4_100;

/// The bytes a loop runs to at the least.
const LOOP_BYTES: usize = 16_384;

/// A thought that looped: its text, where the loop began, and how far into
/// it the thought has to be cut.
pub(super) struct Shape {
    pub(super) name: String,
    pub(super) text: String,
    pub(super) loop_at: usize,
    pub(super) room: usize,
}

impl Shape {
    /// A thought that looped from byte `loop_at` of `text`.
    pub(super) fn at(name: &str, text: String, loop_at: usize, room: usize) -> Self {
        Self {
            name: name.to_string(),
            text,
            loop_at,
            room,
        }
    }

    /// Whether the loop says something that is new in every copy, so that
    /// the tally or the chorus reads it, and the streak does not (the streak
    /// reads the rest, and the exact rule and the wordless run read some of
    /// those).
    pub(super) fn says_something_new(&self) -> bool {
        self.room > STREAK_ROOM && self.room != UNIT_ROOM && self.room != MULTIBYTE_ROOM
    }

    /// `lead`, and then `copies` copies at the least, and as many more as make
    /// the loop 16 KB.
    pub(super) fn looped(
        name: &str,
        lead: &str,
        copies: usize,
        room: usize,
        copy: impl FnMut(usize) -> String,
    ) -> Self {
        Self::after(name, lead, looped(copies, copy), room)
    }

    /// `lead` and then `body`, the loop.
    fn after(name: &str, lead: &str, body: String, room: usize) -> Self {
        Self {
            name: name.to_string(),
            text: format!("{lead}{body}"),
            loop_at: lead.len(),
            room,
        }
    }
}

/// `copies` copies at the least, and as many more as make the loop 16 KB.
fn looped(copies: usize, mut copy: impl FnMut(usize) -> String) -> String {
    let mut body = String::new();
    let mut number = 0;
    while (number < copies || body.len() < LOOP_BYTES) && number < 4_000 {
        body.push_str(&copy(number));
        number += 1;
    }
    body
}

/// A small deterministic source of numbers, so a jittery loop is the same
/// every run.
pub(super) struct Jitter(u64);

impl Jitter {
    pub(super) fn new() -> Self {
        Self::seeded(0x9E37_79B9_7F4A_7C15)
    }

    pub(super) fn seeded(seed: u64) -> Self {
        Self(seed)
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

pub(super) const SHORT_A: &str = "Wait, the check says 11.";
pub(super) const SHORT_B: &str = "But I counted 5 plugins.";
pub(super) const SHORT_C: &str = "Let me look again.";
const LONG_A: &str =
    "The grounding check says the search found 11 hits for plugins, which is not what I reported.";
const LONG_B: &str =
    "But I counted the plugin crates in the workspace manifest and there are exactly 5 of them.";
const LONG_C: &str =
    "Let me look at the grep output again and work out what pattern would give 11 instead of 5.";

/// Every loop of the tests but the floods of nothing and the unbroken runs.
pub(super) fn loops() -> Vec<Shape> {
    let mut shapes = jittery_loops();
    shapes.extend(new_name_loops());
    shapes.extend(script_loops());
    shapes.extend(super::chorus::chorus_loops());
    shapes.extend(super::template::template_loops());
    shapes.extend(super::template::turning_template_loops());
    shapes
}

/// Loops with no exact copy of lines: the blank lines move, a counter rises,
/// a word changes, the phrasing changes; and what switched the exact rule off
/// or made it need far more copies.
fn jittery_loops() -> Vec<Shape> {
    let lead = LEAD_GROUNDING;
    let mut jitter = Jitter::new();
    let block = || format!("{SHORT_A}\n{SHORT_B}\n{SHORT_C}\n\n");
    let mut shapes = vec![
        Shape::looped("short lines, one blank line", lead, 60, STREAK_ROOM, |_| {
            block()
        }),
        Shape::looped(
            "short lines, blank lines change",
            lead,
            60,
            STREAK_ROOM,
            |_| {
                let blanks = "\n".repeat(1 + jitter.below(3));
                format!("{SHORT_A}\n{SHORT_B}\n{SHORT_C}\n{blanks}")
            },
        ),
    ];
    shapes.push(Shape::looped(
        "long lines, blank lines change",
        lead,
        30,
        STREAK_ROOM,
        |_| {
            let blanks = "\n".repeat(1 + jitter.below(2));
            format!("{LONG_A}\n\n{LONG_B}\n{blanks}{LONG_C}\n\n")
        },
    ));
    shapes.push(Shape::looped(
        "a counter on the first line",
        lead,
        60,
        STREAK_ROOM,
        |number| {
            format!(
                "Attempt {}: {SHORT_A}\n{SHORT_B}\n{SHORT_C}\n\n",
                number + 1
            )
        },
    ));
    shapes.push(Shape::looped(
        "a counter on the last long line",
        lead,
        30,
        STREAK_ROOM,
        |number| format!("{LONG_A}\n{LONG_B}\n{LONG_C} (pass {})\n\n", number + 1),
    ));
    shapes.push(Shape::looped(
        "one word changes",
        lead,
        60,
        STREAK_ROOM,
        |_| {
            let word = jitter.pick(&["again", "once more", "closer", "carefully", "now"]);
            format!("{SHORT_A}\n{SHORT_B}\nLet me look {word}.\n\n")
        },
    ));
    shapes.push(Shape::looped(
        "a spiral: a line, then one of two",
        lead,
        40,
        STREAK_ROOM,
        |number| format!("{LONG_A}\n{}\n", [LONG_B, LONG_C][number % 2]),
    ));
    shapes.push(Shape::looped(
        "a spiral: a line, then something new",
        lead,
        40,
        TALLY_ROOM,
        |number| {
            let name = jitter.pick(&["tokio", "serde", "clap", "regex", "anyhow", "tracing"]);
            let file = 1 + jitter.below(999);
            format!(
                "{LONG_A}\nNovel remark number {number} about {name} and file {file}.rs is new here.\n"
            )
        },
    ));
    shapes.push(Shape::looped(
        "the three lines in any order",
        lead,
        30,
        TALLY_ROOM,
        |_| {
            let mut lines = [LONG_A, LONG_B, LONG_C];
            for at in [2, 1] {
                lines.swap(at, jitter.below(at + 1));
            }
            format!("{}\n\n", lines.join("\n"))
        },
    ));
    shapes.push(Shape::looped(
        "a paraphrase spiral",
        lead,
        120,
        PARAPHRASE_ROOM,
        |_| paraphrase(&mut jitter),
    ));
    // The line breaks move: the same sentences, rewrapped.
    let words = [LONG_A, LONG_B, LONG_C].join(" ");
    shapes.push(Shape::looped(
        "rewrapped",
        lead,
        30,
        STREAK_ROOM,
        |number| {
            let end = if number % 5 == 4 { '\n' } else { ' ' };
            format!("{words}{end}")
        },
    ));
    shapes.extend(after_exemptions());
    shapes.extend(unended_lines());
    shapes
}

/// The paraphrase spiral says something new at most of its seams, and the
/// tally has to wait for the copies in which it has said each phrasing.
const PARAPHRASE_ROOM: usize = 9_500;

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
/// copies: a tool call written as text, an unclosed fence, a table row, a
/// block of more than 24 lines.
fn after_exemptions() -> Vec<Shape> {
    let copy = |_: usize| format!("{SHORT_A}\n{SHORT_B}\n{SHORT_C}\n\n");
    let mut shapes = Vec::new();
    for (name, opener) in [
        (
            "after a tool call opener",
            "I could write <tool_call> here.\n\n",
        ),
        (
            "after an unclosed fence",
            "Here is the file:\n```rust\nfn main() {}\n\n",
        ),
    ] {
        let lead = format!("{LEAD_GROUNDING}{opener}");
        shapes.push(Shape::looped(name, &lead, 60, STREAK_ROOM, copy));
    }
    shapes.push(Shape::looped(
        "a block with a table row",
        LEAD_GROUNDING,
        60,
        STREAK_ROOM,
        |_| format!("| a | b |\n{SHORT_A}\n{SHORT_B}\n{SHORT_C}\n\n"),
    ));
    const FILES: [&str; 14] = [
        "run_request",
        "runner_builder",
        "close",
        "shutdown_boundary",
        "driver",
        "iteration",
        "error",
        "event",
        "sink",
        "finish",
        "final_report",
        "guards",
        "call_guards",
        "gathering",
    ];
    shapes.push(Shape::looped(
        "a block of 28 lines",
        LEAD_GROUNDING,
        14,
        STREAK_ROOM,
        |_| {
            let mut block = String::new();
            for file in FILES {
                let _ = writeln!(block, "Step {file}.rs is checked.\n");
            }
            block
        },
    ));
    shapes
}

/// One line that never ends, said again and again: opening with a character
/// the exact rule did not search, holding an escape, or with a unit over
/// 1.6 KB.
fn unended_lines() -> Vec<Shape> {
    let sentence = "The retry budget is read from the session settings when a turn starts, \
        so changing it mid-turn has no effect until the next one. ";
    let mut shapes = Vec::new();
    for opener in ["`", "{"] {
        let lead = format!("{LEAD_GROUNDING}\n{opener} ");
        shapes.push(Shape::looped(
            &format!("one line opening with {opener}"),
            &lead,
            30,
            STREAK_ROOM,
            |_| sentence.to_string(),
        ));
    }
    let lead = format!("{LEAD_GROUNDING}\n");
    shapes.push(Shape::looped(
        "one line with an escaped quote",
        &lead,
        30,
        STREAK_ROOM,
        |_| {
            "He said \\\"the retry budget is read when a turn starts\\\" and moved on. ".to_string()
        },
    ));
    // A whole paragraph on one line, eight times.
    let big = LEAD_CONFIG.replace('\n', " ");
    shapes.push(Shape::looped(
        "one line, a unit over 1.6 KB",
        &lead,
        8,
        TALLY_ROOM,
        |_| big.clone(),
    ));
    shapes.push(Shape::looped(
        "a long passage, 226 words, with a counter",
        LEAD_GROUNDING,
        8,
        TALLY_ROOM,
        |number| format!("Pass {}.\n{LEAD_CONFIG}", number + 1),
    ));
    shapes
}

/// The names of plugins, none of them said twice: a loop that names one new
/// thing in each copy never has one come round.
const PLUGIN_NAMES: &str = "slack jira stripe figma asana trello zendesk hubspot intercom mixpanel \
    segment datadog grafana pagerduty opsgenie airtable dropbox gitlab bitbucket confluence salesforce \
    shopify twilio sendgrid mailchimp discord telegram whatsapp zoom calendar gmail outlook drive sheets \
    docs maps youtube spotify twitter mastodon reddit hackernews wikipedia arxiv pubmed crossref openalex \
    zotero obsidian logseq roam todoist things omnifocus clickup monday basecamp harvest toggl clockify \
    stripe2 paypal square plaid quickbooks xero freshbooks wave gusto rippling bamboo workday greenhouse \
    lever ashby calendly doodle loom miro mural whimsical lucid canva sketch framer webflow netlify vercel \
    render flyio railway heroku cloudflare fastly akamai route53 namecheap godaddy porkbun letsencrypt \
    vault consul nomad terraform pulumi ansible chef puppet docker podman kubernetes helm argo flux \
    jenkins circleci travis buildkite drone teamcity bamboo2 octopus spinnaker launchdarkly split \
    optimizely amplitude heap posthog plausible fathom matomo sentry2 rollbar bugsnag honeybadger raygun \
    newrelic dynatrace splunk elastic kibana loki tempo jaeger zipkin honeycomb lightstep prometheus \
    thanos cortex mimir victoria influx timescale clickhouse snowflake bigquery redshift databricks dbt \
    airflow dagster prefect fivetran airbyte stitch kafka pulsar rabbitmq nats redis memcached postgres";

/// The names of plugins, none of them said twice.
pub(super) fn plugin_names() -> Vec<&'static str> {
    PLUGIN_NAMES.split_whitespace().collect()
}

/// A loop that names one new thing in each copy, or in every second one, with
/// the rest of the copy the same, or a counter, a spelled ordinal, or blank
/// lines that move; and a loop that cycles over five names it has said.
fn new_name_loops() -> Vec<Shape> {
    let lead = LEAD_GROUNDING;
    let names = plugin_names();
    let mut jitter = Jitter::seeded(21);
    let block = format!("{SHORT_A}\n{SHORT_B}\n{SHORT_C}\n");
    let long_block = format!("{LONG_A}\n{LONG_B}\n{LONG_C}\n");
    let mut shapes = vec![
        Shape::looped(
            "3 short lines + a new name each copy",
            lead,
            150,
            NEW_ROOM,
            |number| format!("{block}Maybe it counts lulu-{} too.\n\n", names[number]),
        ),
        Shape::looped(
            "3 long lines + a new name each copy",
            lead,
            80,
            NEW_ROOM,
            |number| {
                format!(
                    "{long_block}Maybe it counts lulu-{} too.\n\n",
                    names[number]
                )
            },
        ),
        Shape::looped("a new name every 2nd copy", lead, 150, NEW_ROOM, |number| {
            let name = if number % 2 == 1 {
                format!("Maybe it counts lulu-{} too.\n", names[number / 2])
            } else {
                String::new()
            };
            format!("{block}{name}\n")
        }),
    ];
    shapes.push(Shape::looped(
        "counter + new name + blank jitter",
        lead,
        150,
        TALLY_ROOM,
        |number| {
            let blanks = "\n".repeat(1 + jitter.below(3));
            format!(
                "Attempt {}: {SHORT_A}\n{SHORT_B}\nMaybe lulu-{} is one of them.\n{SHORT_C}\n{blanks}",
                number + 1,
                names[number]
            )
        },
    ));
    shapes.push(Shape::looped(
        "incident-like spiral, lockfile name",
        lead,
        100,
        NEW_ROOM,
        |number| {
            format!(
                "{SHORT_A}\n{SHORT_B}\nMaybe the grep also matched lulu-{} in the lockfile.\n{SHORT_C}\n\n",
                names[number]
            )
        },
    ));
    shapes.push(Shape::looped(
        "a spelled ordinal per copy",
        lead,
        60,
        NEW_ROOM,
        |number| {
            format!(
                "This is my {} look at it.\n{SHORT_A}\n{SHORT_B}\n{SHORT_C}\n\n",
                ordinal(number + 1)
            )
        },
    ));
    let known = [
        "lulu-brave",
        "lulu-github",
        "lulu-linear",
        "lulu-sentry",
        "lulu-notion",
    ];
    shapes.push(Shape::looped(
        "cycling over the 5 known names",
        lead,
        100,
        STREAK_ROOM,
        |number| {
            let name = known[number % 5];
            format!("Maybe the 11 includes {name}. No, {name} is one of the 5.\n{SHORT_C}\n\n")
        },
    ));
    shapes
}

/// `number` as a spelled ordinal: 23 is "twenty-third".
fn ordinal(number: usize) -> String {
    const UNITS: [&str; 20] = [
        "",
        "first",
        "second",
        "third",
        "fourth",
        "fifth",
        "sixth",
        "seventh",
        "eighth",
        "ninth",
        "tenth",
        "eleventh",
        "twelfth",
        "thirteenth",
        "fourteenth",
        "fifteenth",
        "sixteenth",
        "seventeenth",
        "eighteenth",
        "nineteenth",
    ];
    const TENS: [&str; 10] = [
        "", "", "twent", "thirt", "fort", "fift", "sixt", "sevent", "eight", "ninet",
    ];
    let (hundreds, rest) = (number / 100, number % 100);
    let head = ["", "one hundred and ", "two hundred and "][hundreds];
    match rest {
        0 => head.replace(" and ", "th").trim().to_string(),
        1..=19 => format!("{head}{}", UNITS[rest]),
        _ if rest % 10 == 0 => format!("{head}{}ieth", TENS[rest / 10]),
        _ => format!("{head}{}y-{}", TENS[rest / 10], UNITS[rest % 10]),
    }
}

/// One unbroken run of letters, digits or one short unit said again and
/// again, the words that say the same thing with nothing between them, and
/// numbers that count up.
pub(super) fn unbroken_runs() -> Vec<Shape> {
    let lead = LEAD_GROUNDING;
    let mut shapes = Vec::new();
    for (name, unit) in [
        ("aaaa", "a"),
        ("hahaha", "ha"),
        ("hmmhmm", "hmm"),
        ("0000", "0"),
        ("base64 QUJD", "QUJD"),
        ("a 37-letter unit", "abcdefghijklmnopqrstuvwxyzabcdefghijk"),
    ] {
        // (A unit of 37 letters is 16 characters of a word at a time, and
        // takes more of them to say again.)
        let room = if unit.len() > 16 {
            UNIT_ROOM
        } else {
            STREAK_ROOM
        };
        shapes.push(Shape::after(
            &format!("unbroken {name}"),
            lead,
            unit.repeat(40_960 / unit.len()),
            room,
        ));
    }
    // Digits and letters of other scripts: a number of any kind is a word, and
    // a word is at most 32 bytes.
    for (name, unit) in [
        ("full-width digits", "１"),
        ("circled digits", "①②③"),
        ("superscript two", "²"),
        ("Arabic-Indic digits", "٣"),
        ("a roman numeral letter", "Ⅻ"),
        ("a letter of four bytes", "🅰"),
    ] {
        shapes.push(Shape::after(
            &format!("unbroken {name}"),
            lead,
            unit.repeat(40_960 / unit.len()),
            MULTIBYTE_ROOM,
        ));
    }
    shapes.push(Shape::after(
        "hmm hmm hmm",
        lead,
        "hmm ".repeat(4_000),
        STREAK_ROOM,
    ));
    shapes.push(Shape::after(
        "Wait. on every line",
        lead,
        "Wait.\n".repeat(4_000),
        STREAK_ROOM,
    ));
    let counting: Vec<String> = (1..6_000).map(|number| number.to_string()).collect();
    shapes.push(Shape::after(
        "counting up: 1, 2, 3 ...",
        lead,
        counting.join(", "),
        STREAK_ROOM,
    ));
    shapes
}

/// `count` characters of a script, none repeating a run of four.
fn script_lead(from: u32, span: usize, count: usize) -> String {
    let mut jitter = Jitter::new();
    let lead: String = (0..count)
        .map(|_| {
            let offset = u32::try_from(jitter.below(span)).expect("small");
            char::from_u32(from + offset).expect("a character")
        })
        .collect();
    format!("{lead}\n")
}

/// Text in scripts with no spaces: a loop with a counter, exact lines with
/// blank lines that change, and a paraphrase spiral.
fn script_loops() -> Vec<Shape> {
    let unit = "我先检查一下配置文件的读取方式，然后再确认重试次数是否正确。";
    let mut shapes = vec![
        Shape::looped("Chinese, a counter", LEAD_ZH, 60, STREAK_ROOM, |number| {
            format!("（{}）{unit}\n", number + 1)
        }),
        Shape::looped(
            "Chinese, exact lines with blank jitter",
            LEAD_ZH,
            60,
            STREAK_ROOM,
            |number| {
                format!(
                    "检查说找到了 11 处。\n可是我数出来是 5 个插件。\n让我再看一遍。\n{}",
                    "\n".repeat(1 + number % 3)
                )
            },
        ),
    ];
    let mut jitter = Jitter::seeded(31);
    let first = [
        "检查说找到了 11 处。",
        "可是检查坚持说有 11 处。",
        "检查还是报告 11 处。",
        "嗯，检查给出的是 11。",
    ];
    let second = [
        "但我数出来是 5 个插件。",
        "清单里我只看到 5 个插件。",
        "我的计数是 5。",
        "再数一遍还是 5 个。",
    ];
    let third = [
        "让我重新想想是什么模式得到 11。",
        "也许这个模式匹配的行比我想的多。",
        "让我再看一遍 grep 的模式。",
        "什么模式会得到 11 个匹配？",
    ];
    shapes.push(Shape::looped(
        "Chinese paraphrase spiral",
        LEAD_ZH,
        150,
        TALLY_ROOM,
        |_| {
            let (one, two, three) = (
                jitter.pick(&first),
                jitter.pick(&second),
                jitter.pick(&third),
            );
            format!("{one}{two}{three}\n\n")
        },
    ));
    for (name, from, span, text) in [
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
        let lead = script_lead(from, span, 420);
        shapes.push(Shape::looped(
            &format!("{name}, a counter"),
            &lead,
            60,
            STREAK_ROOM,
            |number| format!("({}) {text}\n", number + 1),
        ));
    }
    shapes
}

/// Floods of nothing: 40 KB of one thing, after a lead.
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
        shapes.push(Shape::after(name, LEAD_GROUNDING, flood, FLOOD_ROOM));
    }
    shapes
}
