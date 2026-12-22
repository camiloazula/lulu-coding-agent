//! Narrow and short terminals: the main
//! screen, a sheet and a form drawn as the run loop sizes them on 80×24 (the
//! `narrow` mockup), 60×20 and 50×16. Nothing is cut off and the cursor is
//! always on screen; a sheet takes 60% of the screen, or the whole live area
//! of a short one; steps shorten their paths below the full width tier.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Position, Size};

use super::form_sheet_tests::{integrations, model_cfg};
use super::*;
use crate::panels::sheet::RowKind;
use crate::panels::ActivePanel;
use crate::turn::{ToolStatus, TurnBlock};

/// The sizes: the narrow mockup's 80×24, then
/// 60×20 and 50×16 (one per width tier below the full one).
const SIZES: [(u16, u16); 3] = [(80, 24), (60, 20), (50, 16)];

/// The meter of [`status_app`]'s status line at every tier: the ring of its
/// share, and its figure.
const METER: &str = "◑ 42%";

/// The live area as a terminal shows it: its rows (trailing blanks dropped)
/// and where it leaves the cursor.
struct Live {
    rows: Vec<String>,
    cursor: Option<Position>,
}

impl Live {
    /// The row holding `text`, and its index.
    fn find(&self, text: &str) -> (usize, &str) {
        self.rows
            .iter()
            .enumerate()
            .find(|(_, row)| row.contains(text))
            .map_or_else(
                || panic!("no `{text}`: {:#?}", self.rows),
                |(at, row)| (at, row.as_str()),
            )
    }

    /// The row the cursor is on.
    fn cursor_row(&self) -> &str {
        let cursor = self
            .cursor
            .unwrap_or_else(|| panic!("no cursor: {:#?}", self.rows));
        &self.rows[usize::from(cursor.y)]
    }

    /// The status line, the last row inside the input box, the box's
    /// sides blank.
    fn status(&self) -> String {
        let prompt = self
            .rows
            .iter()
            .rposition(|row| row.starts_with("│ ❯"))
            .unwrap_or(0);
        let bottom = self.rows[prompt..]
            .iter()
            .position(|row| row.starts_with('╰'))
            .map_or(self.rows.len(), |at| prompt + at);
        blank_sides(&self.rows[bottom.saturating_sub(1)])
    }

    /// The open list's rows: the ones inside the input box under its rule,
    /// in the status line's place, down to the one above its bottom border.
    /// A terminal too short for the rule has given it up: the list then
    /// follows the input's one row.
    fn sheet(&self) -> &[String] {
        let rule = self.rows.iter().rposition(|row| row.starts_with('├'));
        let top = || {
            self.rows
                .iter()
                .rposition(|row| row.starts_with('╭'))
                .unwrap_or_else(|| panic!("no input box: {:#?}", self.rows))
        };
        let first = rule.map_or_else(|| top() + 2, |rule| rule + 1);
        let bottom = self
            .rows
            .iter()
            .rposition(|row| row.starts_with('╰'))
            .unwrap_or_else(|| panic!("no bottom border: {:#?}", self.rows));
        &self.rows[first..bottom]
    }
}

/// `app`'s live area on a `width`×`height` terminal, sized as the run loop
/// sizes it (`events::viewport::viewport_height`: the app learns the screen's
/// rows, the viewport takes what the chrome wants, at most the screen) and
/// drawn into that viewport.
fn on_terminal(app: &mut crate::app::App, width: u16, height: u16) -> Live {
    let rows = crate::events::viewport::viewport_height(app, Size::new(width, height));
    let area = Rect::new(0, 0, width, rows);
    let mut buffer = Buffer::empty(area);
    let cursor = {
        let mut frame = Frame::for_test(&mut buffer);
        crate::tui::tests::draw(app, &mut frame);
        frame.cursor_position()
    };
    Live {
        rows: (0..rows).map(|y| row_at(&buffer, y)).collect(),
        cursor,
    }
}

