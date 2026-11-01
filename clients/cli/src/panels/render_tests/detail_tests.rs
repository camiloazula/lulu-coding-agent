//! The detail view (design spec §9.15) as the `detail` mockup draws it, in
//! dark and light: the step's row with its place among the steps, the rules,
//! the whole diff, the keys and the status line; its search and its notice.

use agent::config::DiffPalette;
use ratatui::style::Modifier;

use super::*;
use crate::theme::theme;
use crate::turn::{ToolStatus, TurnBlock};

/// The mockup's terminal: 1040 × 700 px of 14 px monospace.
const WIDTH: u16 = 120;
const HEIGHT: u16 = 32;

/// The mockup's file: `http.rs` from line 35, before and after the edit.
fn http_rs() -> (String, String) {
    let mut before = (1..=34)
        .map(|at| format!("// line {at}\n"))
        .collect::<Vec<_>>()
        .concat();
    before.push_str(
        "use std::time::Duration;\n\
         \n\
         /// The HTTP client every provider request goes through.\n\
         pub(crate) fn client(cfg: &Config) -> Result<Client> {\n\
         \x20   let timeout = Duration::from_secs(30);\n\
         \x20   Client::builder()\n\
         \x20       .timeout(timeout)\n\
         \x20       .build()\n\
         \x20       .map_err(ProviderError::client)\n\
         }\n",
    );
    let after = before
        .replace("from_secs(30)", "from_secs(cfg.timeout_secs)")
        .replace(
            "        .timeout(timeout)\n",
            "        .timeout(timeout)\n        .connect_timeout(Duration::from_secs(5))\n",
        );
    (before, after)
}

fn step(name: &str, args: serde_json::Value, result: serde_json::Value, ms: u64) -> TurnBlock {
    TurnBlock::ToolCall {
        label: crate::registration::label_of(name, &args),
        call_id: String::new(),
        name: name.to_string(),
        args,
        status: ToolStatus::Done,
        result: Some(result.to_string()),
        progress: agent::turn::Progress::default(),
        elapsed_ms: Some(ms),
    }
}

fn read(path: &str) -> TurnBlock {
    step(
        "read",
        serde_json::json!({ "path": path }),
        serde_json::json!({ "code": "ok", "data": { "lines": 3, "excerpt": "   1: a" } }),
        9,
    )
}

/// Seven steps, the mockup's edit the third; the view open on it.
pub(super) fn detail_app() -> crate::app::App {
    let (before, after) = http_rs();
    let path = "sdk/providers/src/http.rs";
    let mut app = status_app();
    for block in [
        read("sdk/providers/src/lib.rs"),
        read(path),
        step(
            "edit",
            serde_json::json!({ "path": path }),
            serde_json::json!({
                "code": "ok",
                "data": { "path": path, "before": before, "after": after },
            }),
            22,
        ),
        step(
            "bash",
            serde_json::json!({ "command": "cargo test -p providers" }),
            serde_json::json!({ "code": "ok", "data": { "exit": 0, "output": "ok" } }),
            6_200,
        ),
        read("sdk/providers/src/openai.rs"),
        read("sdk/providers/src/anthropic.rs"),
        TurnBlock::Thinking {
            text: "The **connect** timeout needs its own setting.".to_string(),
            elapsed_ms: Some(3_000),
        },
    ] {
        app.push_transcript_cell(block);
    }
    assert!(app.open_detail());
    app.detail.as_mut().unwrap().step = 2;
    app
}

/// The view drawn on a `width` × `height` screen, and where it leaves the
/// cursor.
fn drawn(
    app: &mut crate::app::App,
    width: u16,
    height: u16,
) -> (Buffer, Option<ratatui::layout::Position>) {
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
    let cursor = {
        let mut frame = Frame::for_test(&mut buffer);
        crate::tui::detail::render(app, &mut frame);
        frame.cursor_position()
    };
    (buffer, cursor)
}

fn screen(buffer: &Buffer) -> Vec<String> {
    (0..buffer.area.height).map(|y| row_at(buffer, y)).collect()
}

/// The cells of row `y` whose symbols spell `text`, from its first match.
fn cells(buffer: &Buffer, y: u16, text: &str) -> Vec<ratatui::buffer::Cell> {
    let row: Vec<String> = (0..buffer.area.width)
        .map(|x| buffer[(x, y)].symbol().to_string())
        .collect();
    let want: Vec<String> = text.chars().map(String::from).collect();
    let at = (0..row.len())
        .find(|at| row[*at..].starts_with(&want))
        .unwrap_or_else(|| panic!("no {text:?} on row {y}: {}", row.concat()));
    (at..at + want.len())
        .map(|x| buffer[(u16::try_from(x).unwrap(), y)].clone())
        .collect()
}

