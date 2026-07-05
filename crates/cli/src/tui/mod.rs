//! Top-level inline-viewport composition: layout chunks, panel takeover,
//! active region, working bar, input borders + line, file picker overlay,
//! status bar.

use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Clear, Paragraph},
};

use crate::app::App;
use crate::file_picker;
use crate::theme::{DIM_COLOR, PRIMARY};

pub(crate) mod active;
pub(crate) mod file_picker_overlay;
pub(crate) mod input;
pub(crate) mod palette;
pub(crate) mod status;

use active::render_active;
use file_picker_overlay::render_file_picker;
use input::build_input_lines;
use palette::{palette_height, render_palette};
use status::render_status_bar;

/// Max rows the multi-line input may grow to. Dynamic viewport (via our
/// custom `runtime::terminal::Terminal::set_viewport_area`) means the chrome
/// can grow to accommodate this; we cap at 8 to keep the input bounded.
const INPUT_MAX_ROWS: u16 = 8;

/// Max queued-message rows shown above the input. Overflow collapses
/// into a single "+N more" row so a runaway queue can't push the
/// conversation off-screen.
const QUEUE_MAX_VISIBLE: usize = 5;

/// The ordered chrome sections of a frame, top to bottom. This is the single
/// source of truth for the layout: `ChromeLayout` records one `(Section,
/// height)` entry per *present* (non-zero) section in this exact order, and
/// `total`, the `Constraint::Length` vec, and the area back-mapping are all
/// derived from that one list — no parallel encodings to keep in sync.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Section {
    /// Separator row above the active region (in-flight block kind differs
    /// from the last scrollback row's kind). 1 row when present.
    ActiveSep,
    /// The live conversation / partial-text tail. Present only while a block
    /// is in flight; absorbs the slack so it grows/shrinks as the surrounding
    /// chrome does.
    Active,
    /// Streaming "Working" spinner bar (blank · spinner · blank).
    Working,
    /// Interactive approval prompt (blank · question · hint · blank).
    Approval,
    /// Queued user messages parked while a turn is in flight.
    Queue,
    /// Dim rule above the input (its top border).
    SepTop,
    /// The (multi-line) input line.
    Input,
    /// Dim rule below the input (its bottom border).
    SepBot,
    /// Slash-command palette dropdown.
    Palette,
    /// Overlay panel dropdown.
    Panel,
    /// File-picker dropdown.
    FilePicker,
    /// Status bar (only when no dropdown owns the footer).
    Status,
}

/// Computed chrome layout for one frame. `events::resize_viewport` calls this
/// to size the inline viewport before each draw (via `total`); `tui::render`
/// reads the same `sections` list to lay out chunks inside that viewport.
/// Keeping both off one list is what makes the dynamic chrome work without
/// flicker.
pub(crate) struct ChromeLayout {
    /// The present sections in top-to-bottom order, each with its row height.
    /// [`Section::Active`] carries a height of 1 here while a block is in
    /// flight (its minimum row, which expands to absorb the leftover viewport
    /// height at render time); with no in-flight block it is absent entirely.
    sections: Vec<(Section, u16)>,
    /// Desired viewport height = the sum of every section's recorded height.
    pub total: u16,
}

impl ChromeLayout {
    /// The recorded (minimum) height of a section, or 0 when it is absent
    /// this frame.
    fn height_of(&self, section: Section) -> u16 {
        self.sections
            .iter()
            .find(|(s, _)| *s == section)
            .map_or(0, |(_, h)| *h)
    }
}

/// How many rows the queued-message stack should take. Returns 0 when
/// the queue is empty. Capped at `QUEUE_MAX_VISIBLE + 1` (the extra
/// row is the "+N more" overflow line).
fn queue_height(app: &App) -> u16 {
    let n = app.pending_user_msgs.len();
    if n == 0 {
        0
    } else if n <= QUEUE_MAX_VISIBLE {
        n as u16
    } else {
        QUEUE_MAX_VISIBLE as u16 + 1
    }
}

