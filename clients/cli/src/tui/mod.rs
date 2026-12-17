//! Top-level inline-viewport composition (design spec §7): layout chunks,
//! active region, the live line, and the input box with its rule and its
//! status row, or the open panel, palette or file picker in that row's
//! place.

use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Clear, Paragraph},
};

use crate::app::App;
use crate::format::GUTTER;
use crate::glyph::Glyph;
use crate::keymap::{Action, Binding};
use crate::theme::theme;

pub(crate) mod active_rows;
pub(crate) mod aside_card;
pub(crate) mod detail_rows;
pub(crate) mod file_picker_overlay;
pub(crate) mod focus;
pub(crate) mod input_box;
pub(crate) mod palette_list;
pub(crate) mod question_card;
pub(crate) mod shell_card;
pub(crate) mod status_row;
pub(crate) mod typed;

mod chrome;

#[cfg(test)]
use chrome::ChromeLayout;
pub(crate) use chrome::{compute_chrome, Section, WidthTier};

use active_rows::{active_lines, render_active};
use file_picker_overlay::{file_picker_height, file_picker_least_height, render_file_picker};
use input_box::build_input_lines;
use palette_list::{palette_height, palette_least_height, render_palette};
use status_row::render_status_bar;

/// Max rows the multi-line input may grow to. Dynamic viewport (via our
/// custom `runtime::terminal::InlineTerminal::set_viewport_area`) means the chrome
/// can grow to accommodate this; we cap at 8 to keep the input bounded.
const INPUT_MAX_ROWS: u16 = 8;

/// Max queued-message rows shown above the input. Overflow collapses
/// into a single `… N more` row so a runaway queue can't push the
/// conversation off-screen.
const QUEUE_MAX_VISIBLE: usize = 5;

/// The rows a list (a sheet, the palette, the file picker) of `height` rows
/// takes inside the input box: its own top and bottom borders are the box's
/// rule and bottom border, so it gives those two up; 0 while it is closed.
fn inside_box(height: u16) -> u16 {
    height.saturating_sub(2)
}

/// The rect a list draws into for its `area` inside the input box: one row
/// more above and below, where its borders fall on the box's rule and bottom
/// border, which the box draws over them.
fn with_borders(area: Rect) -> Rect {
    Rect::new(
        area.x,
        area.y.saturating_sub(1),
        area.width,
        area.height + 2,
    )
}

