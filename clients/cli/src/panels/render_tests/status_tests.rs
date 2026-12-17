//! The live area drawn: a picker's hint row, the approval row, and the status line at each width.

use super::*;

/// The `@` picker's keys, at full and narrow width, on the sheet's hint
/// row (its last row inside the box): the way out and the first key stay
/// when the row is too wide.
#[test]
fn the_file_pickers_hint_row_is_its_keymap() {
    let mut app = live_app();
    app.composer.picker = agent::file_picker::Picker::listing(
        "",
        ["src/", "src/main.rs"]
            .into_iter()
            .map(|path| agent::file_picker::FileEntry {
                rel_path: path.trim_end_matches('/').to_string(),
                name: path.to_string(),
                is_dir: path.ends_with('/'),
                len: 0,
            })
            .collect(),
    );
    let draw_picker = |width| {
        let height = crate::tui::file_picker_overlay::file_picker_height(&app);
        let lines = draw_sized(width, height, |frame, area| {
            crate::tui::file_picker_overlay::render_file_picker(&app, frame, area, true);
        });
        inside(&lines[lines.len() - 2]).trim().to_string()
    };
    assert_eq!(
        draw_picker(120),
        "↑↓ move  ·  tab insert  ·  enter insert and keep typing  ·  ctrl+c clear  ·  \
         esc close"
    );
    assert_eq!(draw_picker(50), "↑↓ move  ·  tab insert  ·  esc close");
}

/// The approval's row and the live line's stop key come from the keymap:
/// while a question waits, `esc` answers it, so the live line does not
/// offer `esc stop`; once answered, it does.
#[test]
fn the_approval_row_and_the_live_line_show_what_esc_does() {
    for width in [120, 80] {
        let mut app = live_app();
        app.start_stream();
        // The call waits on the card: the live line says it runs.
        app.turn.phase = crate::app::Phase::Running;
        app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
            1,
            "bash",
            serde_json::json!({ "command": "cargo test" }),
        ));
        let rows = draw_live_area(&mut app, width);
        assert!(
            rows.iter()
                .any(|row| row == "  ↑↓ move  ·  enter choose  ·  esc deny"),
            "{width}: {rows:#?}"
        );
        let working = rows.iter().find(|row| row.contains("Running")).unwrap();
        assert!(!working.contains("esc"), "{width}: {working}");

        app.turn.approval_prompt = None;
        let rows = draw_live_area(&mut app, width);
        let working = rows.iter().find(|row| row.contains("Running")).unwrap();
        assert!(working.ends_with("· esc stop"), "{width}: {working}");
        assert!(!rows.iter().any(|row| row.contains("allow")), "{rows:#?}");
    }
}

/// At 120, 80 and 50 columns the status line is the row under the rule in
/// the input box: the facts its tier keeps on the left starting in column 2,
/// the slot and the meter on the right, ending two columns before the edge.
#[test]
fn the_status_line_draws_each_width_tier() {
    let mut app = status_app();
    let meter = "◑ 42%";
    for (width, facts, slot) in [
        (
            120,
            "‖ Manual   openai │ nemotron-3.5-lightning   ✻ Low   ♙ Agents",
            "? keys  ",
        ),
        (
            80,
            "‖ Manual   openai │ nemotron-3.5-lightning   ✻ Low",
            "? keys  ",
        ),
        (50, "‖ Manual   nemotron", ""),
    ] {
        let status = status_row(&live_area_buffer(&mut app, width));
        let right = format!("{slot}{meter}");
        let gap = usize::from(width) - 4 - facts.chars().count() - right.chars().count();
        assert_eq!(
            status,
            format!("  {facts}{}{right}", " ".repeat(gap)),
            "at {width}"
        );
    }
}

