use super::*;
use crate::turn::{BlockKind, ToolStatus, TurnBlock};
use serde_json::Value;

/// `app` drawn as the run loop draws it: the open sheet refreshed first, so
/// the draw itself only reads.
pub(crate) fn draw(app: &mut App, frame: &mut crate::runtime::terminal::Frame) {
    app.refresh_panel();
    render(app, frame);
}

/// The detail view drawn as the run loop draws it: fitted to the frame's
/// screen first, so the draw itself only reads.
pub(crate) fn draw_detail(app: &mut App, frame: &mut crate::runtime::terminal::Frame) {
    let area = frame.area();
    app.fit_detail(area.width, area.height);
    detail_rows::render(app, frame);
}

fn test_app() -> App {
    App::new(
        Some(agent::ModelRef::new(
            agent::ProviderName::openai(),
            "test-model",
        )),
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

/// The live line of a turn `Working`, no light on it, `esc stop` shown.
fn line<'a>(spinner: &'a str, elapsed: &'a str, out_tok: u32) -> WorkingLine<'a> {
    WorkingLine {
        spinner,
        label: "Working",
        glint: 0..0,
        elapsed,
        out_tok,
        stop: stop(),
    }
}

fn thinking() -> TurnBlock {
    TurnBlock::Thinking {
        text: "…".into(),
        elapsed_ms: None,
    }
}

#[test]
fn narrow_working_row_keeps_interrupt_hint() {
    let line = working_line(line("⠋", "12s", 1_024), 36);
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
    let elapsed = crate::format::whole_seconds(14);
    let line = working_line(line(Glyph::spinner(0), &elapsed, 3_150), 120);
    let text = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>();
    assert_eq!(text, "  ⠋ Working  14s · 3.1k tokens · esc stop");
}

/// The first second of a turn reads `0s`, in the unit the counter keeps
/// ticking in, never `0ms`; before a turn starts there is no counter.
#[test]
fn a_turn_that_just_started_reads_zero_seconds() {
    let elapsed = working_elapsed(Some(std::time::Instant::now()));
    assert_eq!(elapsed, "0s");
    let line = working_line(line(Glyph::spinner(0), &elapsed, 0), 120);
    let text = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>();
    assert_eq!(text, "  ⠋ Working  0s · esc stop");
    assert_eq!(working_elapsed(None), "");
}

/// §7's width tiers: 100 and up full, 60 to 99 compact, under 60 minimal.
#[test]
fn the_width_tiers_break_at_100_and_60_columns() {
    assert_eq!(WidthTier::of(120), WidthTier::Full);
    assert_eq!(WidthTier::of(100), WidthTier::Full);
    assert_eq!(WidthTier::of(99), WidthTier::Compact);
    assert_eq!(WidthTier::of(60), WidthTier::Compact);
    assert_eq!(WidthTier::of(59), WidthTier::Minimal);
    assert_eq!(WidthTier::of(0), WidthTier::Minimal);
}

/// The status row is inside the input box, under the text and a rule, idle
/// or streaming. An open panel or palette takes its place inside the box,
/// and nothing is drawn under the box.
#[test]
fn an_open_list_takes_the_status_rows_place_in_the_box() {
    let mut app = test_app();
    // The sections from the box's text rows to its bottom border.
    let inside = |app: &App| -> Vec<(Section, u16)> {
        let layout = compute_chrome(app, 1, 0, 0);
        let from = layout
            .sections
            .iter()
            .position(|(listed, _)| *listed == Section::Input)
            .unwrap();
        layout.sections[from..from + 4].to_vec()
    };
    let box_rows = vec![
        (Section::Input, 1),
        (Section::Rule, 1),
        (Section::Status, 1),
        (Section::SepBot, 1),
    ];
    assert_eq!(inside(&app), box_rows, "idle");
    app.turn.is_streaming = true;
    assert_eq!(inside(&app), box_rows, "streaming");
    app.turn.is_streaming = false;
    app.panel = crate::panels::ActivePanel::settings(crate::panels::PermissionsSheet::new(
        capability_permission::Mode::Manual,
    ));
    for (what, list) in [("panel", Section::Panel), ("palette", Section::Palette)] {
        if list == Section::Palette {
            app.panel = crate::panels::ActivePanel::None;
            app.composer.input_buf = "/mo".to_string();
        }
        let layout = compute_chrome(&app, 1, 0, 0);
        let rows = layout.height_of(list);
        assert!(rows > 0, "{what}");
        assert_eq!(layout.height_of(Section::Status), 0, "{what}");
        assert_eq!(
            inside(&app),
            vec![
                (Section::Input, 1),
                (Section::Rule, 1),
                (list, rows),
                (Section::SepBot, 1),
            ],
            "{what}"
        );
        assert_eq!(
            layout.sections.last().map(|(listed, _)| *listed),
            Some(Section::SepBot),
            "{what}: nothing under the box"
        );
    }
}

/// A list inside the box gives up its own two borders: the box's rule and
/// bottom border stand for them.
#[test]
fn a_list_inside_the_box_gives_up_its_own_borders() {
    let mut app = test_app();
    app.panel = crate::panels::ActivePanel::settings(crate::panels::PermissionsSheet::new(
        capability_permission::Mode::Manual,
    ));
    let layout = compute_chrome(&app, 1, 0, 0);
    assert_eq!(
        layout.height_of(Section::Panel),
        app.panel.height(app.screen_rows) - 2
    );
}

/// Short of rows, the live block gives up its rows first, then the open
/// panel; the input and the box's borders keep theirs.
#[test]
fn a_short_screen_shrinks_the_live_block_then_the_panel() {
    let mut app = test_app();
    app.conversation.transcript.active_block = Some(thinking());
    app.panel = crate::panels::ActivePanel::settings(crate::panels::PermissionsSheet::new(
        capability_permission::Mode::Manual,
    ));
    let layout = compute_chrome(&app, 1, 3, 0);
    let panel = layout.height_of(Section::Panel);
    let height = |heights: &[u16], section| {
        let at = layout
            .sections
            .iter()
            .position(|(listed, _)| *listed == section)
            .unwrap();
        heights[at]
    };

    let full = layout.heights_within(layout.total);
    assert_eq!(height(&full, Section::Active), 3);
    assert_eq!(height(&full, Section::Panel), panel);

    let no_live = layout.heights_within(layout.total - 3);
    assert_eq!(height(&no_live, Section::Active), 0);
    assert_eq!(height(&no_live, Section::Panel), panel);

    let short = layout.heights_within(layout.total - 5);
    assert_eq!(height(&short, Section::Active), 0);
    assert_eq!(height(&short, Section::Panel), panel - 2);
    for section in [Section::SepTop, Section::Input, Section::SepBot] {
        assert_eq!(height(&short, section), 1);
    }
    assert_eq!(short.iter().sum::<u16>(), layout.total - 5);
}

/// Short of rows with the command list open, the list gives up its rows
/// before the input or the box's borders give up any.
#[test]
fn a_short_screen_shrinks_the_command_list_first() {
    let mut app = test_app();
    let height = |layout: &ChromeLayout, heights: &[u16], section| {
        let at = layout
            .sections
            .iter()
            .position(|(listed, _)| *listed == section)
            .unwrap();
        heights[at]
    };

    app.composer.input_buf = "/".to_string();
    let layout = compute_chrome(&app, 1, 0, 0);
    let palette = layout.height_of(Section::Palette);
    assert!(palette > 1, "the command list is open");
    let one_short = layout.heights_within(layout.total - 1);
    assert_eq!(height(&layout, &one_short, Section::Palette), palette - 1);
    // The blank row above the box and the rule inside it give up theirs
    // before the list gives up its last.
    let spare = layout.height_of(Section::InputMargin) + layout.height_of(Section::Rule);
    let no_list = layout.heights_within(layout.total - palette - spare);
    assert_eq!(height(&layout, &no_list, Section::Palette), 0);
    assert_eq!(height(&layout, &no_list, Section::Rule), 0);
    for section in [Section::SepTop, Section::Input, Section::SepBot] {
        assert_eq!(height(&layout, &no_list, section), 1, "{section:?}");
    }
}

/// Short of rows, an open sheet that is not on a short screen (here, no
/// screen is known) gives up rows down to what it needs to be used (its
/// filter, one list row, its keys); then the blank rows, the queued message,
/// the live line and the input's extra rows give up theirs before it gives
/// up any more. The input keeps one row and the status row its row.
#[test]
fn a_short_screen_keeps_a_sheet_usable_before_the_rest_of_the_live_area() {
    let mut app = test_app();
    app.panel = crate::panels::ActivePanel::settings(crate::panels::PermissionsSheet::new(
        capability_permission::Mode::Manual,
    ));
    app.start_stream();
    app.turn
        .pending_user_msgs
        .push_back(crate::app::PendingMsg {
            text: "and the docs".to_string(),
            images: Vec::new(),
        });
    let layout = compute_chrome(&app, 8, 0, 0);
    let panel = layout.height_of(Section::Panel);
    assert_eq!(
        app.panel.least_height(app.screen_rows),
        2 + 1 + 1 + 1,
        "borders, filter, a row, keys"
    );
    // Inside the box its borders are the box's rule and bottom border.
    let least = 1 + 1 + 1;
    let layout = &layout;
    let within = |rows: u16| {
        let heights = layout.heights_within(rows);
        move |section: Section| {
            layout
                .sections
                .iter()
                .position(|(listed, _)| *listed == section)
                .map_or(0, |at| heights[at])
        }
    };

    let short = within(layout.total - (panel - least));
    assert_eq!(short(Section::Panel), least);
    for (section, rows) in [
        (Section::WorkingTailSep, 1),
        (Section::Working, 1),
        (Section::Queue, 1),
        (Section::InputMargin, 1),
        (Section::Input, 8),
    ] {
        assert_eq!(short(section), rows, "{section:?} keeps its rows");
    }

    // Two blank rows, the rule, the queue, the live line and seven input rows
    // go next.
    let rest = 2 + 1 + 1 + 1 + 7;
    let shorter = within(layout.total - (panel - least) - rest);
    assert_eq!(shorter(Section::Panel), least);
    for section in [
        Section::WorkingTailSep,
        Section::Working,
        Section::Queue,
        Section::InputMargin,
        Section::Rule,
    ] {
        assert_eq!(shorter(section), 0, "{section:?}");
    }
    assert_eq!(shorter(Section::Input), 1);

    // Only then does the sheet give up more; the input box never does.
    let shortest = within(layout.total - (panel - least) - rest - 1);
    assert_eq!(shortest(Section::Panel), least - 1);
    for section in [Section::SepTop, Section::Input, Section::SepBot] {
        assert_eq!(shortest(section), 1, "{section:?}");
    }
}

/// Short of rows, a question card keeps its title and its choices in its
/// borders: the input's extra rows and the rest of the live area go first.
#[test]
fn a_short_screen_keeps_a_questions_title_and_choices() {
    let mut app = test_app();
    app.start_stream();
    app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
        1,
        "bash",
        serde_json::json!({ "command": "cargo test" }),
    ));
    let layout = compute_chrome(&app, 4, 0, 0);
    let least = question_card::least_height(&app);
    assert_eq!(least, 2 + 1 + 3, "borders, title, three choices");
    let heights = layout.heights_within(3 + 1 + least);
    let at = |section: Section| {
        layout
            .sections
            .iter()
            .position(|(listed, _)| *listed == section)
            .map_or(0, |at| heights[at])
    };
    assert_eq!(at(Section::Question), least);
    assert_eq!(at(Section::Input), 1);
    assert_eq!(at(Section::Status), 1);
    assert_eq!(at(Section::Working), 0);
}

