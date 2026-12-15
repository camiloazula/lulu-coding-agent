#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;
use crate::theme::{with_theme, Background, Depth, Theme, Token};
use crate::turn::render::block_to_lines;
use crate::turn::TurnBlock;
use agent::config::DiffPalette;
use serde_json::Value;

fn line_to_string(line: &Line<'static>) -> String {
    line.spans
        .iter()
        .map(|s| s.content.as_ref())
        .collect::<String>()
}

fn lines_to_strings(lines: &[Line<'static>]) -> Vec<String> {
    lines.iter().map(line_to_string).collect()
}

/// A settled step as the transcript draws it: its row, then its diff. The
/// call named the path its result reports, and is labelled as the agent
/// labels it.
fn step(name: &str, result_json: &str, width: usize) -> Vec<Line<'static>> {
    let result: Value = serde_json::from_str(result_json).unwrap_or_default();
    let args = serde_json::json!({ "path": result.pointer("/data/path") });
    block_to_lines(
        &TurnBlock::ToolCall {
            label: crate::registration::label_of(name, &args),
            call_id: String::new(),
            name: name.to_string(),
            args,
            status: ToolStatus::Done,
            result: Some(result_json.to_string()),
            progress: agent::turn::Progress::default(),
            elapsed_ms: Some(22),
        },
        width,
    )
}

fn edit_json(path: &str, before: &str, after: &str) -> String {
    serde_json::json!({
        "code": "ok",
        "data": { "path": path, "before": before, "after": after }
    })
    .to_string()
}

fn create_json(path: &str, after: &str) -> String {
    serde_json::json!({
        "code": "ok",
        "data": { "path": path, "after": after, "created": true }
    })
    .to_string()
}

/// `lines 1..=n` as `line 1\n…`.
fn numbered(n: usize) -> String {
    (1..=n)
        .map(|at| format!("line {at}\n"))
        .collect::<Vec<_>>()
        .concat()
}

/// `  ✓ Verb    path` … `meta`, the meta's last cell two before the edge.
fn step_row(start: &str, meta: &str, width: usize) -> String {
    let pad = width - 2 - crate::ui_text::display_width(start) - meta.chars().count();
    format!("{start}{}{meta}", " ".repeat(pad))
}

/// End-to-end smoke test: a JSON envelope of the exact shape `capability-io`
/// emits for a successful `write`. If the renderer falls through, the field
/// names here drifted from the sandbox's, or the `code` matching changed.
#[test]
fn renders_write_envelope_matching_actual_sandbox_shape() {
    // `capability_io::response::ToolResponse::ok` serialising a `WriteData`.
    let result_json = serde_json::json!({
        "code": "ok",
        "summary": "CREATED tmp/diff_test.rs (3 lines, 36 bytes)",
        "data": {
            "path": "tmp/diff_test.rs",
            "sha256": "0123abc",
            "bytes": 36,
            "line_count": 3,
            "created": true,
            "after": "fn main() {\n    println!(\"hello\");\n}\n",
            // `before` is None for a new file and `truncated` false: serde
            // skips both.
        }
    })
    .to_string();
    assert!(
        diff("write", ToolStatus::Done, &result_json, 80).is_some(),
        "the sandbox's shape must draw a diff, not the plain row"
    );
    let lines = step("write", &result_json, 80);
    let text = lines_to_strings(&lines);
    assert_eq!(
        text[0],
        step_row("  ✓ Create  tmp/diff_test.rs", "+3 · 22ms", 80)
    );
    assert_eq!(lines[0].spans[1].style.fg, Some(theme().ok));
    let joined = text.join("\n");
    assert!(joined.contains("fn main()"));
    assert!(joined.contains("println!(\"hello\")"));
}

#[test]
fn renders_edit_envelope_matching_actual_sandbox_shape() {
    let result_json = serde_json::json!({
        "code": "ok",
        "summary": "EDITED tmp/diff_test.rs: replaced 1-line block with 1-line block",
        "data": {
            "path": "tmp/diff_test.rs",
            "sha256": "9876def",
            "bytes": 43,
            "old_lines": 1,
            "new_lines": 1,
            "before": "fn main() {\n    println!(\"hello\");\n}\n",
            "after": "fn main() {\n    println!(\"hello, world\");\n}\n",
        }
    })
    .to_string();
    let text = lines_to_strings(&step("edit", &result_json, 80));
    assert_eq!(
        text[0],
        step_row("  ✓ Edit    tmp/diff_test.rs", "+1 −1 · 22ms", 80)
    );
    assert!(text.join("\n").contains("hello, world"));
}

