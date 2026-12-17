//! A draw changes nothing it then reads: each settings tab, the palettes,
//! the file picker, the question cards and the detail view, drawn twice in a
//! row on the same app, give the same buffer and leave the cursor where it
//! was. The detail view is drawn at two sizes, and keeps its scroll inside
//! the screen it was last drawn on.

use ratatui::buffer::Buffer;
use ratatui::layout::{Position, Rect};

use super::{detail_tests, live_app, live_area, palette_tests, set_input};
use crate::app::App;
use crate::panels::SettingsTab;
use crate::runtime::terminal::Frame;

/// `app`'s live area drawn twice at `width`: the second is the first.
fn twice(name: &str, app: &mut App, width: u16) {
    let first = live_area(app, width);
    let second = live_area(app, width);
    assert_eq!(first, second, "{name} at {width}");
}

/// The detail view drawn on a `width` × `height` screen, and its cursor.
fn detail(app: &mut App, width: u16, height: u16) -> (Buffer, Option<Position>) {
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
    let cursor = {
        let mut frame = Frame::for_test(&mut buffer);
        crate::tui::detail_rows::render(app, &mut frame);
        frame.cursor_position()
    };
    (buffer, cursor)
}

#[test]
fn every_settings_tab_draws_the_same_twice() {
    for tab in SettingsTab::ALL {
        let mut app = live_app();
        crate::slash::info::open(&mut app, tab, None);
        assert!(app.panel.is_open(), "{tab:?}");
        for width in [80, 120] {
            twice(&format!("{tab:?}"), &mut app, width);
        }
    }
}

#[test]
fn the_lists_and_the_question_cards_draw_the_same_twice() {
    let mut slash = live_app();
    set_input(&mut slash, "/mo");
    let mut picking = palette_tests::picker_app();
    let workspace = tempfile::TempDir::new().unwrap();
    std::fs::write(workspace.path().join("a.rs"), "fn a() {\n    1\n}\n").unwrap();
    let mut approving = live_app();
    approving.turn.approval_prompt = Some(crate::app::ApprovalPrompt::new(
        1,
        "edit".to_string(),
        serde_json::json!({ "path": "a.rs", "old_str": "    1\n", "new_str": "    2\n" }),
        Some("edit".to_string()),
        workspace.path(),
    ));
    let mut confirming = live_app();
    confirming.confirmation = Some(crate::app::Confirmation {
        question: "Delete session 3fa2c1".to_string(),
        detail: "Turns end early".to_string(),
        action: crate::app::question::Confirmed::DeleteSession("3fa2c1".to_string()),
    });
    for (name, app) in [
        ("slash", &mut slash),
        ("picker", &mut picking),
        ("approval", &mut approving),
        ("confirmation", &mut confirming),
    ] {
        for width in [80, 120] {
            twice(name, app, width);
        }
    }
}

#[test]
fn the_detail_view_draws_the_same_twice_at_two_sizes() {
    let mut app = detail_tests::detail_app();
    for (width, height) in [(80, 24), (120, 12)] {
        let first = detail(&mut app, width, height);
        let screen = app.detail.as_ref().map(|view| view.screen);
        assert_eq!(screen, Some((width, height)), "the screen it was drawn on");
        assert_eq!(detail(&mut app, width, height), first, "{width}×{height}");
    }
}

/// Scrolled to its end on a short screen, the view is drawn on a tall one:
/// the scroll comes back inside it before the rows are drawn, and stays.
#[test]
fn the_detail_views_scroll_follows_the_screen_it_is_drawn_on() {
    let mut app = detail_tests::detail_app();
    detail(&mut app, 80, 8);
    for _ in 0..200 {
        app.scroll_detail(true);
    }
    let scrolled = app.detail.as_ref().map(|view| view.scroll).unwrap();
    assert!(scrolled > 0, "the content is longer than 8 rows");
    let tall = detail(&mut app, 80, 60);
    let fitted = app.detail.as_ref().map(|view| view.scroll).unwrap();
    assert!(fitted < scrolled, "{fitted} < {scrolled}");
    assert_eq!(detail(&mut app, 80, 60), tall);
    assert_eq!(app.detail.as_ref().map(|view| view.scroll), Some(fitted));
}
