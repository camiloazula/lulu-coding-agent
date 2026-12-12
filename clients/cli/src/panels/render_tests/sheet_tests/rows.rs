//! The sheet drawn: each row kind, the detail and hint rows, the field editor, tabs and the filter.

use super::*;

/// `left`, then `right` ending at cell `end` (exclusive).
fn spread_to(left: &str, right: &str, end: usize) -> String {
    let used = crate::ui_text::display_width(left) + crate::ui_text::display_width(right);
    format!("{left}{}{right}", " ".repeat(end - used))
}

/// A row inside the box, as the sheet lays it out: the padding, the lead
/// (` › ` when focused), the mark column, the label padded to the widest
/// label and two cells, the description, and the value ending one cell
/// before the content's edge.
fn laid_out(focused: bool, mark: &str, label: &str, description: &str, value: &str) -> String {
    let lead = if focused { " › " } else { "   " };
    let left = format!(" {lead}{mark}{label:<20}{description}");
    if value.is_empty() {
        return left.trim_end().to_string();
    }
    spread_to(&left, value, 76)
}

/// The box, the title row with its scope and way out, the filter and its
/// rule, the group headings and one rendering per row kind, in §9.12's
/// rhythm: a blank row between the parts and between the groups, and
/// above the destructive action. Drawn tall enough for its whole list.
#[test]
fn every_row_kind_draws_its_one_rendering() {
    let theme = Theme::default();
    let sheet = every_kind();
    // The list's 12 items and 3 blank rows; the sheet asks for 12 of them.
    let (buffer, _) = draw_sheet(&sheet, sheet.height() + 3, theme);
    let text: Vec<String> = rows(&buffer);
    assert_eq!(text[0], border(WIDTH, '╭', '╮'));
    assert_eq!(text[text.len() - 1], border(WIDTH, '╰', '╯'));
    let inner: Vec<String> = text[1..text.len() - 1]
        .iter()
        .map(|row| inside(row).trim_end().to_string())
        .collect();
    let row = |focused, mark, label, description, value| {
        laid_out(focused, mark, label, description, value)
    };
    let expected = [
        spread_to(" Server   saved to ~/.lulu/config.yaml", "esc close", 77),
        String::new(),
        " filter  type to narrow the list".to_string(),
        format!(" {}", "─".repeat(usize::from(WIDTH) - 4)),
        String::new(),
        " Transport".to_string(),
        row(true, "● ", "Stdio", "A local program", ""),
        row(false, "○ ", "Http", "", ""),
        String::new(),
        " Settings".to_string(),
        row(false, "  ", "Enabled", "", "on"),
        row(false, "  ", "Verbose", "", "off"),
        row(false, "  ", "Timeout", "", "45"),
        row(false, "  ", "Token", "", "not set"),
        row(false, "  ", "Tools", "", "12 ▸"),
        row(false, "  ", "Name", "", "locked"),
        String::new(),
        row(false, "  ", "Reload", "", ""),
        String::new(),
        row(false, "  ", "Delete this server", "", ""),
        String::new(),
        " A server Lulu starts".to_string(),
        String::new(),
        " ↑↓ move  ·  enter use  ·  esc close".to_string(),
    ];
    assert_eq!(inner, expected, "{inner:#?}");
    // The rule is `line`, across the content and no further.
    let y = (1..buffer.area.height - 1)
        .find(|y| inside(&row_at(&buffer, *y)).starts_with(" ─"))
        .unwrap_or_else(|| panic!("no rule: {inner:#?}"));
    assert_eq!(
        inner[usize::from(y) - 1 - 1],
        " filter  type to narrow the list"
    );
    for x in 0..WIDTH {
        let cell = &buffer[(x, y)];
        if (2..WIDTH - 2).contains(&x) {
            assert_eq!(cell.symbol(), "─", "({x}, {y})");
            assert_eq!(cell.fg, theme.line, "({x}, {y})");
        } else {
            assert_ne!(cell.symbol(), "─", "({x}, {y})");
        }
    }

    let fg = |text: &str| style_of(&buffer, text).fg;
    let value = |label: &str, value: &str| value_style(&buffer, label, value);
    // Drawn with the keyboard, the border is `hint`; without it, `line`.
    assert_eq!(style_at(&buffer, 0, 0).fg, Some(theme.hint), "the border");
    let mut behind = Buffer::empty(buffer.area);
    with_theme(theme, || {
        let area = behind.area;
        sheet.render(&mut Frame::for_test(&mut behind), area, false);
    });
    assert_eq!(style_at(&behind, 0, 0).fg, Some(theme.line), "the border");
    // No fill: every cell but the focused row keeps the terminal's own
    // background, border and padding included, so nothing shows as a square
    // past the rounded corners or as a band inside the line.
    let (focused, _) = find(&buffer, "Stdio");
    for y in (0..buffer.area.height).filter(|y| *y != focused) {
        for x in 0..buffer.area.width {
            assert_eq!(style_at(&buffer, x, y).bg, Some(Color::Reset), "({x}, {y})");
        }
    }
    assert_eq!(fg("Server"), Some(theme.text));
    assert!(style_of(&buffer, "Server")
        .add_modifier
        .contains(Modifier::BOLD));
    assert_eq!(fg("saved to"), Some(theme.hint));
    assert_eq!(fg("Transport"), Some(theme.hint));
    assert_eq!(fg("●"), Some(theme.accent));
    assert_eq!(fg("○"), Some(theme.hint));
    assert_eq!(fg("A local program"), Some(theme.muted));
    assert_eq!(value("Enabled", "on").fg, Some(theme.ok));
    assert_eq!(value("Verbose", "off").fg, Some(theme.hint));
    assert_eq!(value("Timeout", "45").fg, Some(theme.text));
    assert_eq!(value("Token", "not set").fg, Some(theme.hint));
    assert_eq!(value("Tools", "12").fg, Some(theme.text));
    assert_eq!(value("Tools", "▸").fg, Some(theme.hint));
    let locked = value("Name", "locked");
    assert_eq!(locked.fg, Some(theme.hint));
    assert!(locked.add_modifier.contains(Modifier::ITALIC));
    assert_eq!(fg("Reload"), Some(theme.text));
    assert_eq!(fg("Delete this server"), Some(theme.err));
    assert_eq!(fg("A server Lulu starts"), Some(theme.hint));

    // The focused row: `›` in accent, its label bold, `raised` across it.
    let (y, _) = find(&buffer, "Stdio");
    assert_eq!(style_at(&buffer, 3, y).fg, Some(theme.accent));
    assert!(style_of(&buffer, "Stdio")
        .add_modifier
        .contains(Modifier::BOLD));
    for x in 2..WIDTH - 2 {
        assert_eq!(style_at(&buffer, x, y).bg, Some(theme.raised), "x {x}");
    }
    let (y, _) = find(&buffer, "Http");
    assert_eq!(style_at(&buffer, 10, y).bg, Some(Color::Reset));
    assert!(!style_of(&buffer, "Http")
        .add_modifier
        .contains(Modifier::BOLD));
}

