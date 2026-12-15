//! An edit's diff: rows and context, tinted words, syntax colours, tabs, the theme, kinds.

#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

fn change(before: Option<&str>, after: &str) -> FileChange {
    FileChange {
        path: "src/keys.rs".to_string(),
        before: before.map(ToString::to_string),
        after: after.to_string(),
    }
}

fn block(before: Option<&str>, after: &str, extent: Extent) -> DiffBlock {
    DiffBlock::build(
        &change(before, after),
        extent,
        &HighlightTheme::default_dark(),
        &Tokens::dark(),
    )
}

fn lines(block: &DiffBlock) -> Vec<(Sign, usize, String)> {
    block
        .rows
        .iter()
        .filter_map(|row| match row {
            DiffRow::Line(line) => Some((line.sign, line.number, line.text.to_string())),
            DiffRow::Hunk(_) => None,
        })
        .collect()
}

const OLD: &str = "fn keys() {\n    let save = hint(\"enter\", \"save\");\n    let skip = hint(\"esc\", \"leave out\");\n    row(&[save, skip])\n}\n";
const NEW: &str = "fn keys() {\n    let save = hint(\"enter\", \"save\");\n    let skip = hint(\"esc\", \"skip\");\n    row(&[save, skip])\n}\n";

#[test]
fn a_changed_line_is_a_removed_row_then_an_added_one_with_one_row_of_context() {
    let diff = block(Some(OLD), NEW, Extent::Step);
    assert_eq!(
        lines(&diff),
        [
            (
                Sign::Context,
                2,
                "    let save = hint(\"enter\", \"save\");".to_string()
            ),
            (
                Sign::Removed,
                3,
                "    let skip = hint(\"esc\", \"leave out\");".to_string()
            ),
            (
                Sign::Added,
                3,
                "    let skip = hint(\"esc\", \"skip\");".to_string()
            ),
            (Sign::Context, 4, "    row(&[save, skip])".to_string()),
        ]
    );
    assert!(
        matches!(&diff.rows[0], DiffRow::Hunk(words) if words == "⋯ fn keys · lines 2–4"),
        "a hunk that does not start the file is headed by its definition: {:?}",
        diff.rows[0]
    );
    assert_eq!(diff.more, None);
}

#[test]
fn the_whole_diff_has_three_rows_of_context() {
    let diff = block(Some(OLD), NEW, Extent::Whole);
    assert_eq!(lines(&diff).len(), 6, "five lines of the file and the pair");
    assert!(
        matches!(&diff.rows[0], DiffRow::Line(line) if line.number == 1),
        "a hunk at the top of the file has no header"
    );
}

#[test]
fn the_words_that_changed_are_tinted_and_the_rest_of_the_row_is_not() {
    let t = Tokens::dark();
    let diff = block(Some(OLD), NEW, Extent::Step);
    let tinted = |sign: Sign| -> Vec<String> {
        diff.rows
            .iter()
            .filter_map(|row| match row {
                DiffRow::Line(line) if line.sign == sign => Some(line),
                _ => None,
            })
            .flat_map(|line| {
                line.highlights
                    .iter()
                    .filter(|(_, style)| {
                        style.background_color == Some(t.sign_add)
                            || style.background_color == Some(t.sign_remove)
                    })
                    .map(|(range, _)| line.text[range.clone()].to_string())
                    .collect::<Vec<_>>()
            })
            .collect()
    };
    let removed = tinted(Sign::Removed).concat();
    assert!(
        removed.contains("leave") && removed.contains("out"),
        "{removed}"
    );
    assert!(
        !removed.contains("hint"),
        "unchanged words stay as they are"
    );
    assert!(tinted(Sign::Added).concat().contains("skip"));
    assert!(tinted(Sign::Context).is_empty());
}

#[test]
fn the_code_has_syntax_colours_from_the_highlighter() {
    let diff = block(Some(OLD), NEW, Extent::Whole);
    let DiffRow::Line(first) = &diff.rows[0] else {
        panic!("a line");
    };
    assert!(
        first
            .highlights
            .iter()
            .any(|(range, style)| &first.text[range.clone()] == "fn" && style.color.is_some()),
        "{:?}",
        first.highlights
    );
}

#[test]
fn a_new_file_shows_three_rows_and_says_how_many_it_left_out() {
    let code = (1..=30).fold(String::new(), |all, n| all + &format!("let n{n} = {n};\n"));
    let diff = block(None, &code, Extent::Step);
    assert_eq!(diff.rows.len(), 3, "three rows and no header");
    assert_eq!(diff.more.as_deref(), Some("… 27 more lines"));
    assert!(lines(&diff).iter().all(|(sign, ..)| *sign == Sign::Added));
    let whole = block(None, &code, Extent::Whole);
    assert_eq!((whole.rows.len(), whole.more), (30, None));
}

#[test]
fn tabs_become_spaces() {
    let tabbed = block(Some("x\n"), "\tlet a = 1;\n", Extent::Step);
    assert!(lines(&tabbed)
        .iter()
        .any(|(_, _, text)| text == "    let a = 1;"));
}

#[test]
fn a_diff_is_drawn_again_in_the_theme_that_is_in_force() {
    let result = serde_json::json!({
        "code": "ok",
        "data": {"path": "a.rs", "before": "let a = 1;\n", "after": "let a = 2;\n"}
    })
    .to_string();
    let edit = EditFacts::of("edit", &result).expect("an edit");
    let (dark, light) = (Tokens::dark(), Tokens::light());
    let theme = HighlightTheme::default_dark();
    let first = edit.block(false, &theme, &dark);
    assert!(
        Rc::ptr_eq(&first, &edit.block(false, &theme, &dark)),
        "kept"
    );
    let again = edit.block(false, &theme, &light);
    assert!(!Rc::ptr_eq(&first, &again), "a new theme redraws it");
}

#[test]
fn languages_come_from_the_extension() {
    assert_eq!(language_of("clients/app/src/lib.rs"), "rust");
    assert_eq!(language_of("web/app.TSX"), "tsx");
    assert_eq!(language_of("Makefile"), "text");
}

#[test]
fn only_a_successful_edit_or_write_is_an_edit_and_a_new_file_says_so() {
    let result = serde_json::json!({
        "code": "ok",
        "data": {"path": "a.rs", "before": "x\n", "after": "y\nz\n"}
    })
    .to_string();
    let edit = EditFacts::of("edit", &result).expect("an edit");
    assert_eq!((edit.added, edit.removed, edit.created), (2, 1, false));
    let created = serde_json::json!({
        "code": "ok",
        "data": {"path": "b.rs", "created": true, "after": "y\n"}
    })
    .to_string();
    let new = EditFacts::of("write", &created).expect("a new file");
    assert!(new.created);
    // A write that changed nothing is no edit: no card, no `+0`.
    let unchanged = serde_json::json!({
        "code": "ok",
        "data": {"path": "b.rs", "created": false, "unchanged": true}
    })
    .to_string();
    assert!(EditFacts::of("write", &unchanged).is_none());
    assert!(EditFacts::of("read", &result).is_none());
    assert!(EditFacts::of("edit", "{\"code\":\"error\",\"error\":\"no\"}").is_none());
}