#[test]
fn working_section_reserves_exactly_one_row() {
    let mut app = test_app();
    app.turn.is_streaming = true;

    let layout = compute_chrome(&app, 1, 0, 0);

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

    let layout = compute_chrome(&app, 1, 0, 0);

    assert_eq!(layout.height_of(Section::Working), 1);
    assert_eq!(layout.height_of(Section::WorkingTailSep), 1);
    assert_eq!(layout.height_of(Section::InputMargin), 0);
    assert_eq!(layout.height_of(Section::SepTop), 1);
}

#[test]
fn approval_leading_blank_replaces_working_tail_separator() {
    let mut app = test_app();
    app.turn.is_streaming = true;
    app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(1, "read", Value::Null));

    let layout = compute_chrome(&app, 1, 0, 0);

    assert_eq!(layout.height_of(Section::WorkingTailSep), 0);
    // Blank, border, title, a one-row preview, three choices, border, the
    // keys row, blank.
    assert_eq!(layout.height_of(Section::Question), 10);
    assert_eq!(layout.height_of(Section::InputMargin), 0);
}

#[test]
fn idle_output_has_one_separator_before_input_chrome() {
    let mut app = test_app();
    app.turn.is_streaming = false;
    app.conversation.last_pushed_was_blank = false;

    let layout = compute_chrome(&app, 1, 0, 0);

    assert_eq!(layout.height_of(Section::Working), 0);
    assert_eq!(layout.height_of(Section::InputMargin), 1);
    assert_eq!(layout.height_of(Section::SepTop), 1);
}

