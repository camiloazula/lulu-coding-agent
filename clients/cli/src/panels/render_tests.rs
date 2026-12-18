//! The panels, the live area and the transcript drawn into a buffer and read
//! back as text: the rows, labels and states a user sees, at the size the
//! panel asks for.

use agent::config::DiffPalette;
use agent::field::FieldEdit;
use agent::Config;
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::Color;

use super::sheet::SheetOwner;
use super::{CapabilitiesSheet, LogsSheet, McpSheet};
use crate::runtime::terminal::Frame;
use crate::theme::{with_theme, Background, Depth, Theme, Token};

/// Every row of `buffer` as trimmed text, empty rows dropped.
fn rows(buffer: &Buffer) -> Vec<String> {
    let area = buffer.area;
    (0..area.height)
        .map(|y| {
            (0..area.width)
                .map(|x| buffer[(x, y)].symbol().to_string())
                .collect::<String>()
                .trim_end()
                .to_string()
        })
        .filter(|row| !row.is_empty())
        .collect()
}

/// A sheet row without the box's side borders: what lies between the `│`s.
fn inside(row: &str) -> String {
    let row = row.strip_prefix('│').unwrap_or(row);
    row.strip_suffix('│').unwrap_or(row).to_string()
}

/// Settings › Logs on its telemetry rows, as `/telemetry` opens it.
fn telemetry_sheet(cfg: &Config) -> LogsSheet {
    let mut logs = LogsSheet::new(cfg);
    logs.sheet_mut()
        .set_focus(agent::settings_fields::logs::TELEMETRY_ENABLED.id);
    logs
}