/// Each focused kind shows its own detail line and keys.
#[test]
fn the_detail_line_and_the_hint_row_follow_the_focused_row() {
    let mut sheet = every_kind();
    sheet.set_focus("timeout");
    let (buffer, _) = draw_sheet(&sheet, sheet.height(), Theme::default());
    let inner: Vec<String> = rows(&buffer).iter().map(|row| inside(row)).collect();
    assert_eq!(
        inner[inner.len() - 4].trim_end(),
        " Seconds to wait for the server to start"
    );
    assert_eq!(inner[inner.len() - 5].trim(), "", "a blank row above it");
    assert_eq!(inner[inner.len() - 3].trim(), "", "and under it");
    assert_eq!(
        inner[inner.len() - 2].trim_end(),
        " ↑↓ move  ·  enter edit  ·  esc close"
    );
    sheet.set_focus("enabled");
    let (buffer, _) = draw_sheet(&sheet, sheet.height(), Theme::default());
    let inner: Vec<String> = rows(&buffer).iter().map(|row| inside(row)).collect();
    assert_eq!(inner[inner.len() - 4].trim_end(), " A server Lulu starts");
    assert_eq!(
        inner[inner.len() - 2].trim_end(),
        " ↑↓ move  ·  enter turn on or off  ·  esc close"
    );
}