/// Nothing is cut off: the live area fits the screen, its last row is the
/// whole box and its status line inside it (the meter ending two cells
/// before the edge), every box that opens closes, every box row reaches its
/// right border, and the cursor, when shown, is on screen.
fn assert_whole(live: &Live, width: u16, height: u16, what: &str) {
    assert_fits(live, width, height, what);
    let rows = &live.rows;
    let status = live.status();
    assert!(
        status.starts_with("  ‖ Manual") && status.ends_with(METER),
        "{what}: {rows:#?}"
    );
    assert_eq!(
        crate::ui_text::display_width(&status),
        usize::from(width) - 2,
        "{what}: {rows:#?}"
    );
}

/// [`assert_whole`] for a list open inside the box, in the status line's
/// place: the box has no status line, its bottom border is the live area's
/// last row, and the list has rows under the rule.
fn assert_whole_list(live: &Live, width: u16, height: u16, what: &str) {
    assert_fits(live, width, height, what);
    let rows = &live.rows;
    assert!(
        !rows.iter().any(|row| row.contains("‖ Manual")),
        "{what}: no status line while a list is open: {rows:#?}"
    );
    assert!(
        rows.last().is_some_and(|row| row.starts_with('╰')),
        "{what}: nothing under the box: {rows:#?}"
    );
    assert!(!live.sheet().is_empty(), "{what}: {rows:#?}");
}

/// What the two share: the live area fits the screen, every box that opens
/// closes, every box row reaches its right border, and the cursor, when
/// shown, is on screen.
fn assert_fits(live: &Live, width: u16, height: u16, what: &str) {
    let rows = &live.rows;
    assert!(rows.len() <= usize::from(height), "{what}: {rows:#?}");
    let count = |corner: char| rows.iter().filter(|row| row.contains(corner)).count();
    assert_eq!(count('╭'), count('╰'), "{what}: {rows:#?}");
    for row in rows {
        let (opens, closes) = match row.trim_start().chars().next() {
            Some('╭') => ('╭', '╮'),
            Some('│') => ('│', '│'),
            Some('├') => ('├', '┤'),
            Some('╰') => ('╰', '╯'),
            _ => continue,
        };
        assert!(row.ends_with(closes), "{what}: `{row}` is cut: {rows:#?}");
        if row.starts_with(opens) {
            assert_eq!(
                crate::ui_text::display_width(row),
                usize::from(width),
                "{what}: `{row}`"
            );
        }
    }
    if let Some(cursor) = live.cursor {
        assert!(cursor.x < width, "{what}: {cursor:?}");
        assert!(usize::from(cursor.y) < rows.len(), "{what}: {cursor:?}");
    }
}

/// The narrow mockup's live area: the run still going for 4s, and the turn
/// 14s in.
fn working() -> crate::app::App {
    let mut app = status_app();
    app.start_stream();
    app.conversation.transcript.active_block = Some(TurnBlock::ToolCall {
        label: crate::registration::label_of(
            "bash",
            &serde_json::json!({ "command": "cargo test -p lulu status" }),
        ),
        call_id: "run".to_string(),
        name: "bash".to_string(),
        args: serde_json::json!({ "command": "cargo test -p lulu status" }),
        status: ToolStatus::Running,
        result: None,
        progress: agent::turn::Progress::default(),
        elapsed_ms: None,
    });
    app.start_active_tool_at(Instant::now().checked_sub(Duration::from_millis(4_200)));
    app.turn.stream_start = Instant::now().checked_sub(Duration::from_secs(14));
    app
}

