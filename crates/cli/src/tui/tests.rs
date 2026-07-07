use super::*;
use crate::turn::{BlockKind, ToolStatus, TurnBlock};
use serde_json::Value;

fn test_app() -> App {
    App::new(
        "test:model".to_string(),
        std::sync::Arc::new(config::Config::default()),
        std::sync::Arc::new(config::Config::default()),
        None,
        Vec::new(),
    )
}

fn thinking() -> TurnBlock {
    TurnBlock::Thinking {
        text: "…".into(),
        elapsed_ms: None,
        expanded: false,
    }
}

#[test]
fn active_section_absent_without_an_in_flight_block() {
    let app = test_app();
    assert!(app.active_block.is_none());
    let layout = compute_chrome(&app, 1);
    assert_eq!(
        layout.height_of(Section::Active),
        0,
        "no empty live-region row is reserved when nothing is in flight"
    );
}

#[test]
fn active_section_present_with_an_in_flight_block() {
    let mut app = test_app();
    app.active_block = Some(TurnBlock::ToolCall {
        call_id: "c1".into(),
        name: "bash".into(),
        args: Value::Null,
        status: ToolStatus::Running,
        result: None,
        elapsed_ms: None,
    });
    let layout = compute_chrome(&app, 1);
    assert_eq!(layout.height_of(Section::Active), 1);
}

#[test]
fn active_sep_skipped_when_scrollback_already_ends_blank() {
    // A thinking block opens right after the echoed prompt, whose
    // mandatory trailing blank already sits in scrollback.
    let mut app = test_app();
    app.active_block = Some(thinking());
    app.last_pushed_kind = Some(BlockKind::UserBar);
    app.last_pushed_was_blank = true;
    let layout = compute_chrome(&app, 1);
    assert_eq!(
        layout.height_of(Section::ActiveSep),
        0,
        "no second separator when scrollback already ends in a blank"
    );
}

#[test]
fn active_sep_fires_when_scrollback_does_not_end_blank() {
    // Previous block was a tool call (no trailing blank), so the active
    // thinking region does need a separator of its own.
    let mut app = test_app();
    app.active_block = Some(thinking());
    app.last_pushed_kind = Some(BlockKind::ToolCall);
    app.last_pushed_was_blank = false;
    let layout = compute_chrome(&app, 1);
    assert_eq!(layout.height_of(Section::ActiveSep), 1);
}