/// Editing a value: the field follows the label, underlined, with the
/// cursor after its text; the hint row is the field editor's (§9.12).
#[test]
fn editing_a_value_draws_the_field_its_cursor_and_its_keys() {
    let theme = Theme::default();
    let mut sheet = every_kind();
    sheet.set_focus("timeout");
    press(&mut sheet, KeyCode::Enter);
    press(&mut sheet, KeyCode::Char('0'));
    let (buffer, cursor) = draw_sheet(&sheet, sheet.height(), theme);
    let (y, row) = find(&buffer, "Timeout");
    assert_eq!(
        inside(&row).trim_end(),
        format!("  ›   {:<20}450", "Timeout")
    );
    let x = crate::ui_text::display_width(&row[..row.find("450").unwrap()]) as u16;
    let field = style_at(&buffer, x, y);
    assert_eq!(buffer[(x, y)].symbol(), "4");
    assert_eq!(field.fg, Some(theme.text));
    assert!(field.add_modifier.contains(Modifier::UNDERLINED));
    assert_eq!(cursor, Some(position(x + 3, y)), "after the text");
    let inner: Vec<String> = rows(&buffer).iter().map(|row| inside(row)).collect();
    assert_eq!(
        inner[inner.len() - 2].trim_end(),
        " enter save the field  ·  esc cancel the edit  ·  ctrl+u clear the field"
    );
    assert_eq!(
        inner[1].trim_end(),
        " Server   saved to ~/.lulu/config.yaml"
    );

    // `←` moves the cursor back through the text; what is typed goes in
    // there, and the cursor follows it.
    press(&mut sheet, KeyCode::Left);
    press(&mut sheet, KeyCode::Left);
    let (buffer, cursor) = draw_sheet(&sheet, sheet.height(), theme);
    assert_eq!(cursor, Some(position(x + 1, y)), "on the `5`");
    assert_eq!(buffer[(x + 1, y)].symbol(), "5");
    press(&mut sheet, KeyCode::Char('.'));
    let (buffer, cursor) = draw_sheet(&sheet, sheet.height(), theme);
    let (_, row) = find(&buffer, "Timeout");
    assert_eq!(
        inside(&row).trim_end(),
        format!("  ›   {:<20}4.50", "Timeout")
    );
    assert_eq!(cursor, Some(position(x + 2, y)), "after the `.`");

    // `ctrl+u` empties the field; the cursor goes back to its start.
    sheet.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    let (_, cursor) = draw_sheet(&sheet, sheet.height(), theme);
    assert_eq!(cursor, Some(position(x, y)));
}

/// A value wider than its row scrolls to the caret: typed at its end, the
/// field shows the end (its start clipped with `…`) with the cursor on the
/// free cell after it; with the caret at the start, the field shows the
/// start (its end clipped with `…`) with the cursor on the first character.
#[test]
fn a_long_field_scrolls_to_its_caret() {
    let theme = Theme::default();
    let mut sheet = every_kind();
    sheet.set_focus("timeout");
    press(&mut sheet, KeyCode::Enter);
    sheet.handle_key(KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL));
    let long: String = ('a'..='z').cycle().take(120).collect();
    for ch in long.chars() {
        press(&mut sheet, KeyCode::Char(ch));
    }
    // The column just after `text`'s last letter in `row`.
    fn after_letters(row: &str) -> u16 {
        let end = row
            .char_indices()
            .rfind(|(_, ch)| ch.is_ascii_alphabetic())
            .map_or(0, |(at, ch)| at + ch.len_utf8());
        u16::try_from(crate::ui_text::display_width(&row[..end])).unwrap()
    }
    let width = 60;
    let (buffer, cursor) = draw_sheet_at(&sheet, width, sheet.height(), theme);
    let (y, row) = find(&buffer, "Timeout");
    let field = inside(&row);
    assert!(field.contains('…'), "the start is clipped: `{field}`");
    assert!(
        field.trim_end().ends_with(&long[long.len() - 10..]),
        "the end shows: `{field}`"
    );
    assert_eq!(
        cursor,
        Some(position(after_letters(&row), y)),
        "the free cell after the text"
    );

    sheet.handle_key(KeyEvent::new(KeyCode::Char('a'), KeyModifiers::CONTROL));
    let (buffer, cursor) = draw_sheet_at(&sheet, width, sheet.height(), theme);
    let (_, row) = find(&buffer, "Timeout");
    let field = inside(&row);
    assert!(field.contains("abcdefghij"), "the start shows: `{field}`");
    assert!(
        field.trim_end().ends_with('…'),
        "the end is clipped: `{field}`"
    );
    let start = u16::try_from(crate::ui_text::display_width(
        &row[..row.find("abc").unwrap()],
    ))
    .unwrap();
    assert_eq!(cursor, Some(position(start, y)), "on the first character");
    assert_eq!(buffer[(start, y)].symbol(), "a");

    // One step right: the window does not move while the caret is in it.
    press(&mut sheet, KeyCode::Right);
    let (_, cursor) = draw_sheet_at(&sheet, width, sheet.height(), theme);
    assert_eq!(cursor, Some(position(start + 1, y)));
}

