//! The live area drawn: the box, each mode, the live line, and the input with its queue.

use super::*;

/// A text row of a box `width` wide: the border, one column of padding,
/// `text`, and the padding and border on the right.
fn boxed(text: &str, width: u16) -> String {
    let fill = usize::from(width) - 4 - crate::ui_text::display_width(text);
    format!("│ {text}{} │", " ".repeat(fill))
}

/// The foreground of the first cell on the status line that shows `symbol`.
fn status_fg(buffer: &Buffer, symbol: &str) -> Option<Color> {
    let y = status_y(buffer);
    (0..buffer.area.width)
        .map(|x| &buffer[(x, y)])
        .find(|cell| cell.symbol() == symbol)
        .and_then(|cell| cell.style().fg)
}

/// A new session's input is the box and nothing else: its text, a rule and
/// its status line, and the first key typed changes none of that. One row
/// short, the rule gives up its row before the input or the status line.
#[test]
fn a_new_sessions_chrome_is_the_box_and_a_short_terminal_drops_its_rule_first() {
    let mut app = status_app();
    let whole = |rows: &[String]| {
        assert!(rows[0].starts_with('╭'), "{rows:#?}");
        assert!(rows[1].starts_with("│ ❯"), "{rows:#?}");
        assert!(rows[2].starts_with('├'), "{rows:#?}");
        assert!(rows[3].starts_with("│ ‖ Manual"), "{rows:#?}");
        assert!(rows[4].starts_with('╰'), "{rows:#?}");
        assert_eq!(rows.len(), 5, "{rows:#?}");
    };
    let before = draw_live_area(&mut app, 120);
    whole(&before);
    set_input(&mut app, "h");
    let after = draw_live_area(&mut app, 120);
    whole(&after);

    let mut app = status_app();
    let height = live_area_height(&mut app, 80) - 1;
    let rows = draw_sized(80, height, |frame, _| {
        crate::tui::tests::draw(&mut app, frame);
    });
    assert!(rows[0].starts_with('╭'), "{rows:#?}");
    assert!(rows[1].starts_with("│ ❯"), "{rows:#?}");
    assert!(rows[2].starts_with("│ ‖ Manual"), "{rows:#?}");
    assert!(rows[2].contains("? keys  ◑ 42%"), "{rows:#?}");
    assert!(rows[3].starts_with('╰'), "{rows:#?}");
    assert_eq!(rows.len(), 4, "{rows:#?}");
}

/// The status line's mode is its glyph and its word, every cell of both in
/// the mode's own token (`‖ Manual`, `ϟ Auto`, `» Bypass`), at 120, 80 and
/// 50 columns; the meter turns `warn` at 80%: in dark and light.
#[test]
fn each_mode_draws_in_its_own_token_and_a_full_context_shows_warn() {
    for theme in [
        Theme::default(),
        Theme::new(Background::Light, Depth::TrueColor, DiffPalette::Standard),
    ] {
        with_theme(theme, || {
            let mut app = status_app();
            app.session_id = Some("s-1".to_string());
            for (mode, glyph, token) in [
                ("Manual", "‖", theme.mode_manual),
                ("Auto", "ϟ", theme.mode_auto),
                ("Bypass", "»", theme.mode_bypass),
            ] {
                app.session_setting_changed("s-1", "mode", mode);
                for width in [120, 80, 50] {
                    let buffer = live_area_buffer(&mut app, width);
                    let row = status_row(&buffer);
                    assert!(row.starts_with(&format!("  {glyph} {mode}   ")), "{row}");
                    let y = status_y(&buffer);
                    for x in 2..4 + u16::try_from(mode.len()).unwrap() {
                        assert_eq!(buffer[(x, y)].fg, token, "{mode} at {width}, column {x}");
                    }
                }
            }
            let buffer = live_area_buffer(&mut app, 120);
            assert_eq!(status_fg(&buffer, "◑"), Some(theme.accent));
            app.turn.context_used_tokens = 80_000;
            let buffer = live_area_buffer(&mut app, 120);
            assert!(status_row(&buffer).ends_with("◕ 80%"));
            assert_eq!(status_fg(&buffer, "◕"), Some(theme.warn));
        });
    }
}