pub(crate) fn render(app: &App, frame: &mut crate::runtime::terminal::Frame) {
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

    let live_lines = active_lines(app, width);
    let active_rows = u16::try_from(live_lines.len()).unwrap_or(u16::MAX);
    let aside_rows = aside_card::height(app, width);
    let layout = compute_chrome(app, input_lines.len() as u16, active_rows, aside_rows);

    // Chrome layout: active region above; the input box (its top border,
    // text rows, a rule, the status row or the open palette, panel or file
    // picker in its place, and the bottom border). When a list opens, the
    // chrome grows DOWNWARD: the input's text stays put, the box extends
    // below.
    //
    // Both the constraint vec and the back-mapping are derived from the one
    // ordered `layout.sections` list, so a section can never be reserved a
    // row in the layout but missed when fetching its area (or vice-versa).
    // If the complete chrome is taller than the screen, `Active` gives up
    // rows first, then the rest in `ChromeLayout::shrink_order`.
    let constraints: Vec<Constraint> = layout
        .heights_within(area.height)
        .into_iter()
        .map(Constraint::Length)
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
            .position(|(shown, _)| *shown == section)
            .map(|i| chunks[i])
    };

    // The input box's two borders and its rows are added unconditionally in
    // `compute_chrome`, so `area_of` is `Some` for them. `Active` is present
    // only while the live block produces visible rows; otherwise it is absent
    // and `area_of` returns `None`, so `unwrap_or_default` yields a zero rect.
    // The separators above the active and Working
    // regions need no rendering — the `Clear` at the start of `render` leaves
    // them as default cells, which is exactly the blank we want.
    let active_area = area_of(Section::Active).unwrap_or_default();
    let working_area = area_of(Section::Working);
    let question_area = area_of(Section::Question);
    let shell_area = area_of(Section::Shell);
    let aside_area = area_of(Section::Aside);
    let queue_area = area_of(Section::Queue);
    let sep_top_area = area_of(Section::SepTop).unwrap_or_default();
    let input_area = area_of(Section::Input).unwrap_or_default();
    let sep_bot_area = area_of(Section::SepBot).unwrap_or_default();
    let palette_area = area_of(Section::Palette);
    let panel_area = area_of(Section::Panel);
    let fp_area = area_of(Section::FilePicker);
    let rule_area = area_of(Section::Rule);
    let status_area = area_of(Section::Status);

    // ── active content (conversation stays visible even when a panel is open) ──
    let tail = active_rows::tail_rows(app, width);
    render_active(frame, active_area, live_lines, tail);

    // ── the live line (above the input's top border) ─────────────────────────
    // The section is exactly one row; it owns no vertical padding.
    if let Some(section_area) = working_area {
        render_live_line(app, frame, section_area);
    }

    // ── the question card (above the input chrome, §9.11) ───────────────────
    if let Some(section_area) = question_area {
        question_card::render(app, frame, section_area);
    }

    // ── the shell card (above the aside card, §9.18) ─────────────────────────
    if let Some(section_area) = shell_area {
        shell_card::render(app, frame, section_area);
    }

    // ── the aside card (above the input, §9.17) ──────────────────────────────
    if let Some(section_area) = aside_area {
        aside_card::render(app, frame, section_area);
    }

    // ── queued user messages (a hint stack above the input) ──────────────────
    // Each row mirrors a parked `pending_user_msgs` entry. They drain
    // FIFO when the agent goes idle. Rows are `↳ <text>` in hint, then
    // `… N more` (§5, §7).
    if let Some(section_area) = queue_area {
        render_queue_stack(app, frame, section_area);
    }

    // ── the input box (§9.1): a rounded border around the text rows ─────────
    // The one box that has the keyboard borders itself in `hint`; the input,
    // the palette, the file picker and the open sheet each ask `focus`.
    let focus = focus::Focus::of(app);
    let look = input_box::InputLook::of(app);

    // ── an open list, in the status row's place (§7) ────────────────────────
    // Drawn first, one row taller above and below: its own borders fall on
    // the box's rule and bottom border, which the box then draws over, so
    // the list reads as part of the one box.
    render_open_list(app, frame, [palette_area, panel_area, fp_area], focus);

    let box_area = Rect::new(
        area.x,
        sep_top_area.y,
        area.width,
        sep_bot_area.bottom().saturating_sub(sep_top_area.y),
    );
    frame.render_widget(
        Block::bordered()
            .border_type(BorderType::Rounded)
            .border_style(look.border()),
        box_area,
    );
    render_input_text(frame, input_area, input_lines, (cur_x, cur_row), look);

    // ── inside the box: the rule, then the status row (§9.3) ────────────────
    // The rule is drawn in the box's own border style, so it dims with the
    // border when a list has the keyboard.
    if let Some(section_area) = rule_area {
        frame.render_widget(
            Paragraph::new(rule_row(section_area.width)).style(look.border()),
            section_area,
        );
    }
    if let Some(section_area) = status_area {
        render_status_bar(app, frame, section_area);
    }
}

/// The rule inside the input box, `├──┤`: the border's own cells, so it
/// joins the box's sides.
fn rule_row(width: u16) -> String {
    let middle = usize::from(width).saturating_sub(2);
    format!(
        "{}{}{}",
        ratatui::symbols::line::VERTICAL_RIGHT,
        ratatui::symbols::line::HORIZONTAL.repeat(middle),
        ratatui::symbols::line::VERTICAL_LEFT
    )
}