/// A new session's empty input offers `? keys` in the status line's slot, as
/// any other session's does, and nothing is drawn under the box: the box's
/// bottom border is the last row. (At 50 columns the minimal status line has
/// no slot.)
#[test]
fn a_new_sessions_status_line_offers_the_keys_and_nothing_is_under_the_box() {
    for width in [120, 80] {
        let mut app = status_app();
        let buffer = live_area_buffer(&mut app, width);
        let status = status_row(&buffer);
        assert!(status.ends_with("? keys  ◑ 42%"), "{width}: {status}");
        let all = rows(&buffer);
        assert!(
            all.last().is_some_and(|row| row.starts_with('╰')),
            "{width}: {all:#?}"
        );
        assert!(
            !all.iter().any(|row| row.contains("shift+tab mode")),
            "{width}: {all:#?}"
        );
    }
    let mut app = status_app();
    let status = status_row(&live_area_buffer(&mut app, 50));
    assert!(
        status.ends_with("◑ 42%") && !status.contains("keys"),
        "{status}"
    );
}

/// A sheet shows its keymap: the way out on the title row, every key on
/// its hint row, the last row inside the box; a form editing a field shows
/// the field editor's keys (§9.12).
#[test]
fn a_panels_hint_row_is_its_keymap() {
    let cfg = Config::default();
    let panel = super::super::PermissionsSheet::new(capability_permission::Mode::Manual);
    let lines = draw(|frame, area| panel.sheet().render(frame, area, true));
    let keymap = panel.sheet().keymap();
    let hints = inside(&lines[lines.len() - 2]);
    assert_eq!(hints.trim(), "↑↓ move  ·  enter use  ·  esc close");
    assert_eq!(
        hints.trim(),
        line_text(&crate::keymap::hint_line(keymap.bindings(), 96))
    );
    // A choice is saved as the default: the title row says where, and
    // carries the way out.
    let title = inside(&lines[1]);
    assert!(
        title.starts_with(" Permissions   saved to ~/.lulu/config.yaml"),
        "{title}"
    );
    assert!(title.ends_with("esc close "), "{title}");

    use crossterm::event::{KeyCode, KeyEvent};
    let shared = std::sync::Arc::new(crate::app::manual_test_config());
    let mut global = std::sync::Arc::clone(&shared);
    let writer = agent::config_writer::ConfigWriter::test_sink();
    let mut panel = telemetry_sheet(&cfg);
    for code in [KeyCode::Down, KeyCode::Down, KeyCode::Enter] {
        SheetOwner::take_key(
            &mut panel,
            KeyEvent::from(code),
            &mut shared.clone(),
            &mut global,
            &writer,
        );
    }
    let lines = draw(|frame, area| panel.sheet().render(frame, area, true));
    assert_eq!(
        inside(&lines[lines.len() - 2]).trim(),
        "enter save the field  ·  esc cancel the edit  ·  ctrl+u clear the field"
    );
}