#[test]
fn idle_input_reuses_existing_scrollback_margin() {
    let mut app = test_app();
    app.turn.is_streaming = false;
    app.conversation.last_pushed_was_blank = true;

    let layout = compute_chrome(&app, 1, 0, 0);

    assert_eq!(layout.height_of(Section::InputMargin), 0);
    assert_eq!(layout.height_of(Section::SepTop), 1);
}

#[test]
fn working_has_one_separator_after_active_content() {
    let mut app = test_app();
    app.turn.is_streaming = true;
    app.conversation.transcript.active_block = Some(thinking());
    app.conversation.last_pushed_was_blank = true;

    let active_rows = u16::try_from(active_lines(&app, 80).len()).unwrap();
    let layout = compute_chrome(&app, 1, active_rows, 0);

    assert_eq!(layout.height_of(Section::WorkingSep), 1);
    assert_eq!(layout.height_of(Section::Working), 1);
}

#[test]
fn working_reuses_existing_scrollback_separator() {
    let mut app = test_app();
    app.turn.is_streaming = true;
    app.conversation.last_pushed_was_blank = true;

    let layout = compute_chrome(&app, 1, 0, 0);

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
    assert!(app.conversation.transcript.active_block.is_none());
    let layout = compute_chrome(&app, 1, 0, 0);
    assert_eq!(
        layout.height_of(Section::Active),
        0,
        "no empty live-region row is reserved when nothing is in flight"
    );
}

