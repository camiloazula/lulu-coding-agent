//! Turn render tests of a diff step's label, tables at every width, and a message's colours.

use super::*;

/// A diff's step row is its `ToolStart` label's words (design spec §9.7),
/// never a word the client picks: change the label and the row follows. A
/// `write` that replaced a file reads `Edit`, as the card asked.
#[test]
fn a_diff_step_row_reads_its_label() {
    let result = r#"{"code":"ok","data":{"path":"src/lib.rs","before":"a\n","after":"b\n"}}"#;
    let row = |name: &str, label: &agent::ToolLabel| {
        let rows = render_tool_call_block(name, label, ToolStatus::Done, Some(result), None, 80);
        rows[0]
            .spans
            .iter()
            .map(|span| span.content.as_ref())
            .collect::<String>()
    };
    let args = serde_json::json!({ "path": "src/lib.rs" });
    let edit = row("edit", &crate::registration::label_of("edit", &args));
    assert!(edit.starts_with("  ✓ Edit    src/lib.rs"), "{edit}");

    let declared = agent::ToolLabel {
        verb: "Patch".to_string(),
        target: agent::LabelTarget::Text("the parser".to_string()),
    };
    let patched = row("edit", &declared);
    assert!(patched.starts_with("  ✓ Patch   the parser"), "{patched}");
    assert!(!patched.contains("lib.rs"), "{patched}");

    let replaced = row("write", &crate::registration::label_of("write", &args));
    assert!(replaced.starts_with("  ✓ Edit    src/lib.rs"), "{replaced}");
}

/// A table with wide characters (emoji, CJK) in its cells.
const WIDE_TABLE: &str = "| Scenario | Model sees it? |\n|---|---|\n\
    | You rename a file | ❌ No (until restart) |\n\
    | You switch git branch | ✅ Yes (live read) |\n\
    | 漢字 in a cell | ⚠️ maybe |\n";

