//! The sheet drawn: scrolled lists, secrets, a row's question, a failing value, the filter's caret.

use super::*;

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
    let mut sheet = Sheet::new("Many", Scope::Saved, rows_in);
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
    let mut sheet = Sheet::new("Many", Scope::Saved, rows_in(31));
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
    let fits = Sheet::new("Few", Scope::Saved, rows_in(12));
    let (_, shown) = list(&fits, fits.height());
    assert_eq!(shown.len(), 12);
    assert!(!shown.iter().any(|row| row.starts_with('…')), "{shown:#?}");

    // A short sheet: untitled and without a filter, its box of six rows
    // leaves the list three (all a short terminal leaves it): three rows,
    // no cue. Two rows more, the list has five: three between its cues.
    let mut short = Sheet::new("Many", Scope::Saved, rows_in(31))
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