#[test]
fn returns_none_for_non_edit_write_tools() {
    let result = r#"{"code":"ok","data":{"path":"x","before":"a","after":"b"}}"#;
    assert!(diff("bash", ToolStatus::Done, result, 80).is_none());
    assert!(!shows_diff("bash", ToolStatus::Done, Some(result)));
}

#[test]
fn returns_none_for_error_status() {
    let result = r#"{"code":"ok","data":{"path":"x","before":"a","after":"b"}}"#;
    assert!(diff("edit", ToolStatus::Error, result, 80).is_none());
    assert!(diff("edit", ToolStatus::Running, result, 80).is_none());
    assert!(shows_diff("edit", ToolStatus::Done, Some(result)));
    assert!(!shows_diff("edit", ToolStatus::Done, None));
}

#[test]
fn returns_none_for_truncated_capture() {
    // A capture cut at its limit is `truncated`, one meaning of the code.
    let result =
        r#"{"code":"truncated","data":{"path":"x","before":"a","after":"b","truncated":true}}"#;
    assert!(diff("edit", ToolStatus::Done, result, 80).is_none());
    // The step is then an ordinary row, not a diff block.
    let text = lines_to_strings(&step("edit", result, 80));
    assert_eq!(
        text,
        [step_row("  ✓ Edit    x", "22ms", 80)],
        "the ordinary row, in its label's words"
    );
}

/// A `write` of what the file already held draws as one row that says
/// `unchanged`: no diff, and not a new empty file's `+0`.
#[test]
fn a_write_that_changed_nothing_is_one_row_that_says_unchanged() {
    let result = serde_json::json!({
        "code": "ok",
        "summary": "UNCHANGED x.rs: it already has exactly this content",
        "data": { "path": "x.rs", "bytes": 4, "line_count": 1, "created": false, "unchanged": true }
    })
    .to_string();
    assert!(diff("write", ToolStatus::Done, &result, 80).is_none());
    let text = lines_to_strings(&step("write", &result, 80));
    assert_eq!(text.len(), 1, "{text:#?}");
    assert!(text[0].contains("unchanged"), "{text:#?}");
    assert!(
        text[0].contains("Write") && !text[0].contains("Create"),
        "{text:#?}"
    );
    assert!(!text[0].contains('+'), "{text:#?}");
}

/// The diffs mockup's edit: a hunk header naming the function, context in
/// syntax colours, a changed pair, an added row, and the `+2 −1` counts.
#[test]
fn an_edit_matches_the_diffs_mockup() {
    let mut before = numbered(37);
    before.push_str(
        "pub(crate) fn client(cfg: &Config) -> Result<Client> {\n\
         \x20   let timeout = Duration::from_secs(30);\n\
         \x20   Client::builder()\n\
         \x20       .timeout(timeout)\n\
         \x20       .build()\n\
         }\n",
    );
    let after = before
        .replace("from_secs(30)", "from_secs(cfg.timeout_secs)")
        .replace(
            "        .timeout(timeout)\n",
            "        .timeout(timeout)\n        .connect_timeout(Duration::from_secs(5))\n",
        );
    let lines = step(
        "edit",
        &edit_json("sdk/providers/src/http.rs", &before, &after),
        100,
    );
    assert_eq!(
        lines_to_strings(&lines)
            .iter()
            .map(|row| row.trim_end())
            .collect::<Vec<_>>(),
        [
            step_row("  ✓ Edit    sdk/providers/src/http.rs", "+2 −1 · 22ms", 100).as_str(),
            "             ⋯ fn client · lines 38–43",
            "       38    pub(crate) fn client(cfg: &Config) -> Result<Client> {",
            "       39 −      let timeout = Duration::from_secs(30);",
            "       39 +      let timeout = Duration::from_secs(cfg.timeout_secs);",
            "       40        Client::builder()",
            "       41            .timeout(timeout)",
            "       42 +          .connect_timeout(Duration::from_secs(5))",
            "       43            .build()",
        ]
    );
    // The counts in `ok` and `err`, the time in `hint`.
    let meta: Vec<(&str, Option<Color>)> = lines[0]
        .spans
        .iter()
        .rev()
        .take(4)
        .map(|span| (span.content.as_ref(), span.style.fg))
        .collect();
    assert_eq!(
        meta,
        [
            (" · 22ms", Some(theme().hint)),
            ("−1", Some(theme().err)),
            (" ", None),
            ("+2", Some(theme().ok)),
        ]
    );
    // The header in `hint`; the code keeps its syntax colours.
    assert!(lines[1]
        .spans
        .iter()
        .filter(|span| !span.content.trim().is_empty())
        .all(|span| span.style.fg == Some(theme().hint)));
    assert!(lines[2]
        .spans
        .iter()
        .any(|span| span.content == "fn" && span.style.fg == Some(theme().syn_keyword)));
}