#[test]
fn active_section_present_with_an_in_flight_block() {
    let mut app = test_app();
    app.conversation.transcript.active_block = Some(TurnBlock::ToolCall {
        label: crate::registration::label_of("bash", &Value::Null),
        call_id: "c1".into(),
        name: "bash".into(),
        args: Value::Null,
        status: ToolStatus::Running,
        result: None,
        progress: agent::turn::Progress::default(),
        elapsed_ms: None,
    });
    let active_rows = u16::try_from(active_lines(&app, 80).len()).unwrap();
    let layout = compute_chrome(&app, 1, active_rows, 0);
    assert_eq!(layout.height_of(Section::Active), active_rows);
    assert!(active_rows > 0);
}

/// A text tail that draws nothing yet (only a line break so far) is not an
/// item: no live row and no separator above it, one before the live line.
#[test]
fn a_blank_text_tail_reserves_only_one_separator_before_working() {
    let mut app = test_app();
    app.turn.is_streaming = true;
    app.conversation.transcript.active_block = Some(TurnBlock::Text { text: "\n".into() });
    app.conversation.last_pushed_kind = Some(BlockKind::Thinking);
    app.conversation.last_pushed_was_blank = false;

    let active_rows = u16::try_from(active_lines(&app, 80).len()).unwrap();
    let layout = compute_chrome(&app, 1, active_rows, 0);

    assert_eq!(active_rows, 0, "a blank tail draws no row");
    assert_eq!(layout.height_of(Section::ActiveSep), 0);
    assert_eq!(layout.height_of(Section::Active), 0);
    assert_eq!(layout.height_of(Section::WorkingSep), 1);
}

/// Assistant text streams into the live area (§9.8): the block still being
/// written is the Active section, one blank row from the thought printed
/// above it and one from the live line.
#[test]
fn streaming_text_is_drawn_live_one_blank_row_from_each_neighbour() {
    let mut app = test_app();
    app.turn.is_streaming = true;
    app.conversation.transcript.active_block = Some(TurnBlock::Text {
        text: "partial response".into(),
    });
    app.conversation.last_pushed_kind = Some(BlockKind::Thinking);
    app.conversation.last_pushed_was_blank = false;

    let lines = active_lines(&app, 80);
    let active_rows = u16::try_from(lines.len()).unwrap();
    let layout = compute_chrome(&app, 1, active_rows, 0);

    let text: Vec<String> = lines
        .iter()
        .map(|line| {
            line.spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect()
        })
        .collect();
    assert_eq!(text, ["  partial response"]);
    assert_eq!(layout.height_of(Section::ActiveSep), 1);
    assert_eq!(layout.height_of(Section::Active), 1);
    assert_eq!(layout.height_of(Section::WorkingSep), 1);
}