/// The live line's counter: whole seconds since the turn started, from `0s`
/// (a live counter ticks once a second); empty before a turn starts.
fn working_elapsed(stream_start: Option<std::time::Instant>) -> String {
    stream_start
        .map(|start| crate::format::whole_seconds(start.elapsed().as_secs()))
        .unwrap_or_default()
}

/// One frame of the live area's motion: the redraw tick while a turn
/// streams, the spinner's step and the light's step across the word.
pub(crate) const FRAME_MS: u64 = 80;
/// The light's width on the live line's word, in cells (§7).
const GLINT_CELLS: usize = 3;
/// Frames the word rests between two sweeps of the light: a glint, not a
/// constant motion.
const GLINT_PAUSE_FRAMES: usize = 15;

/// The cells of a `len`-cell word the light covers `frame` frames after the
/// word was set (§7): it enters on the left one cell a frame and leaves on
/// the right, then the word rests [`GLINT_PAUSE_FRAMES`] before the next
/// sweep. Empty while it rests.
pub(crate) fn glint_band(len: usize, frame: usize) -> std::ops::Range<usize> {
    let sweep = len + GLINT_CELLS - 1;
    let head = frame % (sweep + GLINT_PAUSE_FRAMES);
    if len == 0 || head >= sweep {
        return 0..0;
    }
    head.saturating_sub(GLINT_CELLS - 1)..(head + 1).min(len)
}

/// A frame in the middle of the light's rest after a sweep of a `len`-cell
/// word: tests draw the word still, half a rest away from either sweep.
#[cfg(test)]
pub(crate) const fn resting_frame(len: usize) -> usize {
    len + GLINT_CELLS - 1 + GLINT_PAUSE_FRAMES / 2
}

/// The live line's spinner and word: the spinner in `accent`, the word in
/// bold `accent`, and its cells under the light (`glint`, a range of its
/// characters; empty for none) in bold `glint`.
fn activity_spans(spinner: &str, label: &str, glint: std::ops::Range<usize>) -> Vec<Span<'static>> {
    let word = Style::default()
        .fg(theme().accent)
        .add_modifier(Modifier::BOLD);
    let light = Style::default()
        .fg(theme().glint)
        .add_modifier(Modifier::BOLD);
    let chars: Vec<char> = label.chars().collect();
    let end = glint.end.min(chars.len());
    let start = glint.start.min(end);
    let part = |from: usize, to: usize| chars[from..to].iter().collect::<String>();
    let mut spans = vec![Span::styled(
        format!("{spinner} "),
        Style::default().fg(theme().accent),
    )];
    for (text, style) in [
        (part(0, start), word),
        (part(start, end), light),
        (part(end, chars.len()), word),
    ] {
        if !text.is_empty() {
            spans.push(Span::styled(text, style));
        }
    }
    spans
}

/// What the live line says, for [`working_line`] to fit to a width.
struct WorkingLine<'a> {
    spinner: &'a str,
    label: &'a str,
    glint: std::ops::Range<usize>,
    elapsed: &'a str,
    out_tok: u32,
    stop: Option<Binding>,
}

/// The live line in its one row: the spinner, the word under the light,
/// the facts and the key that stops the turn ([`working_line`]).
fn render_live_line(app: &App, frame: &mut crate::runtime::terminal::Frame, section_area: Rect) {
    let elapsed = working_elapsed(app.turn.stream_start);
    let bar_row = section_area;
    let step = (app.app_start.elapsed().as_millis() / u128::from(FRAME_MS)) as usize;
    let spinner = Glyph::spinner(step);
    let label = app.turn.phase.label();
    // The light passes while lulu works, and stops while a turn waits
    // on you: an approval is your move. A new word starts a sweep (§7).
    let glint = if app.turn.approval_prompt.is_some() {
        0..0
    } else {
        let frame = app.turn.phase_at.elapsed().as_millis() / u128::from(FRAME_MS);
        glint_band(label.chars().count(), frame as usize)
    };
    // `esc stop` only while `esc` would stop the turn: with a list, a
    // sheet or a question open, `esc` deals with that first (§6.2).
    let stop = crate::events::key_events::keymap(app).binding(Action::Stop);
    frame.render_widget(
        Paragraph::new(working_line(
            WorkingLine {
                spinner,
                label,
                glint,
                elapsed: &elapsed,
                out_tok: app.turn.stream_out_tokens,
                stop,
            },
            bar_row.width as usize,
        )),
        bar_row,
    );
}