/// Under `NO_COLOR` nothing is painted, and the three modes still read
/// apart by their glyphs alone, at every width.
#[test]
fn without_colour_each_mode_keeps_its_own_glyph() {
    let theme = Theme::new(Background::Dark, Depth::None, DiffPalette::Standard);
    with_theme(theme, || {
        let mut app = status_app();
        app.session_id = Some("s-1".to_string());
        for width in [120, 80, 50] {
            let mut glyphs = Vec::new();
            for mode in ["manual", "auto", "bypass"] {
                app.session_setting_changed("s-1", "mode", mode);
                let buffer = live_area_buffer(&mut app, width);
                let y = status_y(&buffer);
                let icon = &buffer[(2, y)];
                assert_eq!(icon.fg, Color::Reset, "{mode} at {width}");
                glyphs.push(icon.symbol().to_string());
            }
            assert_eq!(glyphs, ["‖", "ϟ", "»"], "at {width}");
        }
    });
}

/// While a turn runs, the live line sits above the input:
/// `⠋ Writing  0s · 3.1k tokens · esc stop`, the word in bold `accent`.
#[test]
fn the_live_line_shows_time_tokens_and_the_stop_key() {
    let mut app = status_app();
    app.start_stream();
    app.turn.stream_out_tokens = 3_150;
    app.turn.phase = crate::app::Phase::Writing;
    app.rest_the_light();
    for width in [120, 80, 50] {
        let buffer = live_area_buffer(&mut app, width);
        let y = (0..buffer.area.height)
            .find(|y| row_at(&buffer, *y).contains("Writing"))
            .unwrap_or_else(|| panic!("{:#?}", rows(&buffer)));
        let live = row_at(&buffer, y);
        assert!(live.contains(" Writing  "), "{width}: {live}");
        assert!(
            live.ends_with("s · 3.1k tokens · esc stop"),
            "{width}: {live}"
        );
        let label = (0..width)
            .map(|x| &buffer[(x, y)])
            .find(|cell| cell.symbol() == "W")
            .unwrap();
        assert_eq!(label.style().fg, Some(crate::theme::theme().accent));
        assert!(label
            .style()
            .add_modifier
            .contains(ratatui::style::Modifier::BOLD));
        assert!(status_row(&buffer).starts_with("  ‖ Manual"));
    }
}

/// The cells of `word` on the live line, by column.
fn word_cells(buffer: &Buffer, word: &str) -> Vec<ratatui::buffer::Cell> {
    let want: Vec<String> = word.chars().map(String::from).collect();
    for y in 0..buffer.area.height {
        let row: Vec<&ratatui::buffer::Cell> =
            (0..buffer.area.width).map(|x| &buffer[(x, y)]).collect();
        if let Some(x) = (0..row.len()).find(|x| {
            row[*x..].len() >= want.len()
                && row[*x..*x + want.len()]
                    .iter()
                    .zip(&want)
                    .all(|(cell, ch)| cell.symbol() == ch)
        }) {
            return row[x..x + want.len()]
                .iter()
                .map(|cell| (*cell).clone())
                .collect();
        }
    }
    panic!("no {word:?}:\n{:#?}", rows(buffer));
}

/// A light crosses the live line's word while lulu works (§7): mid-sweep
/// some of its cells are `glint`, every one bold. While an approval waits on
/// you the word is still, all `accent`.
#[test]
fn the_light_crosses_the_word_and_stops_while_you_are_asked() {
    let theme = crate::theme::theme();
    assert_ne!(theme.glint, theme.accent, "the light is its own colour");
    let mut app = status_app();
    app.start_stream();
    app.turn.phase = crate::app::Phase::Running;
    // Three frames into a sweep: lit for the next six frames however long
    // the draw takes.
    app.turn.phase_at = std::time::Instant::now()
        .checked_sub(std::time::Duration::from_millis(3 * crate::tui::FRAME_MS))
        .unwrap();
    let cells = word_cells(&live_area_buffer(&mut app, 120), "Running");
    assert!(cells.iter().all(|cell| cell
        .style()
        .add_modifier
        .contains(ratatui::style::Modifier::BOLD)));
    assert!(
        cells.iter().any(|cell| cell.fg == theme.glint),
        "{:?}",
        cells.iter().map(|cell| cell.fg).collect::<Vec<_>>()
    );

    app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
        1,
        "bash",
        serde_json::json!({ "command": "cargo test" }),
    ));
    let cells = word_cells(&live_area_buffer(&mut app, 120), "Running");
    assert!(
        cells.iter().all(|cell| cell.fg == theme.accent),
        "still while you are asked"
    );
}

