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
