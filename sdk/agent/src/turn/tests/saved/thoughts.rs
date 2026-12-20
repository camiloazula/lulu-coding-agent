//! Saved-turn tests of a thought: its two ends always, the thought whole when
//! its request ended badly or it is long, redacted everywhere, and gone with
//! its turn.
use capabilities_core::{TraceEntry, TraceLine};
use serde_json::Value;

use super::{replayed, sent, thinking, Held, Rec};
use crate::conversation::sent::Version;
use crate::turn::trace::{TURN_MAX_BYTES, WHOLE_THOUGHT_BYTES};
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

/// The version lines that hold a text, by key.
fn thought_lines(rec: &Rec) -> Vec<(&str, &str)> {
    rec.lines
        .iter()
        .filter_map(|line| match &line.entry {
            TraceEntry::Version {
                key,
                body: Value::String(text),
            } => Some((key.as_str(), text.as_str())),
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
    let key = Version::of_text(&thought).to_string();
    let kept = thought_lines(&rec);
    assert_eq!(kept.len(), 1, "one version line for the thought");
    assert_eq!(kept[0], (key.as_str(), thought.as_str()));
    assert!(turn_refs(&rec).contains(&key), "the turn refers to it");
    let back = read_back(&held, &rec);
    assert!(back.starts_with("thought line 0:"), "{back}");
    assert!(
        back.trim_end()
            .ends_with("thought line 799: weighing what the model will do next"),
        "its tail is in the turn's line too: {back}"
    );
    assert!(back.contains("bytes not kept"), "{back}");
}

#[test]
fn a_thought_the_run_stopped_or_a_stream_that_broke_is_kept_whole_at_any_size() {
    let thought = thought_of(120);
    assert!(thought.len() < WHOLE_THOUGHT_BYTES);
    for ending in [RequestEnding::Stopped, RequestEnding::Failed] {
        let (_, rec) = recorded_turn(&thought, ending, None);
        let kept = thought_lines(&rec);
        let expected = (ending == RequestEnding::Stopped).then_some(thought.as_str());
        assert_eq!(kept.first().map(|(_, text)| *text), expected, "{ending:?}");
    }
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

/// What the repeat watches saw of a request's stream is kept in its log
/// entry, with what it quotes of the model redacted, and a request that has
/// none keeps no field.
#[test]
fn what_the_watches_saw_is_kept_with_the_request_and_redacted() {
    use crate::{
        LoopFound, RepeatRule, TopLine, WatchOff, WatchOffWhy, WatchReport, WatchView,
        WatchedStream,
    };
    let key = format!("sk-proj-{}", "A1b2C3d4".repeat(6));
    let report = WatchReport {
        rules: 1,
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
                text: format!("the key is {key} and it is said again"),
            }),
            blank_run: 3,
        }),
        text: None,
        fired: Some(LoopFound {
            stream: WatchedStream::Thinking,
            rule: RepeatRule::Paragraph,
            at: 100,
            period: 90,
            copies: 3,
            sample: format!("use {key} now"),
        }),
    };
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
    let body = rec
        .lines
        .iter()
        .find_map(|line| match &line.entry {
            TraceEntry::Turn { body, .. } => Some(body.clone()),
            _ => None,
        })
        .unwrap();
    let written = body.to_string();
    assert!(!written.contains("A1b2C3d4"), "no secret: {written}");
    let kept = &body["log"]["requests"][0]["watch"];
    assert_eq!(kept["rules"], 1);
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