/// A finished step of `name` on `args` that took `ms`, its result `data`.
fn step(name: &str, args: serde_json::Value, data: serde_json::Value, ms: u64) -> TurnBlock {
    let result = serde_json::json!({ "code": "ok", "summary": "", "data": data });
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

/// The main screen, idle and working, at each size: the input box whole with
/// the cursor after its prompt and the status line in it (a new session's
/// offering `? keys` where it fits), the box's bottom border the last row,
/// the narrow mockup's running step and live line.
#[test]
fn the_main_screen_is_whole_at_each_size() {
    for (width, height) in SIZES {
        let mut app = status_app();
        let live = on_terminal(&mut app, width, height);
        assert_whole(&live, width, height, "idle");
        assert!(live.cursor_row().starts_with("│ ❯"), "{:#?}", live.rows);
        assert_eq!(live.cursor.map(|cursor| cursor.x), Some(4));
        let last = &live.rows[live.rows.len() - 1];
        assert!(
            last.starts_with('╰'),
            "{width}: nothing under the box: {last}"
        );
        assert_eq!(
            live.status().contains("? keys"),
            width >= 80,
            "{width}: {}",
            live.status()
        );

        let mut app = working();
        let live = on_terminal(&mut app, width, height);
        assert_whole(&live, width, height, "working");
        let (at, run) = live.find("⊙ Run");
        assert!(
            run.starts_with("  ⊙ Run     cargo test -p lulu") && run.ends_with("  running 4s"),
            "{width}: {run}"
        );
        assert_eq!(
            crate::ui_text::display_width(run),
            usize::from(width) - 2,
            "the meta ends two cells before the edge"
        );
        assert_eq!(live.rows[at + 1], "", "one blank row between blocks");
        assert_eq!(live.rows[at + 2], "  ⠋ Running  14s · esc stop");
        assert!(live.cursor_row().starts_with("│ ❯"), "{:#?}", live.rows);
        // The live line says `esc stop`; nothing is under the box.
        let last = &live.rows[live.rows.len() - 1];
        assert!(last.starts_with('╰'), "{width}: {last}");
    }
}

/// The narrow mockup's steps: below 100 columns a step's path is its
/// folder and name behind `…/`, at 120 it is whole; the meta stays on the
/// right, two cells before the edge.
#[test]
fn a_narrower_tier_prints_a_steps_path_from_its_folder() {
    for (width, path) in [
        (120, "clients/cli/src/slash/status.rs"),
        (80, "…/slash/status.rs"),
        (60, "…/slash/status.rs"),
        (50, "…/slash/status.rs"),
    ] {
        let mut app = status_app();
        app.start_stream();
        app.conversation.transcript.pending_blocks = vec![
            step(
                "read",
                serde_json::json!({ "path": "clients/cli/src/slash/status.rs" }),
                serde_json::json!({ "lines": 112 }),
                12,
            ),
            step(
                "text_search",
                serde_json::json!({ "pattern": "print_table" }),
                serde_json::json!({ "count": 4, "truncated": false }),
                8,
            ),
            TurnBlock::Text {
                text: "Adding the flag.".to_string(),
            },
        ];
        let printed: Vec<String> = crate::scrollback::wrap_rows(
            crate::scrollback::pending_lines(&mut app, usize::from(width)),
            width,
        )
        .iter()
        .map(|line| line_text(line).trim_end().to_string())
        .collect();
        let row = |start: &str, meta: &str| {
            let gap = usize::from(width)
                - 2
                - crate::ui_text::display_width(start)
                - crate::ui_text::display_width(meta);
            format!("{start}{}{meta}", " ".repeat(gap))
        };
        let read = row(&format!("  ✓ Read    {path}"), "112 lines · 12ms");
        let search = row("  ✓ Search  \"print_table\"", "4 matches · 8ms");
        assert!(printed.contains(&read), "{width}: {printed:#?}");
        assert!(printed.contains(&search), "{width}: {printed:#?}");
    }
}

/// The settings sheet on the Capabilities tab (the registry's every
/// capability), as `/capabilities` opens it.
fn capabilities_app() -> crate::app::App {
    let mut app = status_app();
    let registry = Arc::new(crate::registration::capability_registry(
        capability_memory::register(),
        capability_mcp::register(),
    ));
    app.panel = ActivePanel::settings(CapabilitiesSheet::new(&Config::default(), registry));
    app
}

/// A sheet takes 60% of an 80×24 screen (14 rows, 12 inside the input box)
/// and scrolls its list; on the short 60×20 and 50×16 it takes the whole live
/// area, all but the input box's own rows (its top border, its text and its
/// bottom border: the rule is given up). At each size the tab row shows the
/// active tab, the focused row and the keys are on screen, and the cursor is
/// in the filter.
#[test]
fn a_sheet_takes_its_share_or_the_whole_live_area_of_a_short_terminal() {
    for (width, height, sheet_rows) in [(80, 24, 12), (60, 20, 17), (50, 16, 13)] {
        let mut app = capabilities_app();
        let live = on_terminal(&mut app, width, height);
        assert_whole_list(&live, width, height, "sheet");
        let sheet = live.sheet();
        assert_eq!(
            sheet.len(),
            sheet_rows,
            "{width}×{height}: {:#?}",
            live.rows
        );
        let tabs = sheet
            .iter()
            .find(|row| row.contains("Permissions") || row.contains('…'))
            .unwrap_or_else(|| panic!("{width}: no tab row: {sheet:#?}"));
        assert!(tabs.contains("   Capabilities   "), "{width}: {tabs}");
        assert!(
            sheet.iter().any(|row| row.starts_with("│  › io")),
            "{width}: {sheet:#?}"
        );
        let hints = inside(&sheet[sheet.len() - 1]);
        assert!(
            hints.trim().starts_with("↑↓ move") && hints.trim().ends_with("esc close"),
            "{width}: {hints}"
        );
        assert!(
            live.cursor_row().starts_with("│ filter"),
            "{width}: {:#?}",
            live.rows
        );
        // The list scrolls: the registry has more capabilities than rows.
        assert!(
            !sheet.iter().any(|row| row.contains("tool search")),
            "{width}: {sheet:#?}"
        );
    }
}

/// Short of rows, a sheet gives up its blank rows, then the rule under
/// its filter, before any row of its list: the list keeps five rows
/// at each size while the spacing goes, the blank rows between the list's
/// groups first, the one under the title last, then the rule.
#[test]
fn a_short_terminal_gives_up_the_blank_rows_and_the_rule_first() {
    // (size, blank rows, the rule): the sizes leave the sheet 12, 14 and 10
    // rows (the box's text, borders and no status line take the rest).
    // 80×24 keeps the blank row under the
    // title and the rule; 60×17, taking the whole live area, the blank rows
    // around the tabs and the filter too; 50×13 none of them.
    for (width, height, blanks, rule) in [(80, 24, 1, true), (60, 17, 3, true), (50, 13, 0, false)]
    {
        let mut app = capabilities_app();
        let live = on_terminal(&mut app, width, height);
        assert_whole_list(&live, width, height, "sheet");
        let inner: Vec<String> = live
            .sheet()
            .iter()
            .map(|row| inside(row).trim().to_string())
            .collect();
        let at = |text: &str| {
            inner
                .iter()
                .position(|row| row.starts_with(text))
                .unwrap_or_else(|| panic!("{width}: no `{text}`: {inner:#?}"))
        };
        let size = format!("{width}×{height}: {inner:#?}");
        assert_eq!(
            inner.iter().filter(|row| row.is_empty()).count(),
            blanks,
            "{size}"
        );
        assert_eq!(inner.iter().any(|row| row.starts_with('─')), rule, "{size}");
        // Every row between the filter (and its rule) and the detail line is
        // the list's: five rows, none of them blank.
        let list = &inner[at("filter") + 1 + usize::from(rule)..at("Changes apply")];
        let list: Vec<&String> = list.iter().filter(|row| !row.is_empty()).collect();
        assert_eq!(list.len(), 5, "{size}");
    }
}

/// Too narrow for every tab, the tab row keeps the active one and its
/// neighbours, with `…` where tabs are left out, in its colours.
#[test]
fn a_narrow_tab_row_keeps_the_active_tab() {
    let cfg = Config::default();
    for (page, tab, row) in [
        (
            crate::panels::Page::from(crate::panels::PermissionsSheet::new(
                capability_permission::Mode::Manual,
            )),
            "Permissions",
            "Model   Providers   Permissions   Security   …",
        ),
        (
            crate::panels::Page::from(LogsSheet::new(&cfg)),
            "Logs",
            "…   Capabilities   Integrations   Logs",
        ),
    ] {
        let mut app = status_app();
        app.panel = ActivePanel::settings(page);
        let live = on_terminal(&mut app, 50, 16);
        assert_whole_list(&live, 50, 16, tab);
        let sheet = live.sheet();
        let tabs = sheet
            .iter()
            .map(|line| inside(line))
            .find(|line| line.contains('…'))
            .unwrap_or_else(|| panic!("{tab}: no tab row: {sheet:#?}"));
        assert_eq!(tabs.trim(), row, "{tab}");
    }
}

/// The MCP server's form on each terminal: every row it can focus comes on
/// screen as the list scrolls, and a value being edited holds the cursor
/// just after what was typed, with the field editor's keys (their first and
/// last where both fit) on the hint row.
#[test]
fn a_form_scrolls_with_the_field_and_the_cursor_on_screen() {
    for (width, height) in SIZES {
        let cfg = Arc::new(model_cfg());
        let mut app = status_app();
        app.settings.config = Arc::clone(&cfg);
        app.settings.global_config = Arc::clone(&cfg);
        app.panel = integrations(&cfg, "mcp");
        // MCP servers, then the `github` server's form.
        crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Enter));
        crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Enter));
        let rows: Vec<crate::panels::sheet::Row> = app
            .panel
            .sheet()
            .map(|sheet| sheet.rows().to_vec())
            .unwrap_or_default();
        assert!(rows.len() > 8, "the form: {rows:#?}");
        let mut scrolled = false;
        for row in rows.iter().filter(|row| row.kind != RowKind::Locked) {
            if let Some(sheet) = app.panel.sheet_mut() {
                sheet.set_focus(&row.id);
            }
            let live = on_terminal(&mut app, width, height);
            assert_whole_list(&live, width, height, &row.id);
            let (_, focused) = live.find("│  › ");
            assert!(focused.contains(&row.label), "{width}: {:#?}", live.rows);
            scrolled |= rows
                .iter()
                .any(|other| !live.rows.iter().any(|line| line.contains(&other.label)));
            if !matches!(row.kind, RowKind::Value { .. }) {
                continue;
            }
            crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Enter));
            crate::events::key_events::press_key(
                &mut app,
                KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
            );
            crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Char('7')));
            let live = on_terminal(&mut app, width, height);
            assert_whole_list(&live, width, height, &row.id);
            let line = live.cursor_row();
            assert!(
                line.contains(&row.label),
                "{width}: the cursor is on `{line}`"
            );
            let cursor = live.cursor.unwrap_or_default();
            let typed = if row.secret { '•' } else { '7' };
            assert_eq!(
                line.chars().nth(usize::from(cursor.x) - 1),
                Some(typed),
                "{width}: {} at {cursor:?}: `{line}`",
                row.id
            );
            let sheet = live.sheet();
            let hints = inside(&sheet[sheet.len() - 1]).trim().to_string();
            assert!(
                hints.ends_with("ctrl+u clear the field"),
                "{width}: {hints}"
            );
            if width >= 60 {
                assert!(
                    hints.starts_with("enter save the field"),
                    "{width}: {hints}"
                );
            } else {
                // 46 cells hold no more than the way out and the last key.
                assert_eq!(hints, "esc cancel the edit  ·  ctrl+u clear the field");
            }
            crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Esc));
        }
        assert!(scrolled, "{width}×{height}: the form never scrolled");
    }
}

