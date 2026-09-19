use std::sync::Arc;

use super::{can_dispatch_queued_turn, session_user_prompts};
use crate::app::{App, PendingEngineReplyKind};
use model::{Message, Part, Role};

fn msg(role: Role, parts: Vec<Part>) -> Message {
    Message { role, parts }
}

fn text(s: &str) -> Part {
    Part::Text { content: s.into() }
}

#[test]
fn extracts_user_prompts_in_order_skipping_non_user_and_tool_results() {
    let messages = vec![
        msg(
            Role::System,
            vec![text("you are LULU - Local Coding Agent")],
        ),
        msg(Role::User, vec![text("first prompt")]),
        msg(Role::Assistant, vec![text("a reply")]),
        // Tool-result turn: User role but a ToolResult part, no Text → skip.
        msg(
            Role::User,
            vec![Part::ToolResult {
                call_id: "c1".into(),
                content: "tool output".into(),
            }],
        ),
        msg(Role::User, vec![text("  second prompt  ")]),
    ];
    assert_eq!(
        session_user_prompts(&messages),
        vec!["first prompt".to_string(), "second prompt".to_string()],
    );
}

#[test]
fn keeps_only_text_from_a_mixed_user_message() {
    // A prompt with an attached image: keep the typed text, drop the image.
    let messages = vec![msg(
        Role::User,
        vec![
            text("look at this"),
            Part::Image {
                media_type: "image/png".into(),
                data: "base64".into(),
            },
        ],
    )];
    assert_eq!(session_user_prompts(&messages), vec!["look at this"]);
}

#[test]
fn queued_turn_waits_for_deferred_config_rebuild_reply() {
    let mut app = App::new(
        Some("openai:test".parse().unwrap()),
        Arc::new(config::Config::default()),
        Arc::new(config::Config::default()),
        None,
        vec![],
    );
    assert!(can_dispatch_queued_turn(&app));

    let generation = app.begin_engine_reply(PendingEngineReplyKind::ModelChange);
    assert!(generation.is_some());
    assert!(!can_dispatch_queued_turn(&app));

    let generation = generation.unwrap();
    let resolution = app.finish_engine_reply(generation, PendingEngineReplyKind::ModelChange);
    assert_eq!(resolution, crate::app::PendingReplyResolution::Active);
    assert!(can_dispatch_queued_turn(&app));
}