/// `input_rows` is the number of *visual* (soft-wrapped + hard-newline) rows the
/// composer occupies at the current width — computed by the caller via
/// [`input::visual_row_count`] (or [`input::build_input_lines`]) so height,
/// rendered rows, and cursor placement all derive from one wrap. Capped at
/// [`INPUT_MAX_ROWS`]; beyond that the input area scrolls to keep the caret
/// visible rather than growing without bound.
pub(crate) fn compute_chrome(app: &App, input_rows: u16) -> ChromeLayout {
    let input_h = input_rows.clamp(1, INPUT_MAX_ROWS);
    let fp_h: u16 = if app.fp_entries.is_empty() {
        0
    } else {
        (app.fp_entries.len().min(file_picker::PICKER_PAGE) as u16) + 1
    };
    // Reserve one row above the active region as a section separator when
    // the in-flight block's kind differs from the last thing pushed to
    // scrollback — same role as `section_separator` in
    // `scrollback::flush_pending`, just applied at the chrome edge. Without
    // it, the active region butts directly against the last scrollback row
    // with no margin (e.g. thinking text → tool call).
    //
    // But skip it when scrollback already ends in a blank line: a `UserBar`
    // always emits a trailing blank (`block_needs_trailing_blank`), so a
    // separator here too would double-space the gap above the active region.
    // This mirrors `push_with_dedup`'s "collapse consecutive blanks" rule at
    // the scrollback↔chrome seam.
    let active_sep: u16 = u16::from(
        !app.last_pushed_was_blank
            && app
                .active_block
                .as_ref()
                .zip(app.last_pushed_kind)
                .is_some_and(|(a, k)| a.kind() != k),
    );
    // Working bar when streaming: blank, "Working" spinner row, then blank. The
    // blanks visually separate the live progress indicator from the
    // conversation above and the input chrome below.
    let working_h: u16 = if app.is_streaming { 3 } else { 0 };
    // Interactive approval prompt. 4 rows: blank, "Allow <tool>(…)?"
    // label, the key-hint row, blank. Sits just above the input chrome
    // while a tool call is paused awaiting the user's y/n.
    let approval_h: u16 = if app.approval_prompt.is_some() { 4 } else { 0 };
    // Queued user messages (parked while a turn is in flight). One row
    // per message, capped at `QUEUE_MAX_VISIBLE` + 1 overflow row.
    let queue_h = queue_height(app);
    let palette_h = palette_height(app);
    let panel_h = app.panel.height();
    // Status bar takes over the bottom row WHEN no dropdown is open. When
    // a palette / panel / file-picker is showing, the dropdown occupies
    // the footer slot the status bar would otherwise own — matches
    // Claude/Codex's "dropdown replaces the status bar at the bottom"
    // behavior. When the dropdown closes the status bar comes back.
    let dropdown_open = palette_h > 0 || panel_h > 0 || fp_h > 0;
    let status_h: u16 = u16::from(!dropdown_open);

    // The ordered section list — the single source of truth. Listed in
    // top-to-bottom order; zero-height sections are skipped so the list
    // holds exactly the rows present this frame. `Active` reserves its
    // minimum row (and absorbs the slack at render time) only while a block
    // is in flight; with no in-flight block it contributes 0 rows so the
    // chrome doesn't stack an empty live-region row above the working/input
    // chrome (visible dead space between submit and the first response
    // token, when there is nothing to render). The two input separators are
    // always-present 1-row rules.
    //
    //   active + active_sep + working + approval + queue + sep + input + sep
    //   + palette + panel + filepicker + status?
    let candidates = [
        (Section::ActiveSep, active_sep),
        (Section::Active, u16::from(app.active_block.is_some())),
        (Section::Working, working_h),
        (Section::Approval, approval_h),
        (Section::Queue, queue_h),
        (Section::SepTop, 1),
        (Section::Input, input_h),
        (Section::SepBot, 1),
        (Section::Palette, palette_h),
        (Section::Panel, panel_h),
        (Section::FilePicker, fp_h),
        (Section::Status, status_h),
    ];
    let sections: Vec<(Section, u16)> = candidates.into_iter().filter(|(_, h)| *h > 0).collect();
    let total = sections.iter().map(|(_, h)| *h).sum();
    ChromeLayout { sections, total }
}