/// The terminal's screen (`size`) after the run loop's tail: the rows
/// `printed` into scrollback, oldest first, with the live area (`live`, and
/// the cursor it leaves) right under them. The live area floats under the
/// last printed row until the rows fill the screen; then it sits at the
/// bottom and the oldest rows scroll off the top, as a terminal's own
/// scrollback does. The golden screens and `just screenshots` both draw this.
pub(crate) fn compose(
    printed: &[ratatui::text::Line<'static>],
    live: &Buffer,
    cursor: Option<ratatui::layout::Position>,
    size: ratatui::layout::Size,
) -> (Buffer, Option<ratatui::layout::Position>) {
    let rows = live.area.height.min(size.height);
    let room = size.height - rows;
    let top = u16::try_from(printed.len()).unwrap_or(u16::MAX).min(room);
    let first = printed.len() - usize::from(top);
    let mut screen = Buffer::empty(Rect::new(0, 0, size.width, size.height));
    for (y, row) in (0..).zip(&printed[first..]) {
        screen.set_line(0, y, row, size.width);
    }
    for y in 0..rows {
        for x in 0..size.width.min(live.area.width) {
            screen[(x, top + y)] = live[(x, y)].clone();
        }
    }
    let cursor = cursor.map(|at| ratatui::layout::Position::new(at.x, at.y + top));
    (screen, cursor)
}

fn draw(render: impl FnOnce(&mut Frame, Rect)) -> Vec<String> {
    draw_sized(100, 30, render)
}

fn draw_sized(width: u16, height: u16, render: impl FnOnce(&mut Frame, Rect)) -> Vec<String> {
    let area = Rect::new(0, 0, width, height);
    let mut buffer = Buffer::empty(area);
    let mut frame = Frame::for_test(&mut buffer);
    render(&mut frame, area);
    rows(&buffer)
}

/// Every colour `buffer` paints, foreground and background, `Reset` left out.
fn painted(buffer: &Buffer) -> Vec<Color> {
    let mut colours: Vec<Color> = buffer
        .content()
        .iter()
        .flat_map(|cell| [cell.fg, cell.bg])
        .filter(|colour| *colour != Color::Reset)
        .collect();
    colours.sort_by_key(|colour| format!("{colour:?}"));
    colours.dedup();
    colours
}

/// One screen drawn into a frame.
type Screen<'a> = Box<dyn Fn(&mut Frame, Rect) + 'a>;

/// What the themed screens are drawn from.
struct ScreenSet {
    cfg: Config,
    app: crate::app::App,
    typing: std::cell::RefCell<crate::app::App>,
    registry: std::sync::Arc<agent::capabilities_core::Registry>,
    session: agent::capabilities_core::SessionMeta,
    report: agent::StatusReport,
    breakdown: agent::ContextBreakdown,
    /// The folder the approval's edit is in, kept while the screens draw.
    _workspace: tempfile::TempDir,
    approving: std::cell::RefCell<crate::app::App>,
    confirming: std::cell::RefCell<crate::app::App>,
    slash: std::cell::RefCell<crate::app::App>,
    everything: crate::app::App,
    picking: std::cell::RefCell<crate::app::App>,
    detail: std::cell::RefCell<crate::app::App>,
    searching: std::cell::RefCell<crate::app::App>,
}

impl ScreenSet {
    fn new() -> Self {
        let cfg = Config::default();
        let mut app = crate::app::App::new(
            Some("openai:gpt".parse().unwrap()),
            std::sync::Arc::new(crate::app::manual_test_config()),
            std::sync::Arc::new(crate::app::manual_test_config()),
            None,
            Vec::new(),
        );
        app.turn.context_window_tokens = 100;
        app.turn.context_used_tokens = 100;
        // The live area with a command and a path typed into the input box.
        let typing = std::cell::RefCell::new(live_app());
        set_input(&mut typing.borrow_mut(), "/model x @src/main.rs");
        let registry = std::sync::Arc::new(crate::registration::capability_registry(
            capability_memory::register(),
            capability_mcp::register(),
        ));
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
        let report = agent::StatusReport {
            workspace: vec![agent::StatusRow::new("git", "main")],
            model: Vec::new(),
            limits: Vec::new(),
            openai: Vec::new(),
            capabilities: Vec::new(),
            checks: Vec::new(),
            warnings: vec!["No API key.".to_string()],
        };
        let breakdown = agent::ContextBreakdown {
            window_tokens: 100_000,
            used_tokens: 50_000,
            segments: Vec::new(),
            plan: agent::capabilities_core::budget::WindowPlan::new(100_000),
            detail: agent::ContextDetail::default(),
        };
        // The question card: an edit's approval with its diff, and a
        // confirmation.
        let workspace = tempfile::TempDir::new().unwrap();
        std::fs::write(workspace.path().join("a.rs"), "fn a() {\n    1\n}\n").unwrap();
        let approving = std::cell::RefCell::new(live_app());
        approving.borrow_mut().turn.approval_prompt = Some(crate::app::ApprovalPrompt::new(
            1,
            "edit".to_string(),
            serde_json::json!({ "path": "a.rs", "old_str": "    1\n", "new_str": "    2\n" }),
            Some("edit".to_string()),
            workspace.path(),
        ));
        let confirming = std::cell::RefCell::new(live_app());
        confirming.borrow_mut().confirmation = Some(crate::app::Confirmation {
            question: "Delete session 3fa2c1".to_string(),
            detail: "Turns end early".to_string(),
            action: crate::app::question::Confirmed::DeleteSession("3fa2c1".to_string()),
        });
        // The `/` palette over `/mo`, the `ctrl+k` palette, and the file picker.
        let slash = std::cell::RefCell::new(live_app());
        set_input(&mut slash.borrow_mut(), "/mo");
        let mut everything = live_app();
        everything.open_palette(std::slice::from_ref(&session));
        let picking = std::cell::RefCell::new(live_app());
        {
            let mut picking = picking.borrow_mut();
            set_input(&mut picking, "@src/");
            picking.composer.picker = agent::file_picker::Picker::listing(
                "src/",
                [("src/tui", true), ("src/main.rs", false)]
                    .into_iter()
                    .map(|(path, is_dir)| agent::file_picker::FileEntry {
                        rel_path: path.to_string(),
                        name: path.trim_start_matches("src/").to_string(),
                        is_dir,
                        len: 0,
                    })
                    .collect(),
            );
        }
        // The detail view on the mockup's edit, and searching it.
        let detail = std::cell::RefCell::new(detail_tests::detail_app());
        let searching = std::cell::RefCell::new(detail_tests::detail_app());
        {
            let mut searching = searching.borrow_mut();
            searching.open_detail_search();
            for ch in "timeout".chars() {
                searching.type_detail_search(FieldEdit::Insert(ch));
            }
        }
        Self {
            cfg,
            app,
            typing,
            registry,
            session,
            report,
            breakdown,
            _workspace: workspace,
            approving,
            confirming,
            slash,
            everything,
            picking,
            detail,
            searching,
        }
    }

    /// The detail view and its search, the two palettes, the file picker and the welcome.
    fn overlays(&self) -> Vec<Screen<'_>> {
        vec![
            Box::new(|frame, _| {
                crate::tui::tests::draw_detail(&mut self.detail.borrow_mut(), frame);
            }),
            Box::new(|frame, _| {
                crate::tui::tests::draw_detail(&mut self.searching.borrow_mut(), frame);
            }),
            Box::new(|frame, _| crate::tui::tests::draw(&mut self.slash.borrow_mut(), frame)),
            Box::new(|frame, area| self.everything.panel.render(frame, area, true)),
            Box::new(|frame, _| crate::tui::tests::draw(&mut self.picking.borrow_mut(), frame)),
            Box::new(|frame, area| {
                let lines =
                    crate::runtime::welcome::Welcome::sample().lines(usize::from(area.width));
                frame.render_widget(ratatui::widgets::Paragraph::new(lines), area);
            }),
        ]
    }

    /// The list sheets, and a sub-screen editing a value.
    fn list_sheets(&self) -> Vec<Screen<'_>> {
        vec![
            Box::new(|frame, area| telemetry_sheet(&self.cfg).sheet().render(frame, area, true)),
            Box::new(|frame, area| LogsSheet::new(&self.cfg).sheet().render(frame, area, true)),
            Box::new(|frame, area| {
                CapabilitiesSheet::new(&self.cfg, std::sync::Arc::default())
                    .sheet()
                    .render(frame, area, true);
            }),
            // The list sheets, and a sub-screen editing a value.
            Box::new(|frame, area| {
                let mut sheet = CapabilitiesSheet::opened(
                    &self.cfg,
                    std::sync::Arc::clone(&self.registry),
                    "io-local",
                );
                sheet.sheet_mut().set_focus("set:io-local/sandbox");
                sheet
                    .sheet_mut()
                    .apply_key(crossterm::event::KeyEvent::from(
                        crossterm::event::KeyCode::Enter,
                    ));
                sheet.sheet().render(frame, area, true);
            }),
            Box::new(|frame, area| {
                let mut sheet = super::SessionsSheet::new(vec![self.session.clone()]);
                sheet.sheet_mut().apply_key(crossterm::event::KeyEvent::new(
                    crossterm::event::KeyCode::Char('d'),
                    crossterm::event::KeyModifiers::CONTROL,
                ));
                sheet.sheet().render(frame, area, true);
            }),
            Box::new(|frame, area| {
                super::StatusSheet::new(self.report.clone())
                    .sheet()
                    .render(frame, area, true);
            }),
            Box::new(|frame, area| {
                super::ContextSheet::new("openai:gpt".to_string(), &self.breakdown)
                    .sheet()
                    .render(frame, area, true);
            }),
            Box::new(|frame, area| {
                super::KeysSheet::new(&[]).sheet().render(frame, area, true);
            }),
            Box::new(|frame, area| {
                let workspace = std::env::temp_dir();
                super::SkillsSheet::new(
                    &self.cfg,
                    agent::config::DEFAULT_PROFILE,
                    std::sync::Arc::from(vec![workspace]),
                )
                .sheet()
                .render(frame, area, true);
            }),
            Box::new(|frame, area| {
                McpSheet::new(capability_mcp::McpCapability::shared(), &self.cfg)
                    .sheet()
                    .render(frame, area, true);
            }),
        ]
    }

    /// The form sheets.
    fn form_sheets(&self) -> Vec<Screen<'_>> {
        vec![
            // The form sheets: an MCP server's form editing a field, the model
            // list (a failed provider's list in `err`) and its provider details.
            Box::new(|frame, area| {
                let mut mcp = form_sheet_tests::mcp_with_server();
                mcp.sheet_mut().set_focus("startup");
                mcp.sheet_mut().apply_key(crossterm::event::KeyEvent::from(
                    crossterm::event::KeyCode::Enter,
                ));
                mcp.sheet().render(frame, area, true);
            }),
            Box::new(|frame, area| {
                form_sheet_tests::model_sheet()
                    .sheet()
                    .render(frame, area, true);
            }),
            Box::new(|frame, area| {
                let mut model = form_sheet_tests::model_sheet();
                model.fail(
                    &agent::ProviderName::openai(),
                    "No API key: ctrl+e to add one.",
                    &form_sheet_tests::model_cfg(),
                );
                model.sheet().render(frame, area, true);
            }),
        ]
    }

    /// The status bar, and the live area typing, approving and confirming.
    fn live(&self) -> Vec<Screen<'_>> {
        vec![
            Box::new(|frame, area| {
                let row = Rect::new(area.x, area.y, area.width, 1);
                crate::tui::status_row::render_status_bar(&self.app, frame, row);
            }),
            Box::new(|frame, _| crate::tui::tests::draw(&mut self.typing.borrow_mut(), frame)),
            Box::new(|frame, _| crate::tui::tests::draw(&mut self.approving.borrow_mut(), frame)),
            Box::new(|frame, _| crate::tui::tests::draw(&mut self.confirming.borrow_mut(), frame)),
        ]
    }
}