/// A destructive action asks on the detail line: `⊘` and the action in
/// `warn`, then `enter delete · esc keep` (§9.11, §9.12).
#[test]
fn a_destructive_action_asks_on_the_detail_line() {
    let theme = Theme::default();
    let mut sheet = every_kind();
    sheet.set_focus("delete");
    press(&mut sheet, KeyCode::Enter);
    let (buffer, cursor) = draw_sheet(&sheet, sheet.height(), theme);
    let inner: Vec<String> = rows(&buffer).iter().map(|row| inside(row)).collect();
    assert_eq!(inner[inner.len() - 4].trim_end(), " ⊘ Delete this server?");
    assert_eq!(
        inner[inner.len() - 2].trim_end(),
        " enter delete  ·  esc keep"
    );
    let question = style_of(&buffer, "⊘");
    assert_eq!(question.fg, Some(theme.warn));
    let words = style_of(&buffer, "Delete this server?");
    assert_eq!(words.fg, Some(theme.warn));
    assert!(words.add_modifier.contains(Modifier::BOLD));
    assert_eq!(cursor, None, "no filter or field has the keyboard");
}

/// Tabs: the active one in accent, bold and underlined, the others muted.
/// The filter: its placeholder after the cursor, the typed text, and what
/// the list says when nothing matches.
#[test]
fn tabs_and_the_filter() {
    let theme = Theme::default();
    let mut sheet = every_kind().with_tabs(&["Model", "Permissions", "Logs"], 1);
    let (buffer, cursor) = draw_sheet(&sheet, sheet.height(), theme);
    let (_, tabs) = find(&buffer, "Model");
    assert_eq!(inside(&tabs).trim_end(), " Model   Permissions   Logs");
    assert_eq!(style_of(&buffer, "Model").fg, Some(theme.muted));
    let active = style_of(&buffer, "Permissions");
    assert_eq!(active.fg, Some(theme.accent));
    assert!(active
        .add_modifier
        .contains(Modifier::BOLD | Modifier::UNDERLINED));
    assert!(!style_of(&buffer, "Model")
        .add_modifier
        .contains(Modifier::UNDERLINED));
    let (y, _) = find(&buffer, "filter");
    assert_eq!(
        cursor,
        Some(position(9, y)),
        "the cell before the placeholder"
    );
    assert!(find(&buffer, "↑↓ move")
        .1
        .contains("↑↓ move  ·  ←→ section  ·  enter use"));

    for ch in "tok".chars() {
        press(&mut sheet, KeyCode::Char(ch));
    }
    let (buffer, cursor) = draw_sheet(&sheet, sheet.height(), theme);
    let (y, filter) = find(&buffer, "filter");
    assert_eq!(inside(&filter).trim_end(), " filter tok");
    assert_eq!(style_of(&buffer, "tok").fg, Some(theme.text));
    assert_eq!(cursor, Some(position(12, y)));
    let text = rows(&buffer).join("\n");
    assert!(
        text.contains("  ›   Token") && !text.contains("Stdio"),
        "{text}"
    );

    press(&mut sheet, KeyCode::Char('z'));
    let (buffer, _) = draw_sheet(&sheet, sheet.height(), theme);
    let (_, empty) = find(&buffer, "nothing");
    assert_eq!(inside(&empty).trim_end(), "    nothing matches the filter");
    let inner: Vec<String> = rows(&buffer).iter().map(|row| inside(row)).collect();
    assert_eq!(
        inner[inner.len() - 2].trim_end(),
        " ←→ section  ·  esc close"
    );
}
