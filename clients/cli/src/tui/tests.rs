use super::*;
use crate::turn::{BlockKind, ToolStatus, TurnBlock};
use serde_json::Value;

fn test_app() -> App {
    App::new(
        Some(agent::ModelRef::new(agent::Provider::OpenAi, "test-model")),
        std::sync::Arc::new(agent::Config::default()),
        std::sync::Arc::new(agent::Config::default()),
        None,
        Vec::new(),
    )
}

/// The live line's stop key, as the running input's keymap binds it.
fn stop() -> Option<Binding> {
    crate::keymap::Keymap::input(crate::keymap::InputState {
        running: true,
        empty: true,
        ..Default::default()
    })
    .binding(Action::Stop)
}

fn thinking() -> TurnBlock {
    TurnBlock::Thinking {
        text: "…".into(),
        elapsed_ms: None,
        expanded: false,
    }
}

#[test]
fn narrow_working_row_keeps_interrupt_hint() {
    let line = working_line("⠋", "Working", "12s", 1_024, 128, stop(), 36);
    let text = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>();
    assert!(text.contains("Working"));
    assert!(text.contains("esc stop"));
    assert!(
        !text.contains("tokens"),
        "token detail yields before the hint"
    );
    assert!(crate::ui_text::line_width(&line) <= 36);
}

#[test]
fn wide_working_row_reads_counts_through_the_token_formatter() {
    let line = working_line(
        crate::glyph::Glyph::spinner(0),
        "Working",
        &crate::format::whole_seconds(14),
        1_850,
        128,
        stop(),
        120,
    );
    let text = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>();
    assert_eq!(text, "  ⠋ Working (14s · ↑1.8k ↓128 tokens · esc stop)");
}

/// The first second of a turn reads `0s`, in the unit the counter keeps
/// ticking in, never `0ms`; before a turn starts there is no counter.
#[test]
fn a_turn_that_just_started_reads_zero_seconds() {
    let elapsed = working_elapsed(Some(std::time::Instant::now()));
    assert_eq!(elapsed, "0s");
    let line = working_line(
        crate::glyph::Glyph::spinner(0),
        "Working",
        &elapsed,
        0,
        0,
        stop(),
        120,
    );
    let text = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>();
    assert_eq!(text, "  ⠋ Working (0s · esc stop)");
    assert_eq!(working_elapsed(None), "");
}

#[test]
fn working_section_reserves_exactly_one_row() {
    let mut app = test_app();
    app.turn.is_streaming = true;

    let layout = compute_chrome(&app, 1, 0);

    assert_eq!(
        layout.height_of(Section::Working),
        1,
        "Working renders as one item without reserved blank padding"
    );
}

#[test]
fn working_has_one_separator_before_input_chrome() {
    let mut app = test_app();
    app.turn.is_streaming = true;

    let layout = compute_chrome(&app, 1, 0);

    assert_eq!(layout.height_of(Section::Working), 1);
    assert_eq!(layout.height_of(Section::WorkingTailSep), 1);
    assert_eq!(layout.height_of(Section::InputMargin), 0);
    assert_eq!(layout.height_of(Section::SepTop), 1);
}

#[test]
fn approval_leading_blank_replaces_working_tail_separator() {
    let mut app = test_app();
    app.turn.is_streaming = true;
    app.turn.approval_prompt = Some(crate::app::ApprovalPrompt {
        approval_id: 1,
        tool_name: "read".into(),
        args: Value::Null,
    });

    let layout = compute_chrome(&app, 1, 0);

    assert_eq!(layout.height_of(Section::WorkingTailSep), 0);
    assert_eq!(layout.height_of(Section::Approval), 4);
    assert_eq!(layout.height_of(Section::InputMargin), 0);
}

#[test]
fn idle_output_has_one_separator_before_input_chrome() {
    let mut app = test_app();
    app.turn.is_streaming = false;
    app.conversation.last_pushed_was_blank = false;

    let layout = compute_chrome(&app, 1, 0);

    assert_eq!(layout.height_of(Section::Working), 0);
    assert_eq!(layout.height_of(Section::InputMargin), 1);
    assert_eq!(layout.height_of(Section::SepTop), 1);
}

