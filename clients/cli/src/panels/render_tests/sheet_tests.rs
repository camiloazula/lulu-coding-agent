//! The sheet (design spec §9.12) drawn into a buffer: its box, title row,
//! tabs, filter, every row kind, the field editor, the question, scrolling,
//! and the four settings sheets on it.

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Modifier;

use super::*;
use crate::format::Unset;
use crate::panels::sheet::{Row, Scope, Sheet};

const WIDTH: u16 = 80;

/// One row of every kind, in two groups, focused on its first choice.
fn every_kind() -> Sheet {
    Sheet::new(
        "Server",
        Scope::Saved,
        vec![
            Row::choice("stdio", "Stdio", true)
                .describe("A local program")
                .in_group("Transport"),
            Row::choice("http", "Http", false).in_group("Transport"),
            Row::toggle("enabled", "Enabled", true).in_group("Settings"),
            Row::toggle("verbose", "Verbose", false).in_group("Settings"),
            Row::value("timeout", "Timeout", Some("45"), Unset::Default(None))
                .in_group("Settings")
                .detail("Seconds to wait for the server to start"),
            Row::value("token", "Token", None, Unset::NotSet).in_group("Settings"),
            Row::link("tools", "Tools", "12").in_group("Settings"),
            Row::locked("name", "Name").in_group("Settings"),
            Row::action("reload", "Reload", false),
            Row::action("delete", "Delete this server", true),
        ],
    )
    .with_note("A server Lulu starts")
}

/// The scope on the title row names the Lulu home: `~/.lulu` by default (the
/// words every golden screen carries), and wherever `--home` / `LULU_HOME`
/// put it otherwise, for all three scopes that name a place.
#[test]
fn the_scope_words_name_the_lulu_home() {
    let title = |sheet: &Sheet| {
        let (buffer, _) = draw_sheet(sheet, sheet.height(), Theme::default());
        inside(&rows(&buffer)[1]).trim_end().to_string()
    };
    let rows_of = || vec![Row::toggle("a", "A", true)];
    for (scope, default_words, moved_words) in [
        (
            Scope::Saved,
            "saved to ~/.lulu/config.yaml",
            "saved to /tmp/x/config.yaml",
        ),
        (
            Scope::SavedWithKeys,
            "saved to ~/.lulu/config.yaml · API keys in the OS keyring",
            "saved to /tmp/x/config.yaml · API keys in the OS keyring",
        ),
        (
            Scope::Sessions,
            "saved in ~/.lulu/sessions",
            "saved in /tmp/x/sessions",
        ),
    ] {
        let by_default = Sheet::new("Title", scope.clone(), rows_of());
        assert!(
            title(&by_default).contains(default_words),
            "{}",
            title(&by_default)
        );
        let moved = Sheet::new("Title", scope, rows_of()).with_home_label("/tmp/x");
        assert!(title(&moved).contains(moved_words), "{}", title(&moved));
        assert!(!title(&moved).contains("~/.lulu"));
    }
}

/// `sheet` drawn `height` rows tall, in `theme`: the buffer and the cursor.
fn draw_sheet(
    sheet: &Sheet,
    height: u16,
    theme: Theme,
) -> (Buffer, Option<ratatui::layout::Position>) {
    draw_sheet_at(sheet, WIDTH, height, theme)
}

/// `sheet` drawn `width` by `height`, in `theme`: the buffer and the cursor.
fn draw_sheet_at(
    sheet: &Sheet,
    width: u16,
    height: u16,
    theme: Theme,
) -> (Buffer, Option<ratatui::layout::Position>) {
    let area = Rect::new(0, 0, width, height);
    let mut buffer = Buffer::empty(area);
    let cursor = with_theme(theme, || {
        let mut frame = Frame::for_test(&mut buffer);
        sheet.render(&mut frame, area, true);
        frame.cursor_position()
    });
    (buffer, cursor)
}

/// The row whose text (inside the box) contains `text`, and its y.
fn find(buffer: &Buffer, text: &str) -> (u16, String) {
    (0..buffer.area.height)
        .map(|y| (y, row_at(buffer, y)))
        .find(|(_, row)| row.contains(text))
        .unwrap_or_else(|| panic!("no `{text}`: {:#?}", rows(buffer)))
}

