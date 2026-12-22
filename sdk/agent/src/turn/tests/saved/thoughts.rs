//! Saved-turn tests of a thought: its two ends always, the thought whole when
//! its request ended badly or it is long, redacted everywhere, and gone with
//! its turn.
use capabilities_core::{TraceEntry, TraceLine};
use serde_json::Value;

use super::{replayed, sent, thinking, Held, Rec};
use crate::conversation::sent::Version;
use crate::turn::trace::{PIECE_BYTES, TURN_MAX_BYTES, WHOLE_THOUGHT_BYTES};
use crate::turn::Block;
use crate::{AgentEvent, RequestEnding};
use model::StopReason;

/// `count` lines of a thought, each `thought line N: ` and filler.
fn thought_of(count: usize) -> String {
    (0..count)
        .map(|n| {
            [
                "thought line ",
                &n.to_string(),
                ": weighing what the model will do next\n",
            ]
            .concat()
        })
        .collect()
}

/// The end of request `n`, as `ending` and `stop` say.
fn ended(n: u32, ending: RequestEnding, stop: Option<StopReason>) -> AgentEvent {
    ended_as(n, ending, stop, None)
}

/// The end of request `n` that stopped by the run, with a `watch` report.
fn ended_with(n: u32, ending: RequestEnding, watch: Option<Box<crate::WatchReport>>) -> AgentEvent {
    ended_as(n, ending, None, watch)
}

fn ended_as(
    n: u32,
    ending: RequestEnding,
    stop: Option<StopReason>,
    watch: Option<Box<crate::WatchReport>>,
) -> AgentEvent {
    AgentEvent::RequestEnd {
        n,
        ending,
        usage: model::Usage::default(),
        cache_reported: false,
        usage_reported: false,
        first_token_ms: Some(5),
        stop,
        broke: None,
        watch,
    }
}

/// A turn that thought `thought` in one request that ended as asked, and
/// was recorded as run `r1`.
fn recorded_turn(thought: &str, ending: RequestEnding, stop: Option<StopReason>) -> (Held, Rec) {
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(5, &sent(1, "You are lulu.", false));
    held.on(10, &thinking(thought));
    held.on(20, &ended(1, ending, stop));
    held.on(30, &super::done());
    held.on(40, &super::idle());
    let mut rec = Rec::default();
    rec.turn_ended(&held, 0, "r1");
    (held, rec)
}

/// The version lines that hold a thought, by key.
fn thought_lines(rec: &Rec) -> Vec<(&str, &str)> {
    rec.lines
        .iter()
        .filter_map(|line| match &line.entry {
            TraceEntry::Version { key, body } => body
                .get("thought")
                .and_then(Value::as_str)
                .map(|text| (key.as_str(), text)),
            _ => None,
        })
        .collect()
}

/// The refs of the turn's line.
fn turn_refs(rec: &Rec) -> Vec<String> {
    rec.lines
        .iter()
        .find_map(|line| match &line.entry {
            TraceEntry::Turn { refs, .. } => Some(refs.clone()),
            _ => None,
        })
        .expect("a turn line")
}

/// The body of the turn's line.
fn turn_body(rec: &Rec) -> Value {
    rec.lines
        .iter()
        .find_map(|line| match &line.entry {
            TraceEntry::Turn { body, .. } => Some(body.clone()),
            _ => None,
        })
        .expect("a turn line")
}

/// What the thought of turn 0 reads back as.
fn read_back(held: &Held, rec: &Rec) -> String {
    let back = replayed(held, &[("go", "r1")], &rec.read());
    back.transcript
        .turn_view(0)
        .unwrap()
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Thinking { text, .. } => Some(text.clone()),
            _ => None,
        })
        .expect("a thought")
}

#[test]
fn a_long_thought_on_a_request_at_the_length_limit_is_kept_whole_with_its_tail() {
    let thought = thought_of(800);
    assert!(thought.len() > 40_000);
    let (held, rec) = recorded_turn(
        &thought,
        RequestEnding::Answered,
        Some(StopReason::MaxTokens),
    );
    let key = Version::of_thought(&thought).to_string();
    let kept = thought_lines(&rec);
    assert_eq!(kept.len(), 1, "one version line for the thought");
    assert_eq!(kept[0], (key.as_str(), thought.as_str()));
    assert!(turn_refs(&rec).contains(&key), "the turn refers to it");
    // Read back, the thought is the whole one, not its two ends.
    assert_eq!(read_back(&held, &rec), thought);
    let line = turn_body(&rec);
    let block = &line["blocks"].as_array().unwrap()[1];
    assert_eq!(block["whole"], key.as_str());
    assert_eq!(block["whole_of"], thought.len());
    assert!(
        block["text"].as_str().unwrap().len() < 2_048 + 1,
        "its first lines stay in the turn's line: {block}"
    );
    assert!(
        block["tail"]["text"]
            .as_str()
            .unwrap()
            .trim_end()
            .ends_with("thought line 799: weighing what the model will do next"),
        "and its last: {block}"
    );
}