/// The panels, the status bar and the live area, drawn with `theme`.
fn draw_screens(theme: Theme) -> Vec<Buffer> {
    let set = ScreenSet::new();
    let area = Rect::new(0, 0, 120, 30);
    let screens: Vec<Screen<'_>> = [
        set.overlays(),
        set.list_sheets(),
        set.form_sheets(),
        set.live(),
    ]
    .into_iter()
    .flatten()
    .collect();
    with_theme(theme, || {
        screens
            .iter()
            .map(|screen| {
                let mut buffer = Buffer::empty(area);
                screen(&mut Frame::for_test(&mut buffer), area);
                buffer
            })
            .collect()
    })
}

// ── hint rows, drawn from the keymap (design spec §6, §9.2) ──

fn live_app() -> crate::app::App {
    crate::app::App::new(
        Some("openai:gpt".parse().unwrap()),
        std::sync::Arc::new(crate::app::manual_test_config()),
        std::sync::Arc::new(crate::app::manual_test_config()),
        None,
        Vec::new(),
    )
}

/// The live area of `app` at `width`, sized as the run loop sizes it.
fn draw_live_area(app: &mut crate::app::App, width: u16) -> Vec<String> {
    rows(&live_area_buffer(app, width))
}

/// The live area's buffer, `width` wide and as tall as the run loop sizes it.
fn live_area_buffer(app: &mut crate::app::App, width: u16) -> Buffer {
    live_area(app, width).0
}