/// The style of the first cell of `text` on the row that shows it.
fn style_of(buffer: &Buffer, text: &str) -> ratatui::style::Style {
    let (y, row) = find(buffer, text);
    let x = crate::ui_text::display_width(&row[..row.find(text).unwrap()]) as u16;
    style_at(buffer, x, y)
}

/// The style of `value`'s first cell, the last time it shows on `label`'s row.
fn value_style(buffer: &Buffer, label: &str, value: &str) -> ratatui::style::Style {
    let (y, row) = find(buffer, label);
    let x = crate::ui_text::display_width(&row[..row.rfind(value).unwrap()]) as u16;
    style_at(buffer, x, y)
}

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

fn press(sheet: &mut Sheet, code: KeyCode) {
    sheet.handle_key(KeyEvent::from(code));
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

/// Drawn shorter and shorter, a sheet gives up its spacing before any row
/// of its list (§7): while a blank row or the rule is left, the list shows
/// five rows; the rule outlasts every blank row; and a list that scrolls
/// never starts on a blank row.
#[test]
fn a_short_sheet_gives_up_its_blank_rows_and_rule_before_its_list() {
    let sheet = every_kind().with_tabs(&["Model", "Logs"], 0);
    let full = sheet.height() + 3;
    let mut shed = Vec::new();
    for height in (3..=full).rev() {
        let (buffer, _) = draw_sheet(&sheet, height, Theme::default());
        let inner: Vec<String> = rows(&buffer)[1..usize::from(height) - 1]
            .iter()
            .map(|row| inside(row).trim().to_string())
            .collect();
        let blanks = inner.iter().filter(|row| row.is_empty()).count();
        let rule = inner.iter().any(|row| row.starts_with('─'));
        let list = inner
            .iter()
            .filter(|row| {
                !row.is_empty()
                    && !row.starts_with('─')
                    && !row.starts_with("Server")
                    && !row.starts_with("Model")
                    && !row.starts_with("filter")
                    && !row.starts_with("A server")
                    && !row.starts_with("↑↓")
            })
            .count();
        if blanks > 0 || rule {
            assert!(list >= 5, "{height}: {inner:#?}");
        }
        if !rule {
            assert_eq!(blanks, 0, "{height}: the rule goes last: {inner:#?}");
        }
        // The list, under the filter, its rule and their blank row, starts
        // on a heading or a row.
        let under = inner
            .iter()
            .rposition(|row| row.starts_with('─') || row.starts_with("filter"))
            .map(|at| at + 1 + usize::from(inner.get(at + 1).is_some_and(String::is_empty)));
        if let Some(first) = under.filter(|first| *first < inner.len()) {
            assert!(!inner[first].is_empty(), "{height}: {inner:#?}");
        }
        shed.push((height, blanks, rule, list));
    }
    // The whole sheet: its five blank rows, the list's three, and the rule.
    assert_eq!(shed[0], (full, 8, true, 12), "{shed:?}");
    // Nothing is left of the spacing once the list is down to five rows.
    assert!(shed
        .iter()
        .any(|(_, blanks, rule, list)| *blanks == 0 && !rule && *list == 5));
}

/// A list longer than the sheet scrolls, and the focused row stays on
/// screen as it moves to the end and back.
#[test]
fn a_long_list_scrolls_with_the_focused_row_on_screen() {
    let rows_in = (1..=30)
        .map(|at| Row::choice(&at.to_string(), &format!("Option {at}"), at == 1))
        .collect();
    let mut sheet = Sheet::new("Many", Scope::Session, rows_in);
    let height = sheet.height();
    assert_eq!(height, 2 + 2 + 3 + 12 + 2, "at most twelve list rows");
    let focused = |sheet: &Sheet| {
        let (buffer, _) = draw_sheet(sheet, height, Theme::default());
        find(&buffer, "›").1
    };
    for at in 1..=30 {
        assert!(focused(&sheet).contains(&format!("Option {at} ")), "{at}");
        press(&mut sheet, KeyCode::Down);
    }
    for at in (1..=30).rev() {
        assert!(focused(&sheet).contains(&format!("Option {at} ")), "{at}");
        press(&mut sheet, KeyCode::Up);
    }
    // Squeezed below its height, it still keeps the focus and its keys;
    // with one row inside, only the keys.
    sheet.set_focus("20");
    let (buffer, _) = draw_sheet(&sheet, 3, Theme::default());
    assert!(inside(&row_at(&buffer, 1)).starts_with(" ↑↓ move"));
    for height in 4..=8 {
        let (buffer, _) = draw_sheet(&sheet, height, Theme::default());
        let text = rows(&buffer);
        assert!(
            text.iter().any(|row| row.contains("Option 20 ")),
            "{height}: {text:#?}"
        );
        assert!(
            text[text.len() - 2].contains("esc close"),
            "{height}: {text:#?}"
        );
    }
    for height in 0..3 {
        draw_sheet(&sheet, height, Theme::default());
    }
}

/// A scrolled list says so (§9.12): `… N above` on its first row and
/// `… N more` on its last, in `hint`, each counting rows; a twelve-row page
/// holds ten rows between both cues, eleven beside the one an end of the
/// list needs. Short of rows the cues go first: a three-row list shows
/// three rows and no cue.
#[test]
fn a_scrolled_list_says_what_it_hides() {
    let theme = Theme::default();
    let rows_in = |count: usize| {
        (1..=count)
            .map(|at| Row::choice(&at.to_string(), &format!("Option {at}"), false))
            .collect::<Vec<Row>>()
    };
    let mut sheet = Sheet::new("Many", Scope::Session, rows_in(31));
    let height = sheet.height();
    // The list's rows: under the filter's rule, above the hint row.
    let list = |sheet: &Sheet, height: u16| {
        let (buffer, _) = draw_sheet(sheet, height, theme);
        let text: Vec<String> = rows(&buffer)
            .iter()
            .map(|row| inside(row).trim().to_string())
            .collect();
        let hints = text.iter().rposition(|row| row.starts_with("↑↓")).unwrap();
        let rule = text.iter().position(|row| row.starts_with('─'));
        let first = rule.map_or(1, |rule| rule + 1);
        let list: Vec<String> = text[first..hints]
            .iter()
            .filter(|row| !row.is_empty())
            .cloned()
            .collect();
        (buffer, list)
    };
    let options = |from: usize, to: usize| {
        (from..=to)
            .map(|at| format!("○ Option {at}"))
            .collect::<Vec<_>>()
    };
    let around = |above: &str, from: usize, to: usize, more: &str| {
        [
            vec![above.to_string()],
            options(from, to),
            vec![more.to_string()],
        ]
        .concat()
        .into_iter()
        .filter(|row| !row.is_empty())
        .collect::<Vec<_>>()
    };

    sheet.set_focus("20");
    let (buffer, shown) = list(&sheet, height);
    assert_eq!(shown.len(), 12, "{shown:#?}");
    assert_eq!(
        shown
            .iter()
            .map(|row| row.trim_start_matches("› "))
            .collect::<Vec<_>>(),
        around("… 14 above", 15, 24, "… 7 more"),
    );
    assert!(shown[6].starts_with("› ○ Option 20"), "{shown:#?}");
    assert_eq!(style_of(&buffer, "… 14 above").fg, Some(theme.hint));
    assert_eq!(style_of(&buffer, "… 7 more").fg, Some(theme.hint));
    assert_eq!(
        find(&buffer, "… 14 above").0 + 11,
        find(&buffer, "… 7 more").0
    );

    sheet.set_focus("1");
    let (_, shown) = list(&sheet, height);
    assert_eq!(
        shown
            .iter()
            .map(|row| row.trim_start_matches("› "))
            .collect::<Vec<_>>(),
        around("", 1, 11, "… 20 more"),
    );
    assert!(!shown.iter().any(|row| row.contains("above")), "{shown:#?}");

    sheet.set_focus("31");
    let (_, shown) = list(&sheet, height);
    assert_eq!(
        shown
            .iter()
            .map(|row| row.trim_start_matches("› "))
            .collect::<Vec<_>>(),
        around("… 20 above", 21, 31, ""),
    );

    // A list that fits has no cues.
    let fits = Sheet::new("Few", Scope::Session, rows_in(12));
    let (_, shown) = list(&fits, fits.height());
    assert_eq!(shown.len(), 12);
    assert!(!shown.iter().any(|row| row.starts_with('…')), "{shown:#?}");

    // A short sheet: untitled and without a filter, its box of six rows
    // leaves the list three (all a short terminal leaves it): three rows,
    // no cue. Two rows more, the list has five: three between its cues.
    let mut short = Sheet::new("Many", Scope::Session, rows_in(31))
        .untitled()
        .without_filter();
    short.set_focus("20");
    let (_, shown) = list(&short, 6);
    assert_eq!(
        shown
            .iter()
            .map(|row| row.trim_start_matches("› "))
            .collect::<Vec<_>>(),
        options(19, 21),
    );
    let (_, shown) = list(&short, 8);
    assert_eq!(
        shown
            .iter()
            .map(|row| row.trim_start_matches("› "))
            .collect::<Vec<_>>(),
        around("… 18 above", 19, 21, "… 10 more"),
    );
}

/// However narrow the terminal, a sheet draws without a panic: with filter
/// text, mid-edit and mid-question, and in the live area with a sheet open;
/// the cursor stays inside the box.
#[test]
fn a_narrow_sheet_draws_without_a_panic() {
    let mut filtered = every_kind();
    press(&mut filtered, KeyCode::Char('t'));
    let mut editing = every_kind();
    editing.set_focus("timeout");
    press(&mut editing, KeyCode::Enter);
    press(&mut editing, KeyCode::Char('0'));
    let mut asking = every_kind();
    asking.set_focus("delete");
    press(&mut asking, KeyCode::Enter);
    for sheet in [&filtered, &editing, &asking] {
        for width in 0..=12 {
            for height in 0..=sheet.height() {
                let (_, cursor) = draw_sheet_at(sheet, width, height, Theme::default());
                if let Some(cursor) = cursor {
                    assert!(cursor.x < width && cursor.y < height, "{width}x{height}");
                }
            }
        }
    }
    use crate::panels::sheet::SheetOwner;
    for width in 1..=12 {
        let mut app = status_app();
        let mut permissions =
            super::super::PermissionsSheet::new(capability_permission::Mode::Default);
        press(permissions.sheet_mut(), KeyCode::Char('d'));
        app.panel = super::super::ActivePanel::settings(permissions);
        live_area(&mut app, width);
    }
}

/// The four settings sheets on the sheet: their titles, their scope, and
/// `ctrl+s` on the title row where the change is session-only.
#[test]
fn the_settings_sheets_state_their_scope() {
    use crate::panels::sheet::SheetOwner;
    let cfg = Config::default();
    let sheets: [(&dyn Fn() -> String, &str); 4] = [
        (
            &|| {
                draw_title(
                    super::super::PermissionsSheet::new(capability_permission::Mode::Default)
                        .sheet(),
                )
            },
            " Permissions   applies to this session",
        ),
        (
            &|| draw_title(super::super::EffortSheet::new(&["off", "low"], "low").sheet()),
            " Effort   applies to this session",
        ),
        (
            &|| draw_title(super::super::ProfileSheet::new(agent::config::Profile::Agents).sheet()),
            " Profile   applies to this session",
        ),
        (
            &|| draw_title(LogsSheet::new(&cfg).sheet()),
            " Logs   saved to ~/.lulu/config.yaml",
        ),
    ];
    for (title, starts) in sheets {
        let title = title();
        assert!(title.starts_with(starts), "{title}");
        let way = if starts.contains("session") {
            "ctrl+s save as default "
        } else {
            "esc close "
        };
        assert!(title.ends_with(way), "{title}");
    }
}

/// A title row with no room for `ctrl+s` leaves it to the hint row, so the
/// key is always on screen.
#[test]
fn ctrl_s_moves_to_the_hint_row_when_the_title_row_has_no_room() {
    let choices = vec![Row::choice("a", "A", true), Row::choice("b", "B", false)];
    let sheet = Sheet::new(
        "A much longer title for this one sheet",
        Scope::Session,
        choices,
    )
    .saving_default();
    let (buffer, _) = draw_sheet(&sheet, sheet.height(), Theme::default());
    let inner: Vec<String> = rows(&buffer)
        .iter()
        .map(|row| inside(row).trim_end().to_string())
        .collect();
    assert_eq!(
        inner[1],
        " A much longer title for this one sheet   applies to this session"
    );
    assert_eq!(
        inner[inner.len() - 2],
        " ↑↓ move  ·  enter use  ·  ctrl+s save as default  ·  esc close"
    );
}

fn draw_title(sheet: &Sheet) -> String {
    let (buffer, _) = draw_sheet(sheet, sheet.height(), Theme::default());
    inside(&row_at(&buffer, 1))
}

/// In the live area the sheet sits under the input with the status line
/// below it, and the terminal's cursor is in its filter, not the input.
#[test]
fn an_open_sheet_holds_the_cursor_in_its_filter() {
    let mut app = status_app();
    app.panel = super::super::ActivePanel::settings(super::super::PermissionsSheet::new(
        capability_permission::Mode::Default,
    ));
    let (buffer, cursor) = live_area(&mut app, WIDTH);
    let (y, _) = find(&buffer, "filter");
    assert_eq!(cursor, Some(position(9, y)));
    let text = rows(&buffer);
    let top = text
        .iter()
        .position(|row| row.contains("Settings   applies to this session"))
        .unwrap()
        - 1;
    assert_eq!(text[top], border(WIDTH, '╭', '╮'));
    assert!(
        text[top - 1].starts_with('╰'),
        "the input box above: {text:#?}"
    );
    assert!(last_row(&buffer).starts_with("  ● default"), "{text:#?}");
}

/// A secret's field shows one `•` per character, the cursor after them; a
/// label wider than the column (at most 32 cells) overflows it instead of
/// being cut, and the other rows keep their column.
#[test]
fn a_secret_field_is_masked_and_a_long_label_overflows() {
    let long = "A label a good deal wider than the column it sits in";
    let mut sheet = Sheet::new(
        "Keys",
        Scope::Saved,
        vec![
            Row::value("key", "API key", None, Unset::NotSet)
                .secret()
                .describe("For the search"),
            Row::fact("long", long, None),
        ],
    );
    press(&mut sheet, KeyCode::Enter);
    for ch in "abc".chars() {
        press(&mut sheet, KeyCode::Char(ch));
    }
    let (buffer, cursor) = draw_sheet(&sheet, sheet.height(), Theme::default());
    let (y, row) = find(&buffer, "API key");
    assert_eq!(inside(&row).trim_end(), format!("  › {:<34}•••", "API key"));
    assert!(!row.contains("abc"), "{row}");
    let x = crate::ui_text::display_width(&row[..row.find('•').unwrap()]) as u16;
    assert_eq!(cursor, Some(position(x + 3, y)));
    let (_, row) = find(&buffer, "A label");
    assert!(inside(&row).starts_with(&format!("    {long}")), "{row}");
}

/// `ctrl+r` shows the text typed into a secret field, in clear and with the
/// cursor after it, the hint row saying `ctrl+r show` then `ctrl+r hide`;
/// pressed again it masks the field. A field that is not secret has no such
/// key on its hint row.
#[test]
fn ctrl_r_shows_and_hides_a_secret_field_on_screen() {
    let hints = |sheet: &Sheet| {
        let (buffer, _) = draw_sheet(sheet, sheet.height(), Theme::default());
        let inner: Vec<String> = rows(&buffer).iter().map(|row| inside(row)).collect();
        inner[inner.len() - 2].trim_end().to_string()
    };
    let mut sheet = Sheet::new(
        "Keys",
        Scope::Saved,
        vec![
            Row::value("key", "API key", None, Unset::NotSet).secret(),
            Row::value("name", "Name", None, Unset::NotSet),
        ],
    );
    press(&mut sheet, KeyCode::Enter);
    for ch in "sk-abc".chars() {
        press(&mut sheet, KeyCode::Char(ch));
    }
    // The toggle is the last hint: it stays when the row is too narrow for all.
    assert!(
        hints(&sheet).ends_with("  ·  ctrl+r show"),
        "{}",
        hints(&sheet)
    );

    sheet.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
    let (buffer, cursor) = draw_sheet(&sheet, sheet.height(), Theme::default());
    let (y, row) = find(&buffer, "API key");
    assert_eq!(
        inside(&row).trim_end(),
        format!("  › {:<9}sk-abc", "API key")
    );
    let x = crate::ui_text::display_width(&row[..row.find("sk-abc").unwrap()]) as u16;
    assert_eq!(cursor, Some(position(x + 6, y)), "after the shown text");
    assert!(
        hints(&sheet).ends_with("  ·  ctrl+r hide"),
        "{}",
        hints(&sheet)
    );

    // A question over the sheet takes the keyboard: the key is masked while
    // it is drawn without it, and shown again when the sheet has it back.
    let area = Rect::new(0, 0, WIDTH, sheet.height());
    let mut buffer = Buffer::empty(area);
    with_theme(Theme::default(), || {
        sheet.render(&mut Frame::for_test(&mut buffer), area, false);
    });
    let (_, row) = find(&buffer, "API key");
    assert!(row.contains("••••••") && !row.contains("sk-abc"), "{row}");

    sheet.handle_key(KeyEvent::new(KeyCode::Char('r'), KeyModifiers::CONTROL));
    let (buffer, _) = draw_sheet(&sheet, sheet.height(), Theme::default());
    let (_, row) = find(&buffer, "API key");
    assert!(row.contains("••••••") && !row.contains("sk-abc"), "{row}");

    // Esc, then a field that is not a secret: no key on its hint row.
    press(&mut sheet, KeyCode::Esc);
    sheet.set_focus("name");
    press(&mut sheet, KeyCode::Enter);
    assert_eq!(
        hints(&sheet),
        " enter save the field  ·  esc cancel the edit  ·  ctrl+u clear the field"
    );
}

/// A row with its own question (`asking`) asks it, then names the row.
#[test]
fn a_row_asks_its_own_question() {
    let mut sheet = Sheet::new(
        "Sessions",
        Scope::Sessions,
        vec![Row::action("3fa2c1", "Turns end early", false).asking("Delete session 3fa2c1")],
    )
    .deleting();
    sheet.handle_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
    let (buffer, _) = draw_sheet(&sheet, sheet.height(), Theme::default());
    let (_, row) = find(&buffer, "⊘");
    assert_eq!(
        inside(&row).trim_end(),
        " ⊘ Delete session 3fa2c1?  Turns end early"
    );
}

/// A row whose thing failed (`failing`, an MCP server in error) draws its
/// value in `err`: a link's value and its `▸`, a value row's text. The same
/// rows not failing keep `text` and `hint`, and the label is never `err`.
#[test]
fn a_failing_rows_value_is_drawn_in_err() {
    let theme = Theme::default();
    let sheet = Sheet::new(
        "MCP servers",
        Scope::Saved,
        vec![
            Row::link("server:github", "github", "error").failing(),
            Row::link("server:search", "search", "connected"),
            Row::value("url", "URL", Some("https://down.example"), Unset::NotSet).failing(),
            Row::value("token", "Token env", Some("SEARCH_TOKEN"), Unset::NotSet),
        ],
    );
    let (buffer, _) = draw_sheet(&sheet, sheet.height(), theme);
    assert_eq!(value_style(&buffer, "github", "error").fg, Some(theme.err));
    assert_eq!(value_style(&buffer, "github", "▸").fg, Some(theme.err));
    assert_eq!(
        value_style(&buffer, "URL", "https://down.example").fg,
        Some(theme.err)
    );
    assert_ne!(style_of(&buffer, "github").fg, Some(theme.err));
    assert_eq!(
        value_style(&buffer, "search", "connected").fg,
        Some(theme.text)
    );
    assert_eq!(value_style(&buffer, "search", "▸").fg, Some(theme.hint));
    assert_eq!(
        value_style(&buffer, "Token env", "SEARCH_TOKEN").fg,
        Some(theme.text)
    );
}

/// The filter's cursor follows its caret: `←` moves it back through the
/// text, and what is typed goes in there.
#[test]
fn the_filters_cursor_follows_its_caret() {
    let theme = Theme::default();
    let mut sheet = every_kind();
    for ch in "tok".chars() {
        press(&mut sheet, KeyCode::Char(ch));
    }
    press(&mut sheet, KeyCode::Left);
    press(&mut sheet, KeyCode::Left);
    let (buffer, cursor) = draw_sheet(&sheet, sheet.height(), theme);
    let (y, filter) = find(&buffer, "filter");
    assert_eq!(inside(&filter).trim_end(), " filter tok");
    assert_eq!(cursor, Some(position(10, y)), "on the `o`");
    assert_eq!(buffer[(10, y)].symbol(), "o");
    press(&mut sheet, KeyCode::Char('x'));
    let (buffer, cursor) = draw_sheet(&sheet, sheet.height(), theme);
    let (y, filter) = find(&buffer, "filter");
    assert_eq!(inside(&filter).trim_end(), " filter txok");
    assert_eq!(cursor, Some(position(11, y)), "after the `x`");
}