#[test]
fn active_sep_skipped_when_scrollback_already_ends_blank() {
    // A thinking block opens right after the echoed prompt, whose
    // mandatory trailing blank already sits in scrollback.
    let mut app = test_app();
    app.conversation.transcript.active_block = Some(thinking());
    app.conversation.last_pushed_kind = Some(BlockKind::UserBar);
    app.conversation.last_pushed_was_blank = true;
    let active_rows = u16::try_from(active_lines(&app, 80).len()).unwrap();
    let layout = compute_chrome(&app, 1, active_rows, 0);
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
    app.conversation.transcript.active_block = Some(thinking());
    app.conversation.last_pushed_kind = Some(BlockKind::Steps);
    app.conversation.last_pushed_was_blank = false;
    let active_rows = u16::try_from(active_lines(&app, 80).len()).unwrap();
    let layout = compute_chrome(&app, 1, active_rows, 0);
    assert_eq!(layout.height_of(Section::ActiveSep), 1);
}

/// The sections present, top to bottom.
fn order(layout: &ChromeLayout) -> Vec<Section> {
    layout
        .sections
        .iter()
        .map(|(section, _)| *section)
        .collect()
}

/// With no aside open the layout is what it was: no card, no blank row.
#[test]
fn no_aside_reserves_no_rows() {
    let app = test_app();
    let layout = compute_chrome(&app, 1, 0, 0);
    assert_eq!(layout.height_of(Section::Aside), 0);
    assert_eq!(layout.height_of(Section::AsideSep), 0);
}

/// While a turn runs, the live line's tail separator is the card's blank
/// above; the card sits after it, and one blank row parts it from the input.
#[test]
fn the_aside_sits_under_the_live_line_and_over_the_input() {
    let mut app = test_app();
    app.start_stream();
    app.conversation.last_pushed_was_blank = true;
    let layout = compute_chrome(&app, 1, 0, 6);

    assert_eq!(layout.height_of(Section::Aside), 6);
    assert_eq!(layout.height_of(Section::AsideSep), 0, "the tail separator");
    assert_eq!(layout.height_of(Section::WorkingTailSep), 1);
    assert_eq!(layout.height_of(Section::InputMargin), 1);
    let sections = order(&layout);
    let at = |section| {
        sections
            .iter()
            .position(|listed| *listed == section)
            .unwrap()
    };
    assert!(at(Section::Working) < at(Section::WorkingTailSep));
    assert!(at(Section::WorkingTailSep) < at(Section::Aside));
    assert!(at(Section::Aside) < at(Section::InputMargin));
    assert!(at(Section::InputMargin) < at(Section::SepTop));
}

/// Idle, the card needs its own blank row above only when scrollback does
/// not already end in one.
#[test]
fn an_idle_aside_adds_its_blank_row_only_when_scrollback_has_none() {
    let mut app = test_app();
    app.conversation.last_pushed_was_blank = true;
    assert_eq!(
        compute_chrome(&app, 1, 0, 6).height_of(Section::AsideSep),
        0
    );

    app.conversation.last_pushed_was_blank = false;
    let layout = compute_chrome(&app, 1, 0, 6);
    assert_eq!(layout.height_of(Section::AsideSep), 1);
    let sections = order(&layout);
    let at = |section| {
        sections
            .iter()
            .position(|listed| *listed == section)
            .unwrap()
    };
    assert!(at(Section::AsideSep) < at(Section::Aside));
}

/// A question owns the blank rows around it, so the card goes under it and
/// adds none above.
#[test]
fn an_aside_goes_under_a_question() {
    let mut app = test_app();
    app.start_stream();
    app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
        1,
        "bash",
        serde_json::json!({ "command": "cargo test" }),
    ));
    let layout = compute_chrome(&app, 1, 0, 6);

    assert_eq!(layout.height_of(Section::AsideSep), 0);
    assert_eq!(layout.height_of(Section::WorkingTailSep), 0);
    let sections = order(&layout);
    let at = |section| {
        sections
            .iter()
            .position(|listed| *listed == section)
            .unwrap()
    };
    assert!(at(Section::Question) < at(Section::Aside));
}