/// The live area's buffer and where it leaves the terminal's cursor (`None`:
/// hidden).
fn live_area(app: &mut crate::app::App, width: u16) -> (Buffer, Option<ratatui::layout::Position>) {
    let height = live_area_height(app, width);
    let mut buffer = Buffer::empty(Rect::new(0, 0, width, height));
    let cursor = {
        let mut frame = Frame::for_test(&mut buffer);
        crate::tui::tests::draw(app, &mut frame);
        frame.cursor_position()
    };
    (buffer, cursor)
}

/// The rows the run loop sizes the live area of `app` to at `width`.
fn live_area_height(app: &mut crate::app::App, width: u16) -> u16 {
    crate::events::viewport::desired_chrome_height(app, width)
}

fn line_text(line: &ratatui::text::Line<'_>) -> String {
    line.spans
        .iter()
        .map(|span| span.content.as_ref())
        .collect()
}

// ── the status line and the live line (design spec §9.3, §7) ──

/// `cfg` with a key for the `openai` provider unless it sends to an address
/// of its own, so the model's provider works whatever the machine's
/// environment holds and the status row marks none (§9.3).
pub(crate) fn with_openai_key(mut cfg: Config) -> Config {
    let openai = agent::ProviderName::openai();
    if cfg.provider_base_url(&openai).is_none() {
        cfg.set_resolved_key(&openai, Some("sk-test".to_string().into()));
    }
    cfg
}