/// Typing: the text in `text`, a known `/command` at the start in accent
/// bold, an `@path` in `tag_path`, the caret after the last character, and
/// nothing under the box and no slot on the status line: typing says nothing.
#[test]
fn typing_shows_a_known_command_and_an_at_path_in_their_colours() {
    let theme = crate::theme::theme();
    let mut app = status_app();
    set_input(&mut app, "/model x @src/main.rs now");
    let (buffer, cursor) = live_area(&mut app, 80);
    let (top, rows) = input_box(&buffer);
    let y = top + 1;
    assert_eq!(rows[1], boxed("❯ /model x @src/main.rs now", 80));
    let path = (Some(theme.tag_path), false);
    let text = (Some(theme.text), false);
    for x in 4..10 {
        assert_eq!(
            look(&buffer, x, y),
            (Some(theme.accent), true),
            "/model at {x}"
        );
    }
    assert_eq!(look(&buffer, 11, y), text, "x");
    for x in 13..25 {
        assert_eq!(look(&buffer, x, y), path, "@src/main.rs at {x}");
    }
    assert_eq!(look(&buffer, 26, y), text, "now");
    assert_eq!(cursor, Some(position(4 + 25, y)));
    assert_eq!(top + 4, buffer.area.height - 1, "the box is the last row");
    assert!(!status_row(&buffer).contains("keys"), "no slot");

    // A command that is not known yet, and an address, stay plain.
    set_input(&mut app, "/mod mail a@b.c");
    let (buffer, _) = live_area(&mut app, 80);
    let (top, _) = input_box(&buffer);
    for x in [4, 15] {
        assert_eq!(look(&buffer, x, top + 1), text, "at {x}");
    }
}

/// Continuation rows, from `shift+enter` or a soft wrap, indent under the
/// text; past 8 rows the box stops growing and shows the caret's rows.
#[test]
fn a_multi_line_input_indents_its_continuation_rows() {
    let mut app = status_app();
    set_input(&mut app, "first line\nsecond line that wraps past the edge");
    let (buffer, cursor) = live_area(&mut app, 30);
    let (top, rows) = input_box(&buffer);
    assert_eq!(
        rows,
        vec![
            border(30, '╭', '╮'),
            boxed("❯ first line", 30),
            boxed("  second line that wraps p", 30),
            boxed("  ast the edge", 30),
            border(30, '╰', '╯'),
        ]
    );
    assert_eq!(cursor, Some(position(4 + 12, top + 3)));

    let lines: Vec<String> = (1..=10).map(|n| n.to_string()).collect();
    set_input(&mut app, &lines.join("\n"));
    let (buffer, cursor) = live_area(&mut app, 30);
    let (top, rows) = input_box(&buffer);
    assert_eq!(rows.len(), 8 + 2, "{rows:#?}");
    assert_eq!(rows[1], boxed("  3", 30));
    assert_eq!(rows[8], boxed("  10", 30));
    assert_eq!(cursor, Some(position(4 + 2, top + 8)));
}

