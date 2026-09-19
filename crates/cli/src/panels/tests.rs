use super::*;
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::Rect;

#[test]
fn split_panel_preserves_the_horizontal_panel_bounds() {
    let area = Rect::new(5, 7, 40, 12);
    let (body, footer) = split_panel(area);

    assert_eq!(body.x, area.x);
    assert_eq!(footer.x, area.x);
    assert_eq!(body.width, area.width);
    assert_eq!(footer.width, area.width);
    assert_eq!(body.right(), area.right());
    assert_eq!(footer.right(), area.right());
}

#[test]
fn non_selectable_content_is_inset_without_moving_selection_rows() {
    let selection_area = Rect::new(5, 7, 40, 12);
    let content_area = inset_panel_content(selection_area);

    assert_eq!(selection_area.x, 5, "arrow rows stay at the panel edge");
    assert_eq!(content_area.x, selection_area.x + PANEL_CONTENT_GUTTER);
    assert_eq!(
        content_area.width,
        selection_area.width - PANEL_CONTENT_GUTTER
    );
    assert_eq!(content_area.right(), selection_area.right());
}

#[test]
fn paste_into_buffer_appends_and_strips_control_chars() {
    let mut buf = String::from("sk-");
    // A clipboard with a trailing newline and an embedded tab — both must
    // be dropped so a single-line field stays single-line and no literal
    // newline reaches a panel's save handler.
    paste_into_buffer(&mut buf, "abc123\tDEF\n");
    assert_eq!(buf, "sk-abc123DEF");
    // Unicode is preserved; only control chars are filtered.
    let mut u = String::new();
    paste_into_buffer(&mut u, "café\r\n");
    assert_eq!(u, "café");
}

#[test]
fn edit_field_view_keeps_wide_text_tail_and_reserves_cursor_cell() {
    let row_width = 20;
    let label_width = 10;
    let visible = edit_field_view("prefix-你好XYZ", row_width, label_width);

    assert!(visible.starts_with('…'));
    assert!(visible.ends_with("好XYZ"));
    let available = row_width - usize::from(EDIT_PREFIX_W) - label_width - 1;
    assert!(crate::ui_text::display_width(&visible) <= available);
}

// A 5-row list whose rows 0 and 3 are non-selectable headers, so the
// selectable rows are {1, 2, 4} — the same shape as a capabilities panel
// with two `[slot]`/`[open]` sections.
fn selectable(i: usize) -> bool {
    matches!(i, 1 | 2 | 4)
}

fn nav(code: KeyCode, idx: usize) -> usize {
    let mut idx = idx;
    let key = KeyEvent::new(code, KeyModifiers::NONE);
    assert!(handle_arrow_navigation_skip(key, &mut idx, 5, selectable));
    idx
}

#[test]
fn up_at_top_boundary_stays_on_first_selectable() {
    // The reported bug: Up from the first selectable row must NOT fall
    // onto header row 0 (where the cursor would vanish) — it stays put.
    assert_eq!(nav(KeyCode::Up, 1), 1);
}

#[test]
fn down_at_bottom_boundary_stays_on_last_selectable() {
    assert_eq!(nav(KeyCode::Down, 4), 4);
}

#[test]
fn down_skips_interior_header() {
    // From row 2, Down skips header 3 and lands on selectable 4.
    assert_eq!(nav(KeyCode::Down, 2), 4);
}

#[test]
fn up_skips_interior_header() {
    // From row 4, Up skips header 3 and lands on selectable 2.
    assert_eq!(nav(KeyCode::Up, 4), 2);
}

#[test]
fn home_and_end_skip_headers() {
    // Home → first selectable (1, not header 0); End → last selectable (4).
    assert_eq!(nav(KeyCode::Home, 4), 1);
    assert_eq!(nav(KeyCode::End, 1), 4);
}

#[test]
fn empty_list_is_not_consumed() {
    let mut idx = 0;
    let key = KeyEvent::new(KeyCode::Up, KeyModifiers::NONE);
    assert!(!handle_arrow_navigation_skip(key, &mut idx, 0, |_| true));
}

#[test]
fn non_nav_key_is_not_consumed() {
    let mut idx = 1;
    let key = KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE);
    assert!(!handle_arrow_navigation_skip(key, &mut idx, 5, selectable));
    assert_eq!(idx, 1);
}

#[test]
fn scroll_offset_keeps_selection_in_view() {
    // Everything fits → no scroll.
    assert_eq!(scroll_offset(5, 8, 4), 0);
    // Degenerate page → no scroll, no panic.
    assert_eq!(scroll_offset(10, 0, 3), 0);

    // 16 items, 8-row window.
    assert_eq!(scroll_offset(16, 8, 0), 0, "top stays at offset 0");
    assert_eq!(scroll_offset(16, 8, 3), 0, "still within the top half");
    assert_eq!(scroll_offset(16, 8, 8), 4, "centered (selected - page/2)");

    // The bug the palette had: the last item must stay on-screen. The
    // offset clamps to total - page, keeping the selected row inside the
    // visible window [offset, offset + page).
    let off = scroll_offset(16, 8, 15);
    assert_eq!(off, 8);
    assert!(15 >= off && 15 < off + 8);
}

#[test]
fn narrow_hint_rows_keep_navigation_and_close_visible() {
    let hints = [
        ("↑↓", "navigate"),
        ("↵", "edit / run"),
        ("→", "edit"),
        ("a", "add stdio"),
        ("h", "add http"),
        ("r", "reload"),
        ("d", "disconnect"),
        ("esc", "close"),
    ];
    let line = hint_line(&hints, 60);
    let text = line
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>();
    assert!(text.contains("↑↓ navigate"));
    assert!(text.contains("esc close"));
    assert!(crate::ui_text::line_width(&line) <= 60);

    let tiny = hint_line(&hints, 9);
    let tiny_text = tiny
        .spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect::<String>();
    assert_eq!(tiny_text, "esc close");
}