/// With a sheet, the palette or the file picker open, it takes the status
/// line's place in the input box (between the rule and the bottom border),
/// and nothing is under the box; the status line comes back when it closes.
/// A question is drawn over the box, which keeps its status line.
#[test]
fn an_open_list_takes_the_status_lines_place_in_the_box() {
    type Step = fn(&mut crate::app::App);
    // What it is, a word it shows, whether it is a list, how to open and
    // close it.
    let openings: [(&str, &str, bool, Step, Step); 5] = [
        (
            "sheet",
            "esc close",
            true,
            |app| {
                app.panel = super::super::ActivePanel::settings(
                    super::super::PermissionsSheet::new(capability_permission::Mode::Manual),
                );
            },
            |app| app.panel = super::super::ActivePanel::None,
        ),
        (
            "palette",
            "/model",
            true,
            |app| {
                app.composer.input_buf = "/mo".to_string();
                app.composer.cursor_pos = 3;
            },
            |app| {
                app.composer.input_buf.clear();
                app.composer.cursor_pos = 0;
            },
        ),
        (
            "picker",
            "esc close",
            true,
            |app| {
                app.composer.picker = agent::file_picker::Picker::listing(
                    "",
                    vec![agent::file_picker::FileEntry {
                        rel_path: "src/main.rs".to_string(),
                        name: "src/main.rs".to_string(),
                        is_dir: false,
                        len: 0,
                    }],
                );
            },
            |app| app.composer.picker = agent::file_picker::Picker::default(),
        ),
        (
            "question",
            "esc deny",
            false,
            |app| {
                app.start_stream();
                app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test(
                    1,
                    "bash",
                    serde_json::json!({ "command": "cargo test" }),
                ));
            },
            |app| app.turn.approval_prompt = None,
        ),
        (
            "confirmation",
            "esc keep",
            false,
            |app| {
                app.confirmation = Some(crate::app::Confirmation {
                    question: "Delete session 3fa2c1".to_string(),
                    detail: String::new(),
                    action: crate::app::question::Confirmed::DeleteSession("3fa2c1".to_string()),
                });
            },
            |app| app.confirmation = None,
        ),
    ];
    let is_status = |status: &str| status.starts_with("  ‖ Manual   ") && status.ends_with("42%");
    for (what, shows, is_list, open, close) in openings {
        for width in [120, 80, 50] {
            let mut app = status_app();
            open(&mut app);
            let buffer = live_area_buffer(&mut app, width);
            let all = rows(&buffer);
            let text = all.join("\n");
            assert!(text.contains(shows), "{what} at {width}: {text}");
            // Nothing is under the box, whatever is open.
            assert!(
                all.last().is_some_and(|row| row.starts_with('╰')),
                "{what} at {width}: {text}"
            );
            let last = status_row(&buffer);
            let y = status_y(&buffer);
            assert!(
                row_at(&buffer, y + 1).starts_with('╰'),
                "{what} at {width}: {text}"
            );
            if is_list {
                // The list is between the rule and the bottom border, in the
                // status line's place.
                assert!(!is_status(&last), "{what} at {width}: {text}");
                assert!(
                    all.iter().any(|row| row.starts_with('├')),
                    "{what} at {width}: {text}"
                );
                assert!(
                    !all.iter().any(|row| row.starts_with("│ ‖ Manual")),
                    "{what} at {width}: {text}"
                );
                close(&mut app);
                let buffer = live_area_buffer(&mut app, width);
                assert!(
                    is_status(&status_row(&buffer)),
                    "{what} at {width}: {}",
                    rows(&buffer).join("\n")
                );
            } else {
                // A question is over the box, which keeps its status line:
                // the question carries its own keys, so the slot is empty.
                assert!(
                    is_status(&last) && !last.contains("keys"),
                    "{what} at {width}: {text}"
                );
                assert!(
                    row_at(&buffer, y - 1).starts_with('├'),
                    "{what} at {width}: {text}"
                );
            }
        }
    }
}

/// On a terminal too short for the chrome, the open sheet gives up rows (and
/// the rule goes) so the input's text stays on screen: the box is the input
/// row, the sheet's filter, a row and its keys, and the bottom border, with
/// no status line and nothing under the box.
#[test]
fn a_short_terminal_keeps_the_input_above_a_sheet_inside_the_box() {
    let mut app = status_app();
    app.panel = super::super::ActivePanel::settings(super::super::PermissionsSheet::new(
        capability_permission::Mode::Manual,
    ));
    let rows = draw_sized(80, 6, |frame, _| crate::tui::tests::draw(&mut app, frame));
    assert!(rows[0].starts_with('╭'), "{rows:#?}");
    assert!(rows[1].starts_with("│ ❯"), "{rows:#?}");
    assert!(rows[2].starts_with("│ filter"), "{rows:#?}");
    assert!(rows[4].contains("esc close"), "{rows:#?}");
    assert!(rows[5].starts_with('╰'), "{rows:#?}");
    assert!(
        !rows.iter().any(|row| row.contains("‖ Manual   ")),
        "no status line while the sheet is open: {rows:#?}"
    );
    // The status line is back once the sheet closes.
    app.panel = super::super::ActivePanel::None;
    let rows = draw_sized(80, 6, |frame, _| crate::tui::tests::draw(&mut app, frame));
    assert!(
        rows.iter().any(|row| row.starts_with("│ ‖ Manual")),
        "{rows:#?}"
    );
}