/// The provider form on each terminal: every row it can focus is on screen
/// with the cursor on it, and a value being edited (the key masked) holds the
/// cursor just after what was typed with the field editor's keys on the hint
/// row.
#[test]
fn the_provider_form_keeps_its_field_and_the_cursor_on_screen() {
    for (width, height) in SIZES {
        let cfg = Arc::new(model_cfg());
        let mut app = status_app();
        app.settings.config = Arc::clone(&cfg);
        app.settings.global_config = Arc::clone(&cfg);
        app.panel = ActivePanel::settings(crate::panels::ProvidersSheet::new(&cfg));
        // The first provider's form.
        crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Enter));
        let rows: Vec<crate::panels::sheet::Row> = app
            .panel
            .sheet()
            .map(|sheet| sheet.rows().to_vec())
            .unwrap_or_default();
        assert!(rows.len() >= 6, "the form: {rows:#?}");
        for row in rows.iter().filter(|row| row.kind != RowKind::Locked) {
            if let Some(sheet) = app.panel.sheet_mut() {
                sheet.set_focus(&row.id);
            }
            let live = on_terminal(&mut app, width, height);
            assert_whole_list(&live, width, height, &row.id);
            let (_, focused) = live.find("│  › ");
            assert!(focused.contains(&row.label), "{width}: {:#?}", live.rows);
            if !matches!(row.kind, RowKind::Value { .. }) {
                continue;
            }
            crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Enter));
            crate::events::key_events::press_key(
                &mut app,
                KeyEvent::new(KeyCode::Char('u'), KeyModifiers::CONTROL),
            );
            crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Char('7')));
            let live = on_terminal(&mut app, width, height);
            assert_whole_list(&live, width, height, &row.id);
            let line = live.cursor_row();
            assert!(
                line.contains(&row.label),
                "{width}: the cursor is on `{line}`"
            );
            let cursor = live.cursor.unwrap_or_default();
            let typed = if row.secret { '•' } else { '7' };
            assert_eq!(
                line.chars().nth(usize::from(cursor.x) - 1),
                Some(typed),
                "{width}: {} at {cursor:?}: `{line}`",
                row.id
            );
            let sheet = live.sheet();
            let hints = inside(&sheet[sheet.len() - 1]).trim().to_string();
            // A secret's last hint is its `ctrl+r` toggle, which stays.
            let last = if row.secret {
                "ctrl+r show"
            } else {
                "ctrl+u clear the field"
            };
            assert!(hints.ends_with(last), "{width}: {hints}");
            crate::events::key_events::press_key(&mut app, KeyEvent::from(KeyCode::Esc));
        }
    }
}

