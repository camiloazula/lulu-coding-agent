//! Messages: a user message with images, and the ids stamped on a message.

use super::*;

fn img() -> Part {
    Part::Image {
        media_type: "image/png".into(),
        data: "AAAA".into(),
    }
}

#[test]
fn user_with_images_no_images_matches_user() {
    let first = Message::user_with_images("hello", vec![]);
    let second = Message::user("hello");
    assert_eq!(first.role, Role::User);
    assert_eq!(first.parts.len(), 1);
    assert!(matches!(&first.parts[0], Part::Text { content } if content.as_ref() == "hello"));
    assert_eq!(first.parts.len(), second.parts.len());
}

#[test]
fn user_with_images_text_leads_then_images() {
    let message = Message::user_with_images("describe", vec![img(), img()]);
    assert_eq!(message.parts.len(), 3);
    assert!(matches!(&message.parts[0], Part::Text { content } if content.as_ref() == "describe"));
    assert!(matches!(message.parts[1], Part::Image { .. }));
    assert!(matches!(message.parts[2], Part::Image { .. }));
}

#[test]
fn user_with_images_empty_text_is_image_only() {
    // No empty text part (some vision providers reject it) when only images.
    let message = Message::user_with_images("", vec![img()]);
    assert_eq!(message.parts.len(), 1);
    assert!(matches!(message.parts[0], Part::Image { .. }));
}

#[test]
fn user_with_images_empty_text_no_images_keeps_text_part() {
    let message = Message::user_with_images("", vec![]);
    assert_eq!(message.parts.len(), 1);
    assert!(matches!(&message.parts[0], Part::Text { content } if content.is_empty()));
}

#[test]
fn unstamped_message_keeps_the_original_wire_shape() {
    let json = serde_json::to_value(Message::user("hi")).unwrap();
    assert_eq!(
        json,
        serde_json::json!({"role": "user", "parts": [{"type": "text", "content": "hi"}]})
    );
}

#[test]
fn a_message_saved_before_the_ids_existed_loads_without_them() {
    let message: Message = serde_json::from_value(serde_json::json!({
        "role": "assistant",
        "parts": [{"type": "text", "content": "old"}]
    }))
    .unwrap();
    assert!(message.run_id.is_none());
    assert!(message.conversation_id.is_none());
    assert_eq!(message.text_content(), "old");
}

#[test]
fn stamped_ids_round_trip() {
    let run: Arc<str> = Arc::from("run-1");
    let conversation: Arc<str> = Arc::from("session-1");
    let message = Message::user("hi").stamped(Some(&run), Some(&conversation));
    let back: Message = serde_json::from_str(&serde_json::to_string(&message).unwrap()).unwrap();
    assert_eq!(back.run_id.as_deref(), Some("run-1"));
    assert_eq!(back.conversation_id.as_deref(), Some("session-1"));
}

#[test]
fn stamping_with_none_keeps_an_existing_id() {
    let conversation: Arc<str> = Arc::from("session-1");
    let message = Message::user("hi")
        .stamped(None, Some(&conversation))
        .stamped(None, None);
    assert_eq!(message.conversation_id.as_deref(), Some("session-1"));
    assert!(message.run_id.is_none());
}