pub(crate) fn render(app: &mut App, frame: &mut crate::runtime::terminal::Frame) {
    let area = frame.area();
    let width = area.width as usize;

    // Wipe the entire viewport every frame. Without this, layout changes —
    // e.g. the working bar appearing/disappearing as streaming toggles, or a
    // panel opening/closing — leave stale glyphs in cells that the new
    // layout's widgets don't touch. (Ratatui's diff-based rendering only
    // overwrites cells that the new frame writes to.)
    frame.render_widget(Clear, area);

    // Wrap the composer up front — the input spans the full width, so this only
    // needs `area.width`. Its visual row count drives the reserved input height
    // below, so height, rendered rows, and caret placement share one wrap.
    let (input_lines, (cur_x, cur_row)) = build_input_lines(app, area.width);

    let layout = compute_chrome(app, input_lines.len() as u16);

    // Chrome layout: active region above; dim rule above the input (its
    // top border); the input row; dim rule immediately below the input
    // (its bottom border — always pinned to the input); then either a
    // dropdown (palette/panel/file picker) when open, or the status bar
    // when idle. When a dropdown opens, the chrome grows DOWNWARD: input
    // and both its borders stay put, the dropdown extends below.
    //
    // Both the constraint vec and the back-mapping are derived from the one
    // ordered `layout.sections` list, so a section can never be reserved a
    // row in the layout but missed when fetching its area (or vice-versa).
    // `Active` absorbs the leftover viewport height; every other section
    // takes its recorded length.
    let active_min = layout.height_of(Section::Active); // 1 row
    let chrome = layout.total.saturating_sub(active_min);
    let content_height = area.height.saturating_sub(chrome);

    let constraints: Vec<Constraint> = layout
        .sections
        .iter()
        .map(|(section, h)| {
            Constraint::Length(if *section == Section::Active {
                content_height
            } else {
                *h
            })
        })
        .collect();

    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints(constraints)
        .split(area);

    // Back-map: chunk `i` belongs to `layout.sections[i].0`, so a lookup by
    // section finds its rect (or `None` when absent this frame).
    let area_of = |section: Section| -> Option<Rect> {
        layout
            .sections
            .iter()
            .position(|(s, _)| *s == section)
            .map(|i| chunks[i])
    };

    // The two input separators and Input are added unconditionally in
    // `compute_chrome`, so `area_of` is `Some` for them. `Active` is present
    // only while a block is in flight; with no active block it is absent and
    // `area_of` returns `None`, so `unwrap_or_default` yields a zero rect —
    // `render_active` then draws nothing, which is exactly right (there is no
    // in-flight block to show). The separator above the active region
    // (`Section::ActiveSep`) needs no rendering — the `Clear` at the start of
    // `render` leaves it as default cells, which is exactly the blank we want.
    let active_area = area_of(Section::Active).unwrap_or_default();
    let working_area = area_of(Section::Working);
    let approval_area = area_of(Section::Approval);
    let queue_area = area_of(Section::Queue);
    let sep_top_area = area_of(Section::SepTop).unwrap_or_default();
    let input_area = area_of(Section::Input).unwrap_or_default();
    let sep_bot_area = area_of(Section::SepBot).unwrap_or_default();
    let palette_area = area_of(Section::Palette);
    let panel_area = area_of(Section::Panel);
    let fp_area = area_of(Section::FilePicker);
    let status_area = area_of(Section::Status);

    // ── active content (conversation stays visible even when a panel is open) ──
    render_active(app, frame, active_area, width);

    // ── Working bar (above the input's top border) ────────────────────────────
    // Allocated 3 rows: a blank row, the spinner+label row, a blank row.
    // Renders the bar into the middle row only.
    if let Some(a) = working_area {
        let elapsed = app
            .stream_start
            .map(|s| {
                let secs = s.elapsed().as_secs();
                if secs < 60 {
                    format!("{secs}s")
                } else {
                    format!("{}m{}s", secs / 60, secs % 60)
                }
            })
            .unwrap_or_default();
        let bar_row = Rect::new(a.x, a.y + 1, a.width, 1);
        let in_tok = app.stream_in_tokens;
        let out_tok = app.stream_out_tokens;
        // Build the parenthetical: elapsed · tokens · esc to interrupt. Token
        // count only when the provider has reported usage so far.
        let mut parts: Vec<String> = vec![elapsed];
        if in_tok > 0 || out_tok > 0 {
            parts.push(format!("↑{in_tok} ↓{out_tok} tokens"));
        }
        parts.push("esc to interrupt".to_string());
        let parenthetical = format!(" ({})", parts.join(" · "));
        // The animated braille spinner (the "cool" working icon) then the
        // permanent "Working" label. LULU is one agent, so there is no per-role
        // gerund — the label is always "Working".
        let label = "Working";
        let frames = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];
        let phase = (app.app_start.elapsed().as_millis() / 80) as usize;
        let spinner = frames[phase % frames.len()];
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                // Align with the input cursor at column 2 (after "❯ ").
                Span::raw("  "),
                Span::styled(
                    format!("{spinner} {label}"),
                    Style::default().fg(PRIMARY).add_modifier(Modifier::BOLD),
                ),
                Span::styled(parenthetical, Style::default().fg(DIM_COLOR)),
            ])),
            bar_row,
        );
    }

    // ── interactive approval prompt (above the input chrome) ──────────────────
    // 4 rows: blank, "Allow <tool>(<args>)?" label, key-hint row, blank.
    // Rendered only while a tool call is paused awaiting the user's answer.
    if let Some(a) = approval_area {
        if let Some(prompt) = &app.approval_prompt {
            let label_row = Rect::new(a.x, a.y + 1, a.width, 1);
            let hint_row = Rect::new(a.x, a.y + 2, a.width, 1);
            let question = if prompt.args_summary.is_empty() {
                format!("Allow {}?", prompt.tool_name)
            } else {
                format!("Allow {}({})?", prompt.tool_name, prompt.args_summary)
            };
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::raw("  "),
                    Span::styled(
                        question,
                        Style::default().fg(PRIMARY).add_modifier(Modifier::BOLD),
                    ),
                ])),
                label_row,
            );
            frame.render_widget(
                Paragraph::new(Line::from(vec![
                    Span::raw("  "),
                    Span::styled("y allow  n deny  esc deny", Style::default().fg(DIM_COLOR)),
                ])),
                hint_row,
            );
        }
    }

    // ── queued user messages (dim stack above the input) ─────────────────────
    // Each row mirrors a parked `pending_user_msgs` entry. They drain
    // FIFO when the engine goes idle. Rows are dim + prefixed with
    // "↳ queued: " to read as preview, not history.
    if let Some(a) = queue_area {
        render_queue_stack(app, frame, a);
    }

    // ── dim rules: top border above input + bottom border above status ──────
    let sep_style = Style::default().fg(DIM_COLOR);
    let rule = Line::from(Span::styled("─".repeat(width), sep_style));
    frame.render_widget(Paragraph::new(rule.clone()), sep_top_area);
    frame.render_widget(Paragraph::new(rule), sep_bot_area);

    // ── input line ─────────────────────────────────────────────────────────────
    {
        // The visual row count can exceed the input area's height (capped at
        // INPUT_MAX_ROWS). Scroll the Paragraph so the caret's row stays within
        // the visible window — keeps the caret inside the input area and its
        // rows from spilling onto the separators/status below, instead of the
        // old fixed-height clip that let both escape.
        let visible = input_area.height.max(1);
        let scroll = cur_row.saturating_sub(visible - 1);
        frame.render_widget(Paragraph::new(input_lines).scroll((scroll, 0)), input_area);
        // Place the real terminal cursor — but only when no panel owns the
        // keyboard. An open panel renders its own input below and parks the
        // cursor there (or hides it for list panels); leaving it pinned to
        // the input bar here would strand the blinking cursor away from the
        // field the user is actually typing into.
        if !app.panel.is_open() {
            let cur_y = cur_row.saturating_sub(scroll);
            frame.set_cursor_position((input_area.x + cur_x, input_area.y + cur_y));
        }
    }

    // ── slash command palette (dropdown below input) ──────────────────────────
    if let Some(a) = palette_area {
        render_palette(app, frame, a);
    }

    // ── panel dropdown (below input, in place of palette when open) ──────────
    if let Some(a) = panel_area {
        let cfg_snapshot = app.config.clone();
        let global_cfg_snapshot = app.global_config.clone();
        app.panel
            .render(frame, a, &cfg_snapshot, &global_cfg_snapshot);
    }

    // ── file picker (under input/palette/panel) ──────────────────────────────
    if let Some(a) = fp_area {
        render_file_picker(app, frame, a);
    }

    if let Some(a) = status_area {
        render_status_bar(app, frame, a, width);
    }
}