/// A session on a named model with 42% of its context used.
fn status_app() -> crate::app::App {
    let cfg = with_openai_key(crate::app::manual_test_config());
    let mut app = crate::app::App::new(
        Some("openai:nemotron-3.5-lightning".parse().unwrap()),
        std::sync::Arc::new(cfg.clone()),
        std::sync::Arc::new(cfg),
        None,
        Vec::new(),
    );
    app.turn.context_window_tokens = 100_000;
    app.turn.context_used_tokens = 42_000;
    app
}

/// Row `y` of `buffer` as text, trailing blanks dropped.
fn row_at(buffer: &Buffer, y: u16) -> String {
    (0..buffer.area.width)
        .map(|x| buffer[(x, y)].symbol().to_string())
        .collect::<String>()
        .trim_end()
        .to_string()
}

/// The row of the status line: the last one inside the input box (§9.3),
/// above its bottom border, which is the first one under the input's prompt.
/// A sheet, the palette or the file picker takes the status line's place in
/// the box, so with one open this is the last row of its list; a short
/// terminal gives up the rule.
fn status_y(buffer: &Buffer) -> u16 {
    let prompt = (0..buffer.area.height)
        .rev()
        .find(|y| row_at(buffer, *y).starts_with("│ ❯"))
        .unwrap_or(0);
    (prompt..buffer.area.height)
        .find(|y| row_at(buffer, *y).starts_with('╰'))
        .map_or(buffer.area.height - 1, |bottom| bottom.saturating_sub(1))
}

/// The status line as text, the box's sides blank: the facts start in
/// column 2 and the meter ends two columns before the edge, as on screen.
fn status_row(buffer: &Buffer) -> String {
    blank_sides(&row_at(buffer, status_y(buffer)))
}

/// A box row with its two side borders blanked and its end trimmed.
fn blank_sides(row: &str) -> String {
    let row = row
        .strip_prefix('│')
        .map_or(row.to_string(), |rest| format!(" {rest}"));
    row.strip_suffix('│')
        .map_or(row.clone(), |rest| format!("{rest} "))
        .trim_end()
        .to_string()
}

// ── the input box (design spec §9.1) ──

/// Put `text` in the input with the caret at its end, as typing it would.
fn set_input(app: &mut crate::app::App, text: &str) {
    app.composer.input_buf = text.to_string();
    app.composer.cursor_pos = text.chars().count();
}

/// The row of the input box's top border, and the box's rows: the border,
/// the text rows, and the bottom border. The rule and the status line
/// between the text and the bottom border are left out (`status_row`).
fn input_box(buffer: &Buffer) -> (u16, Vec<String>) {
    let height = buffer.area.height;
    let top = (0..height)
        .find(|y| row_at(buffer, *y).starts_with('╭'))
        .unwrap_or_else(|| panic!("no input box: {:#?}", rows(buffer)));
    let bottom = (top..height)
        .find(|y| row_at(buffer, *y).starts_with('╰'))
        .unwrap_or_else(|| panic!("no bottom border: {:#?}", rows(buffer)));
    let text_end = (top..bottom)
        .find(|y| row_at(buffer, *y).starts_with('├'))
        .unwrap_or(bottom);
    let mut box_rows: Vec<String> = (top..text_end).map(|y| row_at(buffer, y)).collect();
    box_rows.push(row_at(buffer, bottom));
    (top, box_rows)
}

fn border(width: u16, left: char, right: char) -> String {
    format!("{left}{}{right}", "─".repeat(usize::from(width) - 2))
}

fn style_at(buffer: &Buffer, x: u16, y: u16) -> ratatui::style::Style {
    buffer[(x, y)].style()
}

/// A cell's foreground and whether it is bold.
fn look(buffer: &Buffer, x: u16, y: u16) -> (Option<Color>, bool) {
    let style = style_at(buffer, x, y);
    (
        style.fg,
        style.add_modifier.contains(ratatui::style::Modifier::BOLD),
    )
}

fn position(x: u16, y: u16) -> ratatui::layout::Position {
    ratatui::layout::Position::new(x, y)
}

mod sheet_tests;

mod list_sheet_tests;

mod form_sheet_tests;

mod settings_tests;

mod palette_tests;

mod question_tests;

mod transcript_tests;

mod detail_tests;

mod redraw_tests;

mod narrow_tests;

mod screens_tests;

mod focus_tests;

mod welcome_tests;

mod panels_tests;

mod status_tests;

mod input_tests;