#[test]
fn a_hunk_at_the_top_of_the_file_has_no_header() {
    let before = numbered(5);
    let after = before.replace("line 1\n", "first\n");
    let text = lines_to_strings(&step("edit", &edit_json("a.txt", &before, &after), 80));
    assert!(text.iter().all(|row| !row.contains('⋯')), "{text:#?}");
    assert!(text[1].trim_start().starts_with("1 −"), "{text:#?}");
}

#[test]
fn distant_hunks_each_get_a_header_and_the_middle_is_skipped() {
    let before = numbered(40);
    let after = before
        .replace("line 2\n", "line TWO\n")
        .replace("line 38\n", "line THIRTY-EIGHT\n");
    let text = lines_to_strings(&step("edit", &edit_json("two.txt", &before, &after), 80));
    let headers: Vec<&str> = text
        .iter()
        .filter(|row| row.contains('⋯'))
        .map(|row| row.trim())
        .collect();
    assert_eq!(headers, ["⋯ lines 37–39"], "{text:#?}");
    assert!(text.iter().any(|row| row.contains("line TWO")));
    assert!(text.iter().any(|row| row.contains("line THIRTY-EIGHT")));
    assert!(!text.iter().any(|row| row.contains("line 20")));
}

/// Past 12 rows the diff folds: `… N more lines` counts the code rows left.
#[test]
fn a_long_diff_folds_after_twelve_rows() {
    let before = numbered(30);
    let after = (1..=20).fold(before.clone(), |text, at| {
        text.replacen(&format!("line {at}\n"), &format!("new {at}\n"), 1)
    });
    let lines = step("edit", &edit_json("long.txt", &before, &after), 80);
    // The step row, 12 rows, the fold row.
    assert_eq!(lines.len(), 1 + 12 + 1);
    // 20 removed + 20 added + 1 context row, 12 of them shown.
    let fold = line_to_string(&lines[13]);
    assert_eq!(fold.trim(), "… 29 more lines  ctrl+o expand");
    assert_eq!(fold.find('…'), Some(13), "in the code column");
    // The count in `hint`; the key that shows the rest as a hint's key
    // (§9.7), in `text` bold, then its word in `hint`.
    let spans: Vec<&Span<'static>> = lines[13]
        .spans
        .iter()
        .filter(|span| !span.content.trim().is_empty())
        .collect();
    assert_eq!(spans[0].style.fg, Some(theme().hint));
    let [.., key, words] = spans.as_slice() else {
        panic!("{spans:?}");
    };
    assert_eq!(key.content, "ctrl+o");
    assert_eq!(key.style.fg, Some(theme().text));
    assert!(key.style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(words.content, "expand");
    assert_eq!(words.style.fg, Some(theme().hint));
}

/// The detail view's diff is whole (§9.15): no fold, three rows of context.
#[test]
fn the_whole_diff_has_every_row_and_more_context() {
    let before = numbered(30);
    let after = (1..=20).fold(before.clone(), |text, at| {
        text.replacen(&format!("line {at}\n"), &format!("new {at}\n"), 1)
    });
    let result = edit_json("long.txt", &before, &after);
    let edit = whole(&capture("edit", ToolStatus::Done, &result).unwrap(), 80);
    let text = lines_to_strings(&edit.rows);
    // 20 removed, 20 added, 3 context rows after them; no fold row.
    assert_eq!(text.len(), 43, "{text:#?}");
    assert!(!text.iter().any(|row| row.contains("more line")));
    assert!(text[42].trim_end().ends_with("line 23"), "{text:#?}");
    let created = create_json("new.rs", &numbered(24));
    let created = whole(&capture("write", ToolStatus::Done, &created).unwrap(), 80);
    assert_eq!(created.rows.len(), 24, "a new file whole");
}

/// A fold that lands on a hunk header drops the header: no header is drawn
/// without its rows, and `N more lines` counts that hunk's code rows.
#[test]
fn a_fold_never_ends_on_a_hunk_header() {
    let before = numbered(40);
    // Lines 1–5 replaced: 5 removed, 5 added, 1 context row (11 rows, no
    // header); line 30 changed: a header, then 4 rows.
    let after = (1..=5)
        .fold(before.clone(), |text, at| {
            text.replacen(&format!("line {at}\n"), &format!("new {at}\n"), 1)
        })
        .replace("line 30\n", "line THIRTY\n");
    let text = lines_to_strings(&step("edit", &edit_json("fold.txt", &before, &after), 80));
    // The step row, 11 rows, the fold row.
    assert_eq!(text.len(), 1 + 11 + 1, "{text:#?}");
    assert!(!text[11].contains('⋯'), "{text:#?}");
    assert_eq!(
        text[12].trim(),
        "… 4 more lines  ctrl+o expand",
        "{text:#?}"
    );
}

/// A new file shows its first 3 rows, then what the fold hides.
#[test]
fn a_new_file_shows_its_first_three_rows() {
    let content = numbered(24);
    let lines = step(
        "write",
        &create_json("sdk/config/src/timeouts.rs", &content),
        100,
    );
    let text: Vec<String> = lines_to_strings(&lines)
        .iter()
        .map(|row| row.trim_end().to_string())
        .collect();
    assert_eq!(
        text,
        [
            step_row("  ✓ Create  sdk/config/src/timeouts.rs", "+24 · 22ms", 100).as_str(),
            "        1 +  line 1",
            "        2 +  line 2",
            "        3 +  line 3",
            "             … 21 more lines  ctrl+o expand",
        ]
    );
    // Three lines or fewer: all of them, no fold row.
    let small = lines_to_strings(&step("write", &create_json("new.rs", "a\nb\nc\n"), 80));
    assert_eq!(small.len(), 4);
    assert!(!small.iter().any(|row| row.contains("more line")));
}

/// A write over an existing file changes it: an `Edit` with both counts.
#[test]
fn overwriting_a_file_is_an_edit() {
    let result = serde_json::json!({
        "code": "ok",
        "data": { "path": "a.txt", "before": "a\nb\n", "after": "a\nc\n", "created": false }
    })
    .to_string();
    let text = lines_to_strings(&step("write", &result, 80));
    assert_eq!(text[0], step_row("  ✓ Edit    a.txt", "+1 −1 · 22ms", 80));
}

#[test]
fn long_lines_get_truncated_with_ellipsis() {
    let huge_line: String = "x".repeat(500);
    let before = format!("a\n{huge_line}\nc\n");
    let after = format!("a\n{huge_line}-EDITED\nc\n");
    let out = step("edit", &edit_json("wide.rs", &before, &after), 80);
    let truncated = out
        .iter()
        .skip(1)
        .filter(|line| line_to_string(line).trim_end().ends_with('…'));
    assert_eq!(truncated.count(), 2, "both long rows end in …");
    assert!(out
        .iter()
        .all(|line| crate::ui_text::line_width(line) <= 80 - RIGHT_MARGIN as usize));
}

#[test]
fn wide_unicode_diff_rows_stay_inside_the_cell_budget() {
    let lines = step(
        "edit",
        &edit_json("wide.rs", "old\n", "你好世界你好世界\n"),
        20,
    );
    assert!(
        lines
            .iter()
            .skip(1)
            .all(|line| crate::ui_text::line_width(line) <= 20),
        "diff body rows obey terminal-cell width"
    );
}

#[test]
fn diff_background_respects_shared_turn_margins() {
    let width = 80;
    let lines = step("write", &create_json("new.rs", "short\n"), width);
    let added = &lines[1];
    assert_eq!(added.spans[0].content.as_ref(), "  ");
    assert_eq!(added.spans[0].style.bg, None, "left margin stays unpainted");
    assert!(
        added.spans[1..]
            .iter()
            .all(|span| span.style.bg == Some(theme().diff_add)),
        "every cell inside the diff body carries the row tint"
    );
    assert_eq!(
        crate::ui_text::line_width(added),
        width - RIGHT_MARGIN as usize,
        "the rendered tint stops before the shared right margin"
    );
}

/// The sign cell: `+` and `−` bold in the sign colours, blank for context;
/// the line number in `hint`, right-aligned in 5 cells.
#[test]
fn a_row_is_its_number_its_sign_and_its_code() {
    let lines = step("edit", &edit_json("a.txt", "a\nb\nc\n", "a\nB\nc\n"), 80);
    let sign = |line: &Line<'static>| line.spans[4].clone();
    let (context, removed, added) = (&lines[1], &lines[2], &lines[3]);
    assert_eq!(context.spans[2].content, "    1");
    assert_eq!(context.spans[2].style.fg, Some(theme().hint));
    assert_eq!(sign(context).content, " ");
    assert_eq!(
        context.spans[1..].iter().find_map(|span| span.style.bg),
        None
    );
    assert_eq!(sign(removed).content, "−");
    assert_eq!(sign(removed).style.fg, Some(theme().sign_del));
    assert!(sign(removed).style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(sign(added).content, "+");
    assert_eq!(sign(added).style.fg, Some(theme().sign_add));
    assert!(sign(added).style.add_modifier.contains(Modifier::BOLD));
}

/// The background of the cells holding `text` in `line`.
fn bg_of(line: &Line<'static>, text: &str) -> Option<Color> {
    line.spans
        .iter()
        .find(|span| span.content.contains(text))
        .unwrap_or_else(|| panic!("no {text} in {}", line_to_string(line)))
        .style
        .bg
}

fn word_pair() -> String {
    edit_json(
        "src/http.rs",
        "fn a() {\n    let t = from_secs(30);\n}\n",
        "fn a() {\n    let t = from_secs(cfg.timeout);\n}\n",
    )
}

/// Dark, light and colour-blind, 24-bit and 256-colour: rows, signs and
/// words take the theme's diff tokens; in 256-colour dark mode the rows are
/// not tinted and the words are.
#[test]
fn diff_rows_take_their_colours_from_the_theme() {
    for (mode, depth, diffs) in [
        (Background::Dark, Depth::TrueColor, DiffPalette::Standard),
        (Background::Light, Depth::TrueColor, DiffPalette::Standard),
        (
            Background::Dark,
            Depth::TrueColor,
            DiffPalette::ColourBlindSafe,
        ),
        (
            Background::Light,
            Depth::TrueColor,
            DiffPalette::ColourBlindSafe,
        ),
        (Background::Dark, Depth::Ansi256, DiffPalette::Standard),
        (Background::Light, Depth::Ansi256, DiffPalette::Standard),
        (
            Background::Dark,
            Depth::Ansi256,
            DiffPalette::ColourBlindSafe,
        ),
    ] {
        let theme = Theme::new(mode, depth, diffs);
        let lines = with_theme(theme, || step("edit", &word_pair(), 80));
        let case = format!("{mode:?} {depth:?} {diffs:?}");
        let (removed, added) = (&lines[2], &lines[3]);
        assert_eq!(removed.spans[4].style.fg, Some(theme.sign_del), "{case}");
        assert_eq!(added.spans[4].style.fg, Some(theme.sign_add), "{case}");
        // The changed words.
        assert_eq!(bg_of(removed, "30"), Some(theme.diff_del_word), "{case}");
        assert_eq!(bg_of(added, "cfg"), Some(theme.diff_add_word), "{case}");
        // The rest of the row: its tint, or none where the theme has none.
        let tint = |colour: Color| (colour != Color::Reset).then_some(colour);
        assert_eq!(bg_of(removed, "let"), tint(theme.diff_del), "{case}");
        assert_eq!(bg_of(added, "let"), tint(theme.diff_add), "{case}");
        let tokens: Vec<Color> = Token::ALL.iter().map(|token| theme.get(*token)).collect();
        for span in lines.iter().flat_map(|line| &line.spans) {
            for colour in [span.style.fg, span.style.bg].into_iter().flatten() {
                assert!(tokens.contains(&colour), "{case}: {colour:?}");
            }
        }
    }
    // 256-colour dark: no row tint at all, only the words.
    let theme = Theme::new(Background::Dark, Depth::Ansi256, DiffPalette::Standard);
    let lines = with_theme(theme, || step("edit", &word_pair(), 80));
    for line in &lines[2..4] {
        let painted: Vec<Color> = line.spans.iter().filter_map(|span| span.style.bg).collect();
        assert!(!painted.is_empty());
        assert!(
            painted
                .iter()
                .all(|bg| [theme.diff_add_word, theme.diff_del_word].contains(bg)),
            "{painted:?}"
        );
    }
}

/// With `NO_COLOR` nothing is painted; the signs still say what changed.
#[test]
fn with_no_color_the_signs_carry_the_change() {
    let theme = Theme::new(Background::Dark, Depth::None, DiffPalette::Standard);
    let lines = with_theme(theme, || step("edit", &word_pair(), 80));
    for span in lines.iter().flat_map(|line| &line.spans) {
        assert!(span.style.bg.is_none_or(|bg| bg == Color::Reset));
    }
    assert_eq!(lines[2].spans[4].content, "−");
    assert_eq!(lines[3].spans[4].content, "+");
}
