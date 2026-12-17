//! Normalizing a history: identities kept, answers and tool results cut to their caps.

use std::sync::Arc;

use super::*;

#[test]
fn normalizing_a_loaded_transcript_keeps_message_identity() {
    let run: Arc<str> = Arc::from("run-1");
    let conversation: Arc<str> = Arc::from("session-1");
    let message = Message::user("x".repeat(MAX_USER_PROMPT_CHARS + 10))
        .stamped(Some(&run), Some(&conversation));
    let normalized = normalize_messages_default(vec![message]);
    assert_eq!(normalized.len(), 1);
    assert_eq!(normalized[0].run_id.as_deref(), Some("run-1"));
    assert_eq!(normalized[0].conversation_id.as_deref(), Some("session-1"));
}

fn text_of(message: &Message) -> &str {
    match &message.parts[0] {
        Part::Text { content } => content,
        other => panic!("not text: {other:?}"),
    }
}

#[test]
fn an_assistant_answer_under_its_cap_loads_whole() {
    // 6,871 bytes: the answer that used to come back as 4,002.
    let answer = "a".repeat(6_871);
    let loaded = normalize_messages_default(vec![Message::assistant_text(answer.clone())]);
    assert_eq!(text_of(&loaded[0]), answer);

    let widest = "\u{1F600}".repeat(MAX_ASSISTANT_TEXT_BYTES / 4);
    let loaded = normalize_messages_default(vec![Message::assistant_text(widest.clone())]);
    assert_eq!(text_of(&loaded[0]), widest, "the cap counts bytes");
}

#[test]
fn an_assistant_answer_over_its_cap_says_what_was_cut() {
    let answer = "b".repeat(MAX_ASSISTANT_TEXT_BYTES + 500);
    let loaded = normalize_messages_default(vec![Message::assistant_text(answer.clone())]);
    let text = text_of(&loaded[0]);
    assert!(text.len() <= MAX_ASSISTANT_TEXT_BYTES, "{}", text.len());
    let note_at = text.find('…').expect("a cut note");
    let kept = note_at;
    assert_eq!(
        &text[note_at..],
        format!("…[cut: {kept} of {} bytes kept]", answer.len())
    );
    assert!(answer.starts_with(&text[..note_at]));
}

#[test]
fn a_cut_never_splits_a_character() {
    let answer = "é".repeat(MAX_ASSISTANT_TEXT_BYTES);
    let loaded = normalize_messages_default(vec![Message::assistant_text(answer)]);
    let text = text_of(&loaded[0]);
    assert!(text.len() <= MAX_ASSISTANT_TEXT_BYTES);
    assert!(text.contains("bytes kept]"), "{text}");
}

#[test]
fn a_tool_result_keeps_its_own_smaller_cap_and_says_so() {
    let call = Message::new(
        Role::User,
        vec![Part::ToolResult {
            call_id: "c1".into(),
            content: "r".repeat(MAX_TOOL_RETURN_CHARS + 100).into(),
        }],
    );
    let loaded = normalize_messages_default(vec![call]);
    let Part::ToolResult { content, .. } = &loaded[0].parts[0] else {
        panic!("a tool result: {:?}", loaded[0]);
    };
    assert!(content.len() <= MAX_TOOL_RETURN_CHARS, "{}", content.len());
    assert!(
        content.ends_with(&format!("of {} bytes kept]", MAX_TOOL_RETURN_CHARS + 100)),
        "{content}"
    );
}

#[test]
fn text_within_its_cap_is_unchanged() {
    assert_eq!(truncate("short", 100), "short");
    assert_eq!(truncate("anything", 0), "");
}

/// The byte lengths `cut` leaves of `count` `a`s, a character and eight
/// `b`s, for a two-, a three- and a four-byte character and each `count`
/// from `from` to `to`: somewhere in the range the character goes across the
/// cut, and somewhere it ends at it.
fn kept(cut: impl Fn(&str) -> usize, from: usize, to: usize) -> String {
    ["é", "€", "😀"]
        .iter()
        .map(|character| {
            let lengths: Vec<String> = (from..=to)
                .map(|count| {
                    let text = format!("{}{character}bbbbbbbb", "a".repeat(count));
                    cut(&text).to_string()
                })
                .collect();
            format!("{character} {}", lengths.join(" "))
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// A cut text keeps whole characters before its note: the bytes kept, with
/// forty more `b`s, so the text is over the cap and the note leaves eleven
/// bytes of room.
#[test]
fn a_cut_text_keeps_whole_characters_before_its_note() {
    let kept_bytes = |text: &str| {
        let cut = truncate(&format!("{text}{}", "b".repeat(40)), 40);
        cut.split('…').next().map_or(0, str::len)
    };
    assert_eq!(
        kept(kept_bytes, 7, 11),
        "é 11 11 11 10 11, € 11 11 9 10 11, 😀 11 8 9 10 11"
    );
}