#[test]
fn idle_input_reuses_existing_scrollback_margin() {
    let mut app = test_app();
    app.turn.is_streaming = false;
    app.conversation.last_pushed_was_blank = true;

    let layout = compute_chrome(&app, 1, 0);

    assert_eq!(layout.height_of(Section::InputMargin), 0);
    assert_eq!(layout.height_of(Section::SepTop), 1);
}

#[test]
fn working_has_one_separator_after_active_content() {
    let mut app = test_app();
    app.turn.is_streaming = true;
    app.conversation.active_block = Some(thinking());
    app.conversation.last_pushed_was_blank = true;

    let active_rows = u16::try_from(active_lines(&app, 80).len()).unwrap();
    let layout = compute_chrome(&app, 1, active_rows);

    assert_eq!(layout.height_of(Section::WorkingSep), 1);
    assert_eq!(layout.height_of(Section::Working), 1);
}

#[test]
fn working_reuses_existing_scrollback_separator() {
    let mut app = test_app();
    app.turn.is_streaming = true;
    app.conversation.last_pushed_was_blank = true;

    let layout = compute_chrome(&app, 1, 0);

    assert_eq!(
        layout.height_of(Section::WorkingSep),
        0,
        "an existing trailing blank already provides the one-item separator"
    );
    assert_eq!(layout.height_of(Section::Working), 1);
}

#[test]
fn active_section_absent_without_an_in_flight_block() {
    let app = test_app();
    assert!(app.conversation.active_block.is_none());
    let layout = compute_chrome(&app, 1, 0);
    assert_eq!(
        layout.height_of(Section::Active),
        0,
        "no empty live-region row is reserved when nothing is in flight"
    );
}

#[test]
fn active_section_present_with_an_in_flight_block() {
    let mut app = test_app();
    app.conversation.active_block = Some(TurnBlock::ToolCall {
        call_id: "c1".into(),
        name: "bash".into(),
        args: Value::Null,
        status: ToolStatus::Running,
        result: None,
        elapsed_ms: None,
    });
    let active_rows = u16::try_from(active_lines(&app, 80).len()).unwrap();
    let layout = compute_chrome(&app, 1, active_rows);
    assert_eq!(layout.height_of(Section::Active), active_rows);
    assert!(active_rows > 0);
}

#[test]
fn invisible_streaming_text_reserves_only_one_separator_before_working() {
    let mut app = test_app();
    app.turn.is_streaming = true;
    app.conversation.active_block = Some(TurnBlock::Text {
        text: "partial response".into(),
    });
    app.conversation.last_pushed_kind = Some(BlockKind::Thinking);
    app.conversation.last_pushed_was_blank = false;

    let active_rows = u16::try_from(active_lines(&app, 80).len()).unwrap();
    let layout = compute_chrome(&app, 1, active_rows);

    assert_eq!(active_rows, 0, "Text tails render through scrollback");
    assert_eq!(layout.height_of(Section::ActiveSep), 0);
    assert_eq!(layout.height_of(Section::Active), 0);
    assert_eq!(layout.height_of(Section::WorkingSep), 1);
}

#[test]
fn active_sep_skipped_when_scrollback_already_ends_blank() {
    // A thinking block opens right after the echoed prompt, whose
    // mandatory trailing blank already sits in scrollback.
    let mut app = test_app();
    app.conversation.active_block = Some(thinking());
    app.conversation.last_pushed_kind = Some(BlockKind::UserBar);
    app.conversation.last_pushed_was_blank = true;
    let active_rows = u16::try_from(active_lines(&app, 80).len()).unwrap();
    let layout = compute_chrome(&app, 1, active_rows);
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
    app.conversation.active_block = Some(thinking());
    app.conversation.last_pushed_kind = Some(BlockKind::ToolCall);
    app.conversation.last_pushed_was_blank = false;
    let active_rows = u16::try_from(active_lines(&app, 80).len()).unwrap();
    let layout = compute_chrome(&app, 1, active_rows);
    assert_eq!(layout.height_of(Section::ActiveSep), 1);
}