/// The palette, the open panel or the file picker, whichever has its
/// section this frame (`[palette, panel, file picker]`), one row taller
/// above and below than its section.
fn render_open_list(
    app: &App,
    frame: &mut crate::runtime::terminal::Frame,
    [palette_area, panel_area, fp_area]: [Option<Rect>; 3],
    focus: focus::Focus,
) {
    if let Some(section_area) = palette_area {
        render_palette(
            app,
            frame,
            with_borders(section_area),
            focus == focus::Focus::List,
        );
    }
    if let Some(section_area) = panel_area {
        app.panel.render(
            frame,
            with_borders(section_area),
            focus == focus::Focus::Sheet,
        );
    }
    if let Some(section_area) = fp_area {
        render_file_picker(
            app,
            frame,
            with_borders(section_area),
            focus == focus::Focus::List,
        );
    }
}

/// The input's text rows inside the box, scrolled so the caret's row shows,
/// and the terminal's cursor on the caret while typing lands there.
fn render_input_text(
    frame: &mut crate::runtime::terminal::Frame,
    input_area: Rect,
    input_lines: Vec<Line<'static>>,
    (cur_x, cur_row): (u16, u16),
    look: input_box::InputLook,
) {
    let text_area = Rect::new(
        input_area.x + input_box::BOX_SIDE,
        input_area.y,
        input_area.width.saturating_sub(2 * input_box::BOX_SIDE),
        input_area.height,
    );
    // The visual row count can exceed the input area's height (capped at
    // INPUT_MAX_ROWS). Scroll the Paragraph so the caret's row stays within
    // the visible window — keeps the caret inside the box and its rows
    // from spilling onto the rule and the status row below.
    let visible = text_area.height.max(1);
    let scroll = cur_row.saturating_sub(visible - 1);
    // On a short screen the rule gives up its row and a list's top
    // border would fall on the text's last row: the text clears it.
    frame.render_widget(
        Clear,
        Rect::new(
            input_area.x + 1,
            input_area.y,
            input_area.width.saturating_sub(2),
            input_area.height,
        ),
    );
    frame.render_widget(Paragraph::new(input_lines).scroll((scroll, 0)), text_area);
    // Place the real terminal cursor only while typing lands in the
    // input (a list under it may have the moves). An open panel parks the
    // cursor in its own field (or hides it), and a question leaves the
    // disabled input without one.
    if look.takes_typing() {
        let cur_y = cur_row.saturating_sub(scroll);
        frame.set_cursor_position((text_area.x + cur_x, text_area.y + cur_y));
    }
}