/// While a question is open the input is disabled: its own placeholder, the
/// box in `line` and its text in `hint`, no caret, and no keys of its
/// own (the question's keys are above). Typed text stays, in `hint`.
#[test]
fn a_question_disables_the_input() {
    for theme in [
        Theme::default(),
        Theme::new(Background::Light, Depth::TrueColor, DiffPalette::Standard),
    ] {
        with_theme(theme, || {
            let mut app = status_app();
            app.start_stream();
            app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
                1,
                "bash",
                serde_json::json!({ "command": "cargo test" }),
            ));
            let (buffer, cursor) = live_area(&mut app, 80);
            let (top, rows) = input_box(&buffer);
            assert_eq!(
                rows[1],
                boxed("❯ Answer the question above to continue", 80)
            );
            assert_eq!(style_at(&buffer, 0, top).fg, Some(theme.line));
            for x in [2, 4] {
                assert_eq!(style_at(&buffer, x, top + 1).fg, Some(theme.hint));
            }
            assert_eq!(cursor, None);
            // The rule and the status line are in the box, in `line` too.
            assert_eq!(style_at(&buffer, 0, top + 2).fg, Some(theme.line));
            assert_eq!(status_y(&buffer), top + 3);
            assert_eq!(top + 4, buffer.area.height - 1, "the box is the last row");

            set_input(&mut app, "/model later");
            let (buffer, _) = live_area(&mut app, 80);
            let (top, rows) = input_box(&buffer);
            assert_eq!(rows[1], boxed("❯ /model later", 80));
            assert_eq!(style_at(&buffer, 4, top + 1).fg, Some(theme.hint));
        });
    }
}

/// While a turn runs, `enter` queues (the keys sheet says so), the text leaves
/// the input for a `↳ <text>` row above the box (§5, §7: no `queued:`), and
/// the input is ready for the next message. Past five, `… N more` in hint.
#[test]
fn a_message_sent_during_a_turn_is_queued_above_the_input() {
    use crossterm::event::{KeyCode, KeyEvent};
    let mut app = status_app();
    app.start_stream();
    set_input(&mut app, "also mention it in --help");
    let (buffer, _) = live_area(&mut app, 100);
    let (top, _) = input_box(&buffer);
    assert_eq!(top + 4, buffer.area.height - 1, "nothing under the box");

    // `enter` hands the text over; the run loop parks it while the turn runs.
    let crate::events::key_events::KeyAction::Submit(text) =
        crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Enter))
    else {
        panic!("enter did not send");
    };
    app.turn
        .pending_user_msgs
        .push_back(crate::app::PendingMsg {
            text,
            images: Vec::new(),
        });
    let (buffer, cursor) = live_area(&mut app, 100);
    let (top, rows) = input_box(&buffer);
    assert_eq!(row_at(&buffer, top - 2), "  ↳ also mention it in --help");
    assert_eq!(rows[1], boxed("❯  Ask Lulu anything", 100));
    assert_eq!(cursor, Some(position(4, top + 1)));
    assert_eq!(top + 4, buffer.area.height - 1, "the box is the last row");
    // The glyph and the text are `hint`.
    let hint = crate::theme::theme().hint;
    assert_eq!(buffer[(2, top - 2)].fg, hint);
    assert_eq!(buffer[(4, top - 2)].fg, hint);

    for n in 2..=7 {
        app.turn
            .pending_user_msgs
            .push_back(crate::app::PendingMsg {
                text: format!("message {n}"),
                images: Vec::new(),
            });
    }
    let (buffer, _) = live_area(&mut app, 100);
    let (top, _) = input_box(&buffer);
    assert_eq!(row_at(&buffer, top - 2), "  … 2 more");
    assert_eq!(row_at(&buffer, top - 3), "  ↳ message 5");
}

/// The live line says `Working` only (§7): after the answer has rendered
/// and before the agent is idle, it still says so, never `Finalizing`.
#[tokio::test]
async fn the_live_line_only_ever_says_working() {
    let mut app = status_app();
    app.start_stream();
    // The answer has rendered; the agent is not idle yet.
    crate::events::agent_events::apply_agent_event(
        &mut app,
        agent::AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
    )
    .await;
    assert!(app.turn.is_streaming);
    let (buffer, _) = live_area(&mut app, 100);
    let drawn = rows(&buffer).join("\n");
    assert!(drawn.contains(" Working"), "{drawn}");
    assert!(!drawn.contains("Finalizing"), "{drawn}");
}