/// Each row of the table as the terminal draws it: its text and its width
/// in cells (the blank row after the block left out).
fn drawn(lines: &[Line<'static>]) -> Vec<(String, usize)> {
    lines
        .iter()
        .map(|line| {
            let text: String = line
                .spans
                .iter()
                .map(|span| span.content.as_ref())
                .collect();
            let width = crate::ui_text::display_width(&text);
            (text, width)
        })
        .filter(|(text, _)| !text.trim().is_empty())
        .collect()
}

/// Every row of a table is as wide as its borders, wide characters and
/// all: a wide character takes its cells once, never with a blank after it
/// that pushes its row's right border out of line.
#[test]
fn a_table_with_wide_characters_keeps_its_borders_in_line() {
    let rows = drawn(&render_text_block(WIDE_TABLE, 100));
    assert!(rows[0].0.trim_start().starts_with('┌'), "{rows:#?}");
    let width = rows[0].1;
    for (text, cells) in &rows {
        assert_eq!(*cells, width, "{rows:#?}");
        let last = text.trim_end().chars().last();
        assert!(matches!(last, Some('┐' | '│' | '┤' | '┘')), "{text}");
    }
    let row = &rows
        .iter()
        .find(|(text, _)| text.contains('❌'))
        .expect("row")
        .0;
    assert!(
        row.contains("❌ No (until restart)"),
        "one space after: {row}"
    );
}

/// The table being written streams in the live area row by row, drawn as
/// it will be printed: every row it shows so far lines up too.
#[test]
fn a_streaming_table_keeps_its_borders_in_line() {
    let partial = &WIDE_TABLE[..WIDE_TABLE.find("| 漢字").expect("last row")];
    let block = TurnBlock::Text {
        text: partial.to_string(),
    };
    let rows = drawn(&active_block_to_lines(&block, 100));
    assert!(
        rows.iter().any(|(text, _)| text.contains('✅')),
        "{rows:#?}"
    );
    let width = rows[0].1;
    assert!(rows.iter().all(|(_, cells)| *cells == width), "{rows:#?}");
}

/// Too wide for the terminal, a table's columns shrink to fit it exactly:
/// the widest gives first, and no row wraps past the edge to break the
/// borders.
#[test]
fn a_narrow_table_fits_the_terminal() {
    for width in [24, 30, 40, 50, 60] {
        let rows = drawn(&render_text_block(WIDE_TABLE, width));
        let table_width = rows[0].1;
        assert!(table_width <= width, "{width}: {rows:#?}");
        for (_, cells) in &rows {
            assert_eq!(*cells, table_width, "{width}: {rows:#?}");
        }
    }
}

/// A narrow column beside a long one: shrunk in proportion, the narrow one
/// fell under its 4-cell floor and was bumped back, so the table came out
/// wider than the terminal and its rows wrapped.
#[test]
fn a_tiny_column_beside_a_long_one_still_fits() {
    let table = "| id | what it says |\n|---|---|\n\
        | 1 | a sentence long enough to need the whole terminal and then some more |\n";
    for width in 20..=80 {
        let rows = drawn(&render_text_block(table, width));
        let table_width = rows[0].1;
        assert!(table_width <= width, "{width}: {rows:#?}");
        assert!(
            rows.iter().all(|(_, cells)| *cells == table_width),
            "{width}: {rows:#?}"
        );
    }
}

/// Graphemes whose width is not the sum of their characters' (`⚠️`, an
/// emoji with a variation selector) and emoji joined by a joiner, which the
/// sanitiser strips before the table is laid out: at every width, every row
/// is as wide as the borders.
#[test]
fn a_table_lines_up_at_every_width_with_emoji_sequences() {
    let table = "| who | note |\n|---|---|\n\
        | 👨‍💻 coder | ⚠️ maybe ⚠️ maybe ⚠️ maybe |\n\
        | ✅ done | ❌ no 漢字 ⚠️ |\n";
    for width in 16..=70 {
        let rows = drawn(&render_text_block(table, width));
        let table_width = rows[0].1;
        assert!(table_width <= width, "{width}: {rows:#?}");
        assert!(
            rows.iter().all(|(_, cells)| *cells == table_width),
            "{width}: {rows:#?}"
        );
    }
}

/// Your message keeps the input's colours (§9.4): a chip by its shape, an
/// `@path`, a `!cmd` in red, and the command only when submit said it was one,
/// so a pasted path is never dressed as a command.
#[test]
fn your_message_keeps_the_colours_it_was_typed_in() {
    let current_theme = theme();
    let fg_of = |line: &Line<'static>, text: &str| {
        line.spans
            .iter()
            .find(|span| span.content.contains(text))
            .unwrap_or_else(|| panic!("{text:?} in {line:?}"))
            .style
    };
    let line = render_user_bar(
        "fix @src/a.rs with [Pasted text #1 · 9 lines] and [Image #2]",
        None,
        120,
    )
    .remove(0);
    assert_eq!(fg_of(&line, "fix").fg, Some(current_theme.text));
    assert_eq!(fg_of(&line, "@src/a.rs").fg, Some(current_theme.tag_path));
    assert_eq!(
        fg_of(&line, "[Pasted text #1 · 9 lines]").fg,
        Some(current_theme.chip_paste)
    );
    assert_eq!(
        fg_of(&line, "[Image #2]").fg,
        Some(current_theme.chip_image)
    );

    let shell = render_user_bar("!pwd [Image #1]", None, 80).remove(0);
    assert_eq!(fg_of(&shell, "!pwd").fg, Some(current_theme.err));
    assert!(fg_of(&shell, "!pwd").add_modifier.contains(Modifier::BOLD));
    assert_eq!(
        fg_of(&shell, "[Image #1]").fg,
        Some(current_theme.chip_image)
    );

    let command = render_user_bar("/status [Image #1]", Some(7), 80).remove(0);
    assert_eq!(fg_of(&command, "/status").fg, Some(current_theme.accent));
    assert!(fg_of(&command, "/status")
        .add_modifier
        .contains(Modifier::BOLD));
    let path = render_user_bar("/Users/me/shot.png please", None, 80).remove(0);
    assert_eq!(
        fg_of(&path, "/Users/me/shot.png").fg,
        Some(current_theme.text)
    );
}

/// A chip that wraps keeps its colour on both rows, and every char of the
/// message is drawn once.
#[test]
fn a_wrapped_chip_keeps_its_colour_on_both_rows() {
    let current_theme = theme();
    let text = "see [Pasted text #1 · 212 lines] now";
    let lines = render_user_bar(text, None, 2 + 2 + 24 + 2);
    assert!(lines.len() >= 2, "{lines:?}");
    let drawn: String = lines
        .iter()
        .flat_map(|line| {
            line.spans
                .iter()
                .skip(2)
                .map(|span| span.content.to_string())
        })
        .collect::<Vec<_>>()
        .join(" ");
    assert_eq!(drawn.split_whitespace().collect::<Vec<_>>().join(" "), text);
    for line in &lines {
        for span in line.spans.iter().skip(2) {
            let in_chip = span.content.starts_with('[')
                || span.content.ends_with(']')
                || span.content.contains("text #");
            if in_chip {
                assert_eq!(span.style.fg, Some(current_theme.chip_paste), "{span:?}");
            }
        }
    }
}

/// A prompt with Windows line ends (one recalled from a saved session) keeps
/// its colours on the lines after the first: the stripped `\r` still counts.
#[test]
fn a_crlf_message_keeps_its_colours_on_later_lines() {
    let current_theme = theme();
    let lines = render_user_bar("first\r\nsee @src/x.rs now", None, 80);
    assert_eq!(lines.len(), 2);
    let path = lines[1]
        .spans
        .iter()
        .find(|span| span.content == "@src/x.rs")
        .unwrap_or_else(|| panic!("{:?}", lines[1]));
    assert_eq!(path.style.fg, Some(current_theme.tag_path));
}