/// Render the dim queued-message stack. One row per parked entry,
/// truncated to the area's width with a trailing ellipsis. When the
/// queue exceeds `QUEUE_MAX_VISIBLE`, the final row collapses the
/// overflow as "+N more".
fn render_queue_stack(app: &App, frame: &mut crate::runtime::terminal::Frame, area: Rect) {
    let style = Style::default().fg(DIM_COLOR);
    let total = app.pending_user_msgs.len();
    let visible = total.min(QUEUE_MAX_VISIBLE);
    let usable_w = area.width.saturating_sub(2) as usize; // 2-space gutter

    let mut lines: Vec<Line<'static>> = Vec::with_capacity(area.height as usize);
    for i in 0..visible {
        let msg = &app.pending_user_msgs[i];
        // Take the first line only — multi-line submissions render
        // their leading line as the preview so each parked message
        // stays one row tall.
        let first = msg.text.lines().next().unwrap_or("");
        let prefix = "↳ queued: ";
        let body_budget = usable_w.saturating_sub(prefix.chars().count());
        let body = crate::turn::render::truncate_with_ellipsis(first, body_budget);
        lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(format!("{prefix}{body}"), style),
        ]));
    }
    if total > visible {
        let overflow = total - visible;
        lines.push(Line::from(vec![
            Span::raw("  "),
            Span::styled(format!("+ {overflow} more"), style),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::turn::{BlockKind, ToolStatus, TurnBlock};
    use serde_json::Value;

    fn test_app() -> App {
        App::new(
            "test:model".to_string(),
            std::sync::Arc::new(config::Config::default()),
            std::sync::Arc::new(config::Config::default()),
            None,
            Vec::new(),
        )
    }

    fn thinking() -> TurnBlock {
        TurnBlock::Thinking {
            text: "…".into(),
            elapsed_ms: None,
            expanded: false,
        }
    }

    #[test]
    fn active_section_absent_without_an_in_flight_block() {
        let app = test_app();
        assert!(app.active_block.is_none());
        let layout = compute_chrome(&app, 1);
        assert_eq!(
            layout.height_of(Section::Active),
            0,
            "no empty live-region row is reserved when nothing is in flight"
        );
    }

    #[test]
    fn active_section_present_with_an_in_flight_block() {
        let mut app = test_app();
        app.active_block = Some(TurnBlock::ToolCall {
            call_id: "c1".into(),
            name: "bash".into(),
            args: Value::Null,
            status: ToolStatus::Running,
            result: None,
            elapsed_ms: None,
        });
        let layout = compute_chrome(&app, 1);
        assert_eq!(layout.height_of(Section::Active), 1);
    }

    #[test]
    fn active_sep_skipped_when_scrollback_already_ends_blank() {
        // A thinking block opens right after the echoed prompt, whose
        // mandatory trailing blank already sits in scrollback.
        let mut app = test_app();
        app.active_block = Some(thinking());
        app.last_pushed_kind = Some(BlockKind::UserBar);
        app.last_pushed_was_blank = true;
        let layout = compute_chrome(&app, 1);
        assert_eq!(
            layout.height_of(Section::ActiveSep),
            0,
            "no second separator when scrollback already ends in a blank"
        );
    }

    #[test]
    fn active_sep_fires_when_scrollback_does_not_end_blank() {
        // Previous block was a tool call (no trailing blank), so the active
        // thinking region does need a separator of its own.
        let mut app = test_app();
        app.active_block = Some(thinking());
        app.last_pushed_kind = Some(BlockKind::ToolCall);
        app.last_pushed_was_blank = false;
        let layout = compute_chrome(&app, 1);
        assert_eq!(layout.height_of(Section::ActiveSep), 1);
    }
}