/// On a terminal crowded by a turn (the live line, a queued message, a
/// draft of several lines) an open sheet still shows its filter with the
/// cursor, its focused row and its keys: the rest of the live area gives
/// way. On the short 60×20 and 50×16 it takes the whole live area, all but
/// the input box (one row, scrolled to its caret), as
/// it does on an idle screen.
#[test]
fn a_crowded_short_terminal_keeps_the_sheet_usable() {
    let queued = |app: &mut crate::app::App| {
        app.turn
            .pending_user_msgs
            .push_back(crate::app::PendingMsg {
                text: "and the docs".to_string(),
                images: Vec::new(),
            });
    };
    for (what, queue, draft) in [
        ("a queue and eight lines", true, "1\n2\n3\n4\n5\n6\n7\n8"),
        ("three lines", false, "1\n2\n3"),
        ("an empty draft", false, ""),
    ] {
        for (width, height) in SIZES {
            let mut app = capabilities_app();
            app.start_stream();
            if queue {
                queued(&mut app);
            }
            set_input(&mut app, draft);
            let live = on_terminal(&mut app, width, height);
            let at = format!("{what}, {width}×{height}");
            assert_whole_list(&live, width, height, &at);
            assert!(
                live.cursor_row().starts_with("│ filter"),
                "{at}: {:#?}",
                live.rows
            );
            let sheet = live.sheet();
            assert!(
                sheet.iter().any(|row| row.starts_with("│  › io")),
                "{at}: {sheet:#?}"
            );
            assert!(
                inside(&sheet[sheet.len() - 1])
                    .trim()
                    .ends_with("esc close"),
                "{at}: {sheet:#?}"
            );
            if height < 24 {
                assert_eq!(
                    sheet.len(),
                    usize::from(height) - 3,
                    "{at}: {:#?}",
                    live.rows
                );
                assert!(!live.rows.iter().any(|row| row.contains("Reading")));
                let input = live.rows.len() - 1 - sheet.len() - 2;
                assert!(live.rows[input].starts_with('╭'), "{at}: {:#?}", live.rows);
                let last = draft.lines().last().unwrap_or_default();
                assert!(
                    live.rows[input + 1]
                        .trim_end_matches([' ', '│'])
                        .ends_with(last),
                    "{at}: {:#?}",
                    live.rows
                );
            }
        }
    }
}