#[test]
fn a_thought_past_the_piece_limit_keeps_its_first_piece_and_says_how_long_it_was() {
    let thought = thought_of(2_500);
    assert!(thought.len() > PIECE_BYTES);
    let (held, rec) = recorded_turn(
        &thought,
        RequestEnding::Answered,
        Some(StopReason::MaxTokens),
    );
    let kept = thought_lines(&rec);
    assert_eq!(kept.len(), 1);
    assert!(kept[0].1.len() <= PIECE_BYTES);
    assert!(thought.starts_with(kept[0].1));
    assert_eq!(kept[0].0, Version::of_thought(kept[0].1).to_string());
    let body = turn_body(&rec);
    let block = &body["blocks"].as_array().unwrap()[1];
    assert_eq!(block["whole_of"], thought.len());
    let back = read_back(&held, &rec);
    assert!(back.starts_with(kept[0].1.trim_end()), "{back}");
    let left = thought.len() - kept[0].1.len();
    assert!(
        back.ends_with(&format!("[… {left} bytes not kept …]")),
        "it says what the cut left out: {}",
        &back[back.len().saturating_sub(80)..]
    );
}

#[test]
fn a_thought_the_run_stopped_or_a_request_that_failed_is_kept_whole_at_any_size() {
    let thought = thought_of(120);
    assert!(thought.len() < WHOLE_THOUGHT_BYTES);
    for ending in [RequestEnding::Stopped, RequestEnding::Failed] {
        let (_, rec) = recorded_turn(&thought, ending, None);
        let kept = thought_lines(&rec);
        assert_eq!(
            kept.first().map(|(_, text)| *text),
            Some(thought.as_str()),
            "{ending:?}"
        );
    }
}

/// A turn cancelled in the middle of a request has no end for it: what it
/// thought is the thought of a request that did not answer.
#[test]
fn a_thought_of_a_request_cancelled_before_it_ended_is_kept_whole() {
    let thought = thought_of(120);
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(5, &sent(1, "You are lulu.", false));
    held.on(10, &thinking(&thought));
    held.on(20, &super::super::support::stopped());
    held.on(30, &super::idle());
    let mut rec = Rec::default();
    rec.turn_ended(&held, 0, "r1");
    let kept = thought_lines(&rec);
    assert_eq!(kept.first().map(|(_, text)| *text), Some(thought.as_str()));
    assert!(turn_refs(&rec).contains(&kept[0].0.to_string()));
}