/// The detail mockup, dark and light: the step row with `step 3 of 7` two
/// cells before the edge, a rule, the whole diff with three rows of context,
/// a rule, the keys, the status line; no cursor.
#[test]
fn the_detail_view_matches_the_detail_mockup() {
    let rule = format!("  {}", "─".repeat(usize::from(WIDTH) - 4));
    for mode in [Mode::Dark, Mode::Light] {
        let theme = Theme::new(mode, Depth::TrueColor, DiffPalette::Standard);
        let (buffer, cursor) = with_theme(theme, || drawn(&mut detail_app(), WIDTH, HEIGHT));
        let rows = screen(&buffer);
        let step_row = format!(
            "  ✓ Edit    sdk/providers/src/http.rs{}+2 −1 · 22ms  step 3 of 7",
            " ".repeat(56)
        );
        let mut expected = vec![
            step_row.as_str(),
            rule.as_str(),
            "             ⋯ lines 36–45",
            "       36",
            "       37    /// The HTTP client every provider request goes through.",
            "       38    pub(crate) fn client(cfg: &Config) -> Result<Client> {",
            "       39 −      let timeout = Duration::from_secs(30);",
            "       39 +      let timeout = Duration::from_secs(cfg.timeout_secs);",
            "       40        Client::builder()",
            "       41            .timeout(timeout)",
            "       42 +          .connect_timeout(Duration::from_secs(5))",
            "       43            .build()",
            "       44            .map_err(ProviderError::client)",
            "       45    }",
        ];
        expected.extend(std::iter::repeat_n("", usize::from(HEIGHT) - 5 - 12));
        expected.extend([
            rule.as_str(),
            "  ↑↓ scroll  ·  ←→ previous or next step  ·  / search  ·  y copy  ·  \
             esc back to the conversation",
        ]);
        assert_eq!(rows[..rows.len() - 1], expected[..], "{mode:?}");
        assert_eq!(rows[0].chars().count(), usize::from(WIDTH) - 2, "{mode:?}");
        assert!(
            rows[rows.len() - 1].starts_with(
                "  ● default  ·  nemotron-3.5-lightning  ·  effort: low  ·  profile agents"
            ),
            "{mode:?}: the status line: {rows:#?}"
        );
        assert_eq!(cursor, None, "{mode:?}");

        // Its colours: the counter and the rules in `hint`, the signs and
        // tints of §9.7, the key words of §9.2.
        let hint = Some(theme.hint);
        assert_eq!(cells(&buffer, 0, "step 3 of 7")[0].fg, theme.hint);
        assert_eq!(cells(&buffer, 1, "──")[0].fg, theme.hint);
        assert_eq!(cells(&buffer, HEIGHT - 3, "──")[0].fg, theme.hint);
        let sign = &cells(&buffer, 7, "+")[0];
        assert_eq!((sign.fg, sign.bg), (theme.sign_add, theme.diff_add));
        assert!(sign.modifier.contains(Modifier::BOLD));
        assert_eq!(cells(&buffer, 6, "30")[0].bg, theme.diff_del_word);
        let key = &cells(&buffer, HEIGHT - 2, "↑↓")[0];
        assert_eq!(key.fg, theme.text);
        assert!(key.modifier.contains(Modifier::BOLD));
        assert_eq!(Some(cells(&buffer, HEIGHT - 2, "scroll")[0].fg), hint);
    }
}

/// `/ search`: the lower rule is the field, `/ query` with the caret after
/// it and `1 of 3` on the right; every occurrence on `accent_soft`, the
/// current one bold.
#[test]
fn the_search_field_and_its_matches() {
    let mut app = detail_app();
    app.open_detail_search();
    for ch in "TIMEOUT".chars() {
        app.type_detail_search(Edit::Insert(ch));
    }
    let (buffer, cursor) = drawn(&mut app, WIDTH, HEIGHT);
    let field = row_at(&buffer, HEIGHT - 3);
    assert!(field.starts_with("  / TIMEOUT "), "{field}");
    assert!(field.ends_with("1 of 6"), "{field}");
    assert_eq!(field.chars().count(), usize::from(WIDTH) - 2);
    assert_eq!(cursor, Some(position(2 + 2 + 7, HEIGHT - 3)));
    assert_eq!(
        row_at(&buffer, HEIGHT - 2),
        "  ↑↓ scroll  ·  enter next match  ·  ctrl+u clear the field  ·  esc close the search"
    );
    // `let timeout` on the removed row: the current occurrence.
    let current = cells(&buffer, 6, "timeout");
    assert!(current
        .iter()
        .all(|cell| cell.bg == theme().accent_soft && cell.modifier.contains(Modifier::BOLD)));
    let other = cells(&buffer, 7, "timeout");
    assert!(other
        .iter()
        .all(|cell| cell.bg == theme().accent_soft && !cell.modifier.contains(Modifier::BOLD)));
    // Around a match the row keeps its tint.
    assert_eq!(cells(&buffer, 6, "let")[0].bg, theme().diff_del);

    app.next_detail_match();
    let (buffer, _) = drawn(&mut app, WIDTH, HEIGHT);
    assert!(row_at(&buffer, HEIGHT - 3).ends_with("2 of 6"));
    for ch in "zz".chars() {
        app.type_detail_search(Edit::Insert(ch));
    }
    let (buffer, _) = drawn(&mut app, WIDTH, HEIGHT);
    assert!(row_at(&buffer, HEIGHT - 3).ends_with("no matches"));
}