/// A hook that runs past 300 ms gives the live line its own word (§7): the
/// plugin's `status_message`, in bold `accent` like any phase word, and the
/// turn's own word comes back when the hook ends. The agent sends the word
/// (`AgentEvent::HookRunning`, from a slow fixture hook in the plugins
/// crate's tests); the TUI formats nothing.
#[tokio::test]
async fn a_slow_hooks_status_message_is_the_live_lines_word_until_it_ends() {
    use crate::events::agent_events::apply_agent_event;
    let mut app = status_app();
    app.start_stream();
    let args = serde_json::json!({ "command": "ls" });
    apply_agent_event(
        &mut app,
        agent::AgentEvent::ToolStart {
            name: "bash".to_string(),
            label: agent::capabilities_core::tool_label("bash", &args),
            args,
            call_id: "c1".to_string(),
        },
    )
    .await;
    assert!(draw_live_area(&mut app, 100)
        .join("\n")
        .contains(" Running  "));

    for (label, word) in [
        ("Checking the call", "Checking the call"),
        ("careful · before_tool", "careful · before_tool"),
    ] {
        apply_agent_event(
            &mut app,
            agent::AgentEvent::HookRunning {
                label: Some(label.to_string()),
            },
        )
        .await;
        app.rest_the_light();
        let buffer = live_area_buffer(&mut app, 100);
        let drawn = rows(&buffer).join("\n");
        assert!(drawn.contains(&format!(" {word}  ")), "{drawn}");
        assert!(!drawn.contains(" Running  "), "{drawn}");
        let first = word.chars().next().unwrap().to_string();
        let cell = word_cells(&buffer, word).remove(0);
        assert_eq!(cell.symbol(), first);
        assert_eq!(cell.style().fg, Some(crate::theme::theme().accent));
        assert!(cell
            .style()
            .add_modifier
            .contains(ratatui::style::Modifier::BOLD));

        apply_agent_event(&mut app, agent::AgentEvent::HookRunning { label: None }).await;
        let drawn = draw_live_area(&mut app, 100).join("\n");
        assert!(
            drawn.contains(" Running  "),
            "back to the turn's word: {drawn}"
        );
        assert!(!drawn.contains(word), "{drawn}");
    }
}

/// A queued row keeps the colours of what was typed (§7): the words in
/// `hint`, a chip in its own colour, and a row cut to the width ends in a
/// `…` that is the row's, not the chip's.
#[test]
fn a_queued_row_colours_its_chips() {
    let mut app = status_app();
    app.start_stream();
    app.turn
        .pending_user_msgs
        .push_back(crate::app::PendingMsg {
            text: "fix [Pasted text #1 · 212 lines] please".to_string(),
            images: Vec::new(),
        });
    let (buffer, _) = live_area(&mut app, 100);
    let (top, _) = input_box(&buffer);
    assert_eq!(
        row_at(&buffer, top - 2),
        "  ↳ fix [Pasted text #1 · 212 lines] please"
    );
    let current_theme = crate::theme::theme();
    assert_eq!(buffer[(4, top - 2)].fg, current_theme.hint, "the words");
    assert_eq!(
        buffer[(8, top - 2)].fg,
        current_theme.chip_paste,
        "the chip's `[`"
    );
    assert_eq!(
        buffer[(35, top - 2)].fg,
        current_theme.chip_paste,
        "the chip's `]`"
    );
    assert_eq!(
        buffer[(37, top - 2)].fg,
        current_theme.hint,
        "the words after it"
    );

    let (buffer, _) = live_area(&mut app, 30);
    let (top, _) = input_box(&buffer);
    let row = row_at(&buffer, top - 2);
    assert!(row.ends_with('…'), "{row:?}");
    let last = u16::try_from(row.chars().count() - 1).unwrap();
    assert_eq!(
        buffer[(last, top - 2)].fg,
        current_theme.hint,
        "the ellipsis is the row's"
    );
}