/// A request of the turn's three that ends at the length limit (or is
/// stopped) is the only one whose thought is kept whole.
#[test]
fn only_the_thought_of_the_request_that_ended_badly_gets_a_version_line() {
    let thoughts: Vec<String> = (0..3)
        .map(|n| thought_of(60).replace("thought line", &format!("request {n} thought line")))
        .collect();
    for (stop, ending) in [
        (Some(StopReason::MaxTokens), RequestEnding::Answered),
        (None, RequestEnding::Stopped),
    ] {
        let mut held = Held::new();
        held.begin(0, "go");
        for (at, thought) in thoughts.iter().enumerate() {
            let n = u32::try_from(at + 1).unwrap();
            let base = u64::from(n) * 100;
            let id = format!("c{n}");
            held.on(base, &sent(n, "You are lulu.", true));
            held.on(base + 10, &thinking(thought));
            held.on(base + 20, &super::start_read(&id, "src/lib.rs"));
            let bad = n == 2;
            held.on(
                base + 30,
                &ended_as(
                    n,
                    if bad { ending } else { RequestEnding::Answered },
                    if bad { stop.clone() } else { None },
                    None,
                ),
            );
            held.on(base + 40, &super::end_ok(&id));
        }
        held.on(1_000, &super::done());
        held.on(1_100, &super::idle());
        let mut rec = Rec::default();
        rec.turn_ended(&held, 0, "r1");
        let kept = thought_lines(&rec);
        assert_eq!(kept.len(), 1, "{ending:?}");
        assert_eq!(kept[0].1, thoughts[1]);
        let body = turn_body(&rec);
        let wholes: Vec<bool> = body["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|block| block["block"] == "thinking")
            .map(|block| block.get("whole").is_some())
            .collect();
        assert_eq!(wholes, [false, true, false], "{ending:?}");
    }
}

/// A thought a length limit cut and the next request went on with is one
/// block, kept whole once; the continuing request's own end does not matter.
#[test]
fn a_thought_carried_across_the_length_limit_is_kept_whole_as_one() {
    let first = thought_of(80);
    let rest = thought_of(40).replace("thought line", "and on, thought line");
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(5, &sent(1, "You are lulu.", false));
    held.on(10, &thinking(&first));
    held.on(
        20,
        &ended(1, RequestEnding::Answered, Some(StopReason::MaxTokens)),
    );
    held.on(25, &sent(2, "You are lulu.", false));
    held.on(30, &thinking(&rest));
    held.on(
        40,
        &ended(2, RequestEnding::Answered, Some(StopReason::EndTurn)),
    );
    held.on(50, &super::done());
    held.on(60, &super::idle());
    let mut rec = Rec::default();
    rec.turn_ended(&held, 0, "r1");
    let kept = thought_lines(&rec);
    assert_eq!(kept.len(), 1, "one thought, one version line");
    assert_eq!(kept[0].1, format!("{first}{rest}"));
}

/// The long thoughts that were not at a bad request share 256 KB, the
/// newest first; the one that was is kept besides.
#[test]
fn long_thoughts_share_a_budget_per_turn_newest_first() {
    let long = |n: usize| {
        format!(
            "request {n}
{}",
            "x".repeat(60 * 1024)
        )
    };
    let mut held = Held::new();
    held.begin(0, "go");
    for n in 1..=6_u32 {
        let base = u64::from(n) * 100;
        let id = format!("c{n}");
        held.on(base, &sent(n, "You are lulu.", true));
        held.on(base + 10, &thinking(&long(n as usize)));
        held.on(base + 20, &super::start_read(&id, "src/lib.rs"));
        let stop = (n == 1).then_some(StopReason::MaxTokens);
        held.on(base + 30, &ended(n, RequestEnding::Answered, stop));
        held.on(base + 40, &super::end_ok(&id));
    }
    held.on(1_000, &super::done());
    held.on(1_100, &super::idle());
    let mut rec = Rec::default();
    rec.turn_ended(&held, 0, "r1");
    let kept: Vec<&str> = thought_lines(&rec)
        .iter()
        .map(|(_, text)| text.lines().next().unwrap())
        .collect();
    // Four of 60 KB fit 256 KB: the four newest, and the first, whose
    // request was at the length limit.
    assert_eq!(
        kept,
        [
            "request 1",
            "request 3",
            "request 4",
            "request 5",
            "request 6"
        ]
    );
}

#[test]
fn a_thought_of_eight_kilobytes_is_kept_whole_whatever_became_of_its_request() {
    let thought = thought_of(200);
    assert!(thought.len() >= WHOLE_THOUGHT_BYTES);
    let (_, rec) = recorded_turn(&thought, RequestEnding::Answered, Some(StopReason::EndTurn));
    assert_eq!(thought_lines(&rec).len(), 1);
}

#[test]
fn an_ordinary_thought_keeps_its_two_ends_and_no_version_line() {
    let thought = thought_of(60);
    assert!((2_048..WHOLE_THOUGHT_BYTES).contains(&thought.len()));
    let (held, rec) = recorded_turn(&thought, RequestEnding::Answered, Some(StopReason::EndTurn));
    assert!(thought_lines(&rec).is_empty());
    assert!(turn_refs(&rec)
        .iter()
        .all(|key| Version::parse(key).is_some()));
    let back = read_back(&held, &rec);
    assert!(back.starts_with("thought line 0:"), "{back}");
    assert!(back.contains("thought line 59:"), "its tail: {back}");
    assert!(!back.contains("thought line 30:"), "not the middle: {back}");
    assert!(back.contains("bytes not kept"), "{back}");
}

#[test]
fn a_thought_the_ends_cover_is_kept_whole_in_the_turns_line_and_has_no_version_line() {
    let (held, rec) = recorded_turn("Say hello.\nThen stop.", RequestEnding::Stopped, None);
    assert!(thought_lines(&rec).is_empty(), "the turn's line holds it");
    assert_eq!(read_back(&held, &rec), "Say hello.\nThen stop.");
}

#[test]
fn a_secret_in_a_thought_is_scrubbed_in_its_head_its_tail_and_its_whole() {
    let key = format!("sk-proj-{}", "A1b2C3d4".repeat(6));
    let middle = thought_of(200);
    let thought = format!("first: {key}\n{middle}middle: {key}\nlast: {key}\n");
    let (_, rec) = recorded_turn(&thought, RequestEnding::Stopped, None);
    assert_eq!(thought_lines(&rec).len(), 1);
    let written: String = rec
        .lines
        .iter()
        .map(|line: &TraceLine| serde_json::to_string(line).unwrap())
        .collect();
    assert!(!written.contains("A1b2C3d4"), "no secret in any line");
    assert!(written.contains("last: "), "the tail is there");
}

/// A turn of hundreds of calls with long results, past what a turn's line
/// holds, that also thought long on a request at the length limit.
#[test]
fn a_turn_past_the_size_of_its_line_keeps_its_thought_whole() {
    let thought = thought_of(800);
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(5, &sent(1, "You are lulu.", false));
    held.on(10, &thinking(&thought));
    held.on(
        20,
        &ended(1, RequestEnding::Answered, Some(StopReason::MaxTokens)),
    );
    let mut put_in = 0;
    for call in 0..400 {
        let id = format!("c{call}");
        held.on(
            30 + call,
            &super::start_read(&id, &format!("src/{call}.rs")),
        );
        let result = format!("{call}: {}", "a line of what the file says\n".repeat(120));
        put_in += result.len();
        held.on(
            500 + call,
            &AgentEvent::ToolEnd {
                call_id: id,
                result,
                held: None,
            },
        );
    }
    assert!(put_in > 2 * TURN_MAX_BYTES, "more than the line may hold");
    held.on(1_000, &super::done());
    held.on(1_100, &super::idle());
    let mut rec = Rec::default();
    rec.turn_ended(&held, 0, "r1");
    let line = rec
        .lines
        .iter()
        .find(|line| matches!(line.entry, TraceEntry::Turn { .. }))
        .map(|line| serde_json::to_string(line).unwrap())
        .unwrap();
    assert!(line.len() < 2 * TURN_MAX_BYTES, "shrunk: {}", line.len());
    let kept = thought_lines(&rec);
    assert_eq!(kept.len(), 1, "the thought is a line of its own");
    assert_eq!(kept[0].1, thought);
    assert!(turn_refs(&rec).contains(&kept[0].0.to_string()));
}

/// A turn with one request, stopped by the run with `report`, recorded as
/// run `r1`.
fn turn_with_report(report: crate::WatchReport) -> (Held, Rec) {
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(5, &sent(1, "You are lulu.", false));
    held.on(10, &thinking("A short thought."));
    held.on(
        20,
        &ended_with(1, RequestEnding::Stopped, Some(Box::new(report))),
    );
    held.on(30, &super::done());
    held.on(40, &super::idle());
    let mut rec = Rec::default();
    rec.turn_ended(&held, 0, "r1");
    (held, rec)
}

/// A report that quotes `line` as the line said most and `sample` as the
/// start of the loop, each `cut` or not.
fn report_quoting(line: &str, sample: &str, cut: bool) -> crate::WatchReport {
    use crate::{
        LoopFound, RepeatRule, StalePeak, TopLine, WatchOff, WatchOffWhy, WatchReport, WatchView,
        WatchedStream,
    };
    WatchReport {
        rules: 2,
        think_limit: Some(512),
        max_tokens: Some(10_240),
        thought_bytes: 5_000,
        text_bytes: 0,
        thinking: Some(WatchView {
            off: Some(WatchOff {
                why: WatchOffWhy::ToolCallText,
                at: 40,
            }),
            in_fence: false,
            top_line: Some(TopLine {
                copies: 2,
                text: line.to_string(),
                cut,
            }),
            blank_run: 3,
            stale: Some(StalePeak {
                streak: 41,
                streak_at: 77,
                tally: 52,
                tally_at: 90,
                chorus: 6,
                chorus_at: 120,
                template: 7,
                template_at: 150,
            }),
        }),
        text: None,
        fired: Some(LoopFound {
            stream: WatchedStream::Thinking,
            rule: RepeatRule::Paragraph,
            at: 100,
            period: 90,
            copies: 3,
            sample: sample.to_string(),
            cut,
        }),
    }
}

/// What the repeat watches saw of a request's stream is kept in its log
/// entry, with what it quotes of the model redacted, and a request that has
/// none keeps no field.
#[test]
fn what_the_watches_saw_is_kept_with_the_request_and_redacted() {
    let key = format!("sk-proj-{}", "A1b2C3d4".repeat(6));
    let report = report_quoting(
        &format!("the key is {key} and it is said again"),
        &format!("use {key} now"),
        false,
    );
    let (_, rec) = turn_with_report(report);
    let body = turn_body(&rec);
    let written = body.to_string();
    assert!(!written.contains("A1b2C3d4"), "no secret: {written}");
    let kept = &body["log"]["requests"][0]["watch"];
    assert_eq!(kept["rules"], 2);
    assert_eq!(kept["fired"]["rule"], "paragraph");
    assert_eq!(kept["thinking"]["off"]["why"], "tool_call_text");
    assert_eq!(kept["thinking"]["top_line"]["copies"], 2);
    assert!(kept["fired"]["sample"]
        .as_str()
        .unwrap()
        .starts_with("use "));
    let (_, plain) = recorded_turn("A thought.", RequestEnding::Answered, None);
    assert!(
        !plain
            .lines
            .iter()
            .any(|line| serde_json::to_string(line).unwrap().contains("\"watch\"")),
        "a request with no report keeps no field"
    );
}

/// A quote the report cut loses its last word, which the cut may have split;
/// one it did not cut keeps all; a cut one with no word break is kept to its
/// limit instead of emptied.
#[test]
fn a_quote_loses_its_last_word_only_when_it_was_cut() {
    let quoted = |cut, line: &str, sample: &str| {
        let (_, rec) = turn_with_report(report_quoting(line, sample, cut));
        let body = turn_body(&rec);
        let kept = &body["log"]["requests"][0]["watch"];
        (
            kept["thinking"]["top_line"]["text"]
                .as_str()
                .unwrap()
                .to_string(),
            kept["fired"]["sample"].as_str().unwrap().to_string(),
        )
    };
    assert_eq!(
        quoted(false, "one two three", "four five six"),
        ("one two three".to_string(), "four five six".to_string())
    );
    assert_eq!(
        quoted(true, "one two thr", "four five si"),
        ("one two".to_string(), "four five".to_string())
    );
    let word = "w".repeat(300);
    let (line, sample) = quoted(true, &word, &word);
    assert_eq!(line.len(), crate::run::TOP_LINE_CHARS, "kept to its limit");
    assert_eq!(sample.len(), crate::run::SAMPLE_CHARS);
}

/// A report that does not read (another build's rule, a damaged field) is
/// no report: the turn it sits in still loads.
#[test]
fn a_watch_report_that_does_not_read_never_drops_the_turn() {
    let (held, rec) = turn_with_report(report_quoting("a line", "a loop", false));
    for damage in [
        |watch: &mut Value| watch["fired"]["rule"] = Value::from("from_a_later_build"),
        |watch: &mut Value| watch["thinking"]["off"]["why"] = Value::from("someday"),
        |watch: &mut Value| watch["fired"]["stream"] = Value::from(7),
        |watch: &mut Value| *watch = Value::from("garbage"),
        |watch: &mut Value| *watch = Value::Null,
    ] {
        let mut damaged = Rec::default();
        damaged.lines.clone_from(&rec.lines);
        for line in &mut damaged.lines {
            if let TraceEntry::Turn { body, .. } = &mut line.entry {
                damage(&mut body["log"]["requests"][0]["watch"]);
            }
        }
        let back = replayed(&held, &[("go", "r1")], &damaged.read());
        let view = back.transcript.turn_view(0).expect("the turn loads");
        assert!(view.blocks.iter().any(|block| matches!(
            block,
            Block::Thinking { text, .. } if text == "A short thought."
        )));
        assert!(
            turn_body(&again(&back))
                .pointer("/log/requests/0/watch")
                .is_none(),
            "read as no report"
        );
    }
    // Undamaged, it reads.
    let back = replayed(&held, &[("go", "r1")], &rec.read());
    assert!(turn_body(&again(&back))
        .pointer("/log/requests/0/watch")
        .is_some());
}

/// The record of turn 0 of `held`, written again.
fn again(held: &Held) -> Rec {
    let mut rec = Rec::default();
    rec.turn_ended(held, 0, "r1");
    rec
}