/// The reasoning opens here (§9.5): its row with `▾`, and the text.
#[test]
fn a_thought_shows_its_reasoning() {
    let mut app = detail_app();
    app.detail.as_mut().unwrap().step = 6;
    let (buffer, _) = drawn(&mut app, WIDTH, HEIGHT);
    let rows = screen(&buffer);
    assert!(rows[0].starts_with("  ◇ Thought for 3s  ▾ "), "{rows:#?}");
    assert!(rows[0].ends_with("step 7 of 7"), "{rows:#?}");
    assert_eq!(rows[2], "  The connect timeout needs its own setting.");
    assert!(cells(&buffer, 2, "connect")[0]
        .modifier
        .contains(Modifier::BOLD));
}

/// What `y` did shows on the lower rule until the next key: `→` and the
/// words in `muted`, or `✗` and the words in `err`.
#[test]
fn a_copy_says_so_on_the_lower_rule() {
    let mut app = detail_app();
    app.detail.as_mut().unwrap().notice = Some(("Copied 412 characters".to_string(), false));
    let (buffer, _) = drawn(&mut app, WIDTH, HEIGHT);
    assert_eq!(row_at(&buffer, HEIGHT - 3), "  → Copied 412 characters");
    assert_eq!(cells(&buffer, HEIGHT - 3, "Copied")[0].fg, theme().muted);
    app.detail.as_mut().unwrap().notice = Some(("Copy failed: no clipboard".to_string(), true));
    let (buffer, _) = drawn(&mut app, WIDTH, HEIGHT);
    assert_eq!(row_at(&buffer, HEIGHT - 3), "  ✗ Copy failed: no clipboard");
    assert_eq!(cells(&buffer, HEIGHT - 3, "Copy")[0].fg, theme().err);
}

/// On a narrow screen the counter stays and the row gives up its end; the
/// keys keep the way out.
#[test]
fn a_narrow_screen_keeps_the_counter_and_the_way_out() {
    let mut app = detail_app();
    let (buffer, _) = drawn(&mut app, 50, 16);
    let rows = screen(&buffer);
    assert!(rows[0].ends_with("step 3 of 7"), "{rows:#?}");
    assert!(rows[0].starts_with("  ✓ Edit    "), "{rows:#?}");
    assert_eq!(rows[0].chars().count(), 48);
    assert!(
        rows[14].ends_with("esc back to the conversation"),
        "{rows:#?}"
    );
    assert!(rows[15].starts_with("  ● default"), "{rows:#?}");
}

/// The title row is the step's own row (§9.15), so it reads as the step
/// does: the tool's verb and target, never its id.
#[test]
fn the_title_row_names_the_step_in_words() {
    let mut app = status_app();
    for block in [
        step(
            "repo_map",
            serde_json::json!({ "path": "." }),
            serde_json::json!({ "code": "ok", "data": {} }),
            40,
        ),
        step(
            "mcp_call_tool",
            serde_json::json!({ "server": "github", "tool": "list_issues" }),
            serde_json::json!({ "code": "ok", "summary": "2 issues" }),
            30,
        ),
    ] {
        app.push_transcript_cell(block);
    }
    assert!(app.open_detail());
    // The view opens on the last step; `←` goes back to the first.
    for (back, title) in [
        (false, "  ✓ List issues github"),
        (true, "  ✓ Map     workspace"),
    ] {
        if back {
            app.step_detail(false);
        }
        let (buffer, _) = drawn(&mut app, WIDTH, HEIGHT);
        let row = row_at(&buffer, 0);
        assert!(row.starts_with(title), "{row:?}");
        assert!(!row.contains('_'), "{row:?}");
    }
}