/// A folder longer than the 50 columns of this test, whatever the checkout's
/// own path is.
const LONG_WORKSPACE: &str = "/home/someone/projects/a-long-workspace-name/clients/cli";

/// A question on a very short terminal keeps its title and every choice:
/// the blank rows, its keys row and its preview give way first.
#[test]
fn a_question_on_a_short_terminal_keeps_its_title_and_choices() {
    for (width, height) in [(50, 16), (50, 11)] {
        let mut app = working();
        app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test_in(
            1,
            "bash",
            serde_json::json!({ "command": "cargo test --workspace" }),
            std::path::Path::new(LONG_WORKSPACE),
        ));
        let live = on_terminal(&mut app, width, height);
        assert_whole(&live, width, height, "question");
        for text in [
            "⊘ Run a command?",
            "› Allow once",
            "Allow cargo test for this session",
            "Deny, and tell Lulu why",
        ] {
            live.find(text);
        }
        assert!(live.rows.iter().any(|row| row.starts_with("│ ❯ Answer")));
    }
    // At 16 rows it is whole: the preview with its folder shortened from
    // the left, and the keys under the card.
    let mut app = working();
    app.turn.approval_prompt = Some(crate::app::ApprovalPrompt::for_test_in(
        1,
        "bash",
        serde_json::json!({ "command": "cargo test --workspace" }),
        std::path::Path::new(LONG_WORKSPACE),
    ));
    let live = on_terminal(&mut app, 50, 16);
    live.find("$ cargo test --workspace");
    let (_, folder) = live.find("│   in ");
    let shortened = format!("in …{}", std::path::MAIN_SEPARATOR);
    assert!(folder.contains(&shortened), "{folder}");
    live.find("↑↓ move  ·  enter choose  ·  esc deny");
}

/// A sheet asking before it deletes keeps its question on a short
/// terminal: its detail line goes last.
#[test]
fn a_sheet_asking_on_a_short_terminal_keeps_its_question() {
    let session = agent::capabilities_core::SessionMeta {
        id: "3fa2c1".to_string(),
        timestamp: "2026-09-28T14:03:11Z".to_string(),
        model: "openai:gpt".to_string(),
        cwd: "/work".to_string(),
        turns: 3,
        title: Some("Turns end early".to_string()),
        archived: false,
        pinned: None,
    };
    let mut app = status_app();
    let mut sheet = super::super::SessionsSheet::new(vec![session]);
    sheet
        .sheet_mut()
        .apply_key(KeyEvent::new(KeyCode::Char('d'), KeyModifiers::CONTROL));
    app.panel = ActivePanel::Session(sheet);
    let live = on_terminal(&mut app, 50, 10);
    assert_whole_list(&live, 50, 10, "asking");
    live.find("⊘ Delete session 3fa2c1?");
    live.find("enter delete  ·  esc keep");
}