/// The live line (§7): `⠋ Reading  14s · 3.1k tokens · esc stop`. The
/// spinner in `accent`, the word in bold `accent` with the light (`glint`)
/// passing over it ([`activity_spans`]), the facts in `hint`, then the key that
/// stops the turn (`stop`, from the keymap; absent while `esc` has something
/// else to do first). The count is the tokens the model has written this
/// turn (`out_tok`); what it reads is the status row's meter. When the row
/// is too narrow the count goes first, then the time.
fn working_line(line: WorkingLine<'_>, width: usize) -> Line<'static> {
    let WorkingLine {
        spinner,
        label,
        glint,
        elapsed,
        out_tok,
        stop,
    } = line;
    let activity = activity_spans(spinner, label, glint);
    let token_text =
        (out_tok > 0).then(|| format!("{} tokens", crate::format::tokens(u64::from(out_tok))));
    let elapsed = (!elapsed.is_empty()).then(|| elapsed.to_string());
    let hint = Style::default().fg(theme().hint);

    let candidate = |facts: Vec<String>| {
        let mut spans = vec![
            // Align with the input cursor at column 2 (after "❯ ").
            Span::raw(GUTTER),
        ];
        spans.extend(activity.iter().cloned());
        if facts.is_empty() && stop.is_none() {
            return Line::from(spans);
        }
        let mut inner = facts.join(crate::format::FACT_SEPARATOR);
        if stop.is_some() && !facts.is_empty() {
            inner.push_str(crate::format::FACT_SEPARATOR);
        }
        spans.push(Span::styled(format!("  {inner}"), hint));
        if let Some(stop) = stop {
            spans.extend(crate::keymap::hint_spans(stop));
        }
        Line::from(spans)
    };
    let candidates = [
        candidate(elapsed.iter().chain(&token_text).cloned().collect()),
        candidate(elapsed.iter().cloned().collect()),
        candidate(Vec::new()),
    ];
    if let Some(line) = candidates
        .into_iter()
        .find(|line| crate::ui_text::line_width(line) <= width)
    {
        return line;
    }

    // At extremely small widths the progress label yields to the actionable
    // escape hatch. Keep as much of the hint as the terminal can show.
    let mut spans = vec![Span::raw(GUTTER)];
    match stop {
        Some(stop) => spans.extend(crate::keymap::hint_spans(stop)),
        None => spans.extend(activity),
    }
    crate::ui_text::fit_line_to_width(Line::from(spans), width)
}

/// Render the queued-message stack: `↳ <text>` per parked entry, its words
/// in hint and its chips and tags in their colours (`tui::typed`, §7),
/// truncated to the area's width with a trailing ellipsis. When the
/// queue exceeds `QUEUE_MAX_VISIBLE`, the final row collapses the
/// overflow as `… N more` (§7).
fn render_queue_stack(app: &App, frame: &mut crate::runtime::terminal::Frame, area: Rect) {
    let style = Style::default().fg(theme().hint);
    let total = app.turn.pending_user_msgs.len();
    let visible = total.min(QUEUE_MAX_VISIBLE);
    let usable_w = (area.width as usize).saturating_sub(GUTTER.len());

    let mut lines: Vec<Line<'static>> = Vec::with_capacity(area.height as usize);
    for i in 0..visible {
        let message = &app.turn.pending_user_msgs[i];
        // Take the first line only — multi-line submissions render
        // their leading line as the preview so each parked message
        // stays one row tall.
        let first = message.text.lines().next().unwrap_or("");
        let prefix = Glyph::Queued.marker();
        let body_budget = usable_w.saturating_sub(crate::ui_text::display_width(&prefix));
        let shown = crate::ui_text::truncate_to_width(first, body_budget);
        let cut = shown != first;
        let body: Vec<char> = shown.chars().collect();
        let mut styles = typed::styles(&typed::Typed {
            text: first,
            base: style,
            verb_len: typed::known_verb_len(app, first),
            held: typed::EVERY_CHIP,
        });
        // A cut row ends in `…`, which is the row's, not a chip's.
        styles.truncate(body.len());
        if cut {
            styles.pop();
        }
        styles.resize(body.len(), style);
        let mut spans = vec![Span::raw(GUTTER), Glyph::Queued.span()];
        spans.extend(typed::spans(&body, &styles));
        lines.push(Line::from(spans));
    }
    if total > visible {
        let overflow = total - visible;
        lines.push(Line::from(vec![
            Span::raw(GUTTER),
            Span::styled(crate::format::more(overflow), style),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), area);
}

#[cfg(test)]
mod screenshots;
#[cfg(test)]
pub(crate) mod tests;