/// On a short screen the card gives up its answer's rows after the blank rows
/// and the rule, before the live line and the input, and keeps its
/// borders, its keys row and its question (`aside_card::least_height`).
#[test]
fn a_short_screen_keeps_the_asides_question() {
    let mut app = test_app();
    app.start_stream();
    app.open_aside("why?");
    let layout = compute_chrome(&app, 1, 0, 8);
    let least = aside_card::least_height(&app);
    assert_eq!(least, 4, "borders, keys row, the question");
    let wanted = layout.total;
    // The two blank rows, the rule and four of the card's eight: seven rows
    // short. Then the card can give no more, and the live line goes.
    for (short, card, working) in [(7, 4, 1), (8, 4, 0)] {
        let heights = layout.heights_within(wanted - short);
        let at = |section: Section| {
            layout
                .sections
                .iter()
                .position(|(listed, _)| *listed == section)
                .map_or(0, |at| heights[at])
        };
        assert_eq!(at(Section::Aside), card, "{short} short");
        assert_eq!(at(Section::Working), working, "{short} short");
        assert_eq!(at(Section::Input), 1, "{short} short");
        assert_eq!(at(Section::Status), 1, "{short} short");
    }
}

/// Short of rows, the reasoning's live tail gives up its oldest rows first:
/// the `✻ Thinking…` row and the newest reasoning stay, and with one row
/// left only the `Thinking…` row does (§7).
#[test]
fn the_reasoning_tail_gives_up_its_rows_before_the_thinking_row() {
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;

    let mut app = test_app();
    app.turn.is_streaming = true;
    app.conversation.transcript.active_block = Some(TurnBlock::Thinking {
        text: "one\ntwo\nthree".into(),
        elapsed_ms: None,
    });
    let lines = active_lines(&app, 40);
    let tail = active_rows::tail_rows(&app, 40);
    assert_eq!(tail, 3);
    assert_eq!(lines.len(), 4);

    let drawn = |height: u16| {
        let area = Rect::new(0, 0, 40, height);
        let mut buffer = Buffer::empty(area);
        let mut frame = crate::runtime::terminal::Frame::for_test(&mut buffer);
        render_active(&mut frame, area, lines.clone(), tail);
        (0..height)
            .map(|y| {
                (0..40)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_string()
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(drawn(2), ["  ✻ Thinking…", "    three"]);
    assert_eq!(drawn(1), ["  ✻ Thinking…"]);
}

/// The light enters a word on the left one cell a frame, leaves on the
/// right, then rests before the next sweep (§7).
#[test]
fn the_light_sweeps_a_word_then_rests() {
    let bands: Vec<_> = (0..10).map(|frame| glint_band(7, frame)).collect();
    assert_eq!(
        bands,
        [0..1, 0..2, 0..3, 1..4, 2..5, 3..6, 4..7, 5..7, 6..7, 0..0]
    );
    let cycle = 9 + 15;
    assert!((9..cycle).all(|frame| glint_band(7, frame).is_empty()));
    assert_eq!(glint_band(7, cycle), 0..1, "the next sweep");
    assert!(glint_band(7, resting_frame(7)).is_empty());
    assert!(glint_band(0, 0).is_empty());
}

/// The word is bold `accent`; the cells under the light are bold `glint`.
#[test]
fn the_word_under_the_light_is_bold_glint() {
    let spans = activity_spans("⠋", "Reading", 2..5);
    let text: Vec<(&str, ratatui::style::Color)> = spans
        .iter()
        .map(|span| (span.content.as_ref(), span.style.fg.unwrap()))
        .collect();
    let theme = theme();
    assert_eq!(
        text,
        [
            ("⠋ ", theme.accent),
            ("Re", theme.accent),
            ("adi", theme.glint),
            ("ng", theme.accent),
        ]
    );
    assert!(spans[1..]
        .iter()
        .all(|span| span.style.add_modifier.contains(Modifier::BOLD)));
    assert_eq!(activity_spans("⠋", "Reading", 0..0).len(), 2, "no light");
}