/// Typing a `!cmd`: red to the end of the line, the `!` and the command word
/// bold; a chip is coloured only while the composer holds it (§9.1).
#[test]
fn typing_shows_a_shell_command_in_red_and_a_held_chip_in_its_colour() {
    let theme = crate::theme::theme();
    let mut app = status_app();
    set_input(&mut app, "!cargo test -p lulu");
    let (buffer, _) = live_area(&mut app, 80);
    let (top, rows) = input_box(&buffer);
    let y = top + 1;
    assert_eq!(rows[1], boxed("❯ !cargo test -p lulu", 80));
    for x in 4..10 {
        assert_eq!(
            look(&buffer, x, y),
            (Some(theme.err), true),
            "!cargo at {x}"
        );
    }
    for x in 11..23 {
        assert_eq!(look(&buffer, x, y), (Some(theme.err), false), "args at {x}");
    }

    let mut app = status_app();
    app.composer.attachments.push(crate::app::Attachment {
        id: 1,
        part: agent::Part::Image {
            media_type: "image/png".into(),
            data: "AAAA".into(),
        },
    });
    app.composer.next_attachment_id = 2;
    set_input(&mut app, "[Image #1] [Image #2]");
    let (buffer, _) = live_area(&mut app, 80);
    let (top, _) = input_box(&buffer);
    let y = top + 1;
    for x in 4..14 {
        assert_eq!(
            look(&buffer, x, y),
            (Some(theme.chip_image), false),
            "the held image chip at {x}"
        );
    }
    for x in 15..25 {
        assert_eq!(
            look(&buffer, x, y),
            (Some(theme.text), false),
            "a chip of no attachment at {x}"
        );
    }
}

/// Empty and idle, in dark and light: a rounded box in `hint` (the input
/// has the keyboard), the prompt in `accent`, the caret in the cell before
/// the placeholder, then a rule and the status line inside the box, which
/// is the last row; an open sheet takes the status line's place in it, and
/// the box stays in `hint`.
#[test]
fn the_empty_input_is_a_rounded_box_with_its_placeholder() {
    for theme in [
        Theme::default(),
        Theme::new(Background::Light, Depth::TrueColor, DiffPalette::Standard),
    ] {
        with_theme(theme, || {
            let mut app = status_app();
            let (buffer, cursor) = live_area(&mut app, 80);
            let (top, rows) = input_box(&buffer);
            assert_eq!(
                rows,
                vec![
                    border(80, '╭', '╮'),
                    boxed("❯  Ask Lulu anything", 80),
                    border(80, '╰', '╯'),
                ]
            );
            assert_eq!(style_at(&buffer, 0, top).fg, Some(theme.hint));
            assert_eq!(style_at(&buffer, 79, top + 4).fg, Some(theme.hint));
            assert_eq!(style_at(&buffer, 2, top + 1).fg, Some(theme.accent));
            assert_eq!(style_at(&buffer, 5, top + 1).fg, Some(theme.hint));
            assert_eq!(cursor, Some(position(4, top + 1)));
            // The rule is the box's own, in its border colour, and joins its
            // sides; the status line sits under it.
            assert_eq!(row_at(&buffer, top + 2), border(80, '├', '┤'));
            for x in [0, 40, 79] {
                assert_eq!(style_at(&buffer, x, top + 2).fg, Some(theme.hint), "{x}");
            }
            assert_eq!(status_y(&buffer), top + 3);
            // The slot offers `? keys`, and nothing is under the box.
            assert!(status_row(&buffer).ends_with("? keys  ◑ 42%"));
            assert_eq!(row_at(&buffer, top + 4), border(80, '╰', '╯'));
            assert_eq!(top + 4, buffer.area.height - 1, "the box is the last row");

            // A sheet takes the keyboard inside the box, in the status
            // line's place: the box, its rule included, stays in `hint`, and
            // the sheet carries its own keys row instead of the input's.
            app.panel = super::super::ActivePanel::settings(super::super::PermissionsSheet::new(
                capability_permission::Mode::Manual,
            ));
            let (buffer, _) = live_area(&mut app, 80);
            let (top, rows) = input_box(&buffer);
            assert_eq!(rows[1], boxed("❯", 80));
            assert_eq!(row_at(&buffer, top + 2), border(80, '├', '┤'));
            assert_eq!(style_at(&buffer, 0, top).fg, Some(theme.hint));
            for x in [0, 40, 79] {
                assert_eq!(style_at(&buffer, x, top + 2).fg, Some(theme.hint), "{x}");
            }
            assert_eq!(style_at(&buffer, 2, top + 1).fg, Some(theme.hint));
            assert!(!status_row(&buffer).contains("42%"), "no status line");
            let bottom = buffer.area.height - 1;
            assert_eq!(row_at(&buffer, bottom), border(80, '╰', '╯'));
            assert_eq!(style_at(&buffer, 0, bottom).fg, Some(theme.hint));
        });
    }
}
