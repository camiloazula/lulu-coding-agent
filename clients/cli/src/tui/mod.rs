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

pub(crate) mod active;
pub(crate) mod aside;
pub(crate) mod detail;
pub(crate) mod file_picker_overlay;
pub(crate) mod focus;
pub(crate) mod input;
pub(crate) mod palette;
pub(crate) mod question;
pub(crate) mod shell;
pub(crate) mod status;
pub(crate) mod typed;

use active::{active_lines, render_active};
use file_picker_overlay::{file_picker_height, file_picker_least_height, render_file_picker};
use input::build_input_lines;
use palette::{palette_height, palette_least_height, render_palette};
use status::render_status_bar;

/// Max rows the multi-line input may grow to. Dynamic viewport (via our
/// custom `runtime::terminal::Terminal::set_viewport_area`) means the chrome
/// can grow to accommodate this; we cap at 8 to keep the input bounded.
const INPUT_MAX_ROWS: u16 = 8;

/// Max queued-message rows shown above the input. Overflow collapses
/// into a single `… N more` row so a runaway queue can't push the
/// conversation off-screen.
const QUEUE_MAX_VISIBLE: usize = 5;

/// The width tiers of spec §7: what a row keeps as the terminal narrows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WidthTier {
    /// 100 columns or more: everything.
    Full,
    /// 60 to 99 columns: the status row drops the profile.
    Compact,
    /// Under 60 columns: the status row keeps the mode, the model's short
    /// name and the meter.
    Minimal,
}

impl WidthTier {
    pub(crate) const fn of(width: usize) -> Self {
        if width >= 100 {
            WidthTier::Full
        } else if width >= 60 {
            WidthTier::Compact
        } else {
            WidthTier::Minimal
        }
    }
}

/// The ordered chrome sections of a frame, top to bottom. This is the single
/// source of truth for the layout: `ChromeLayout` records one `(Section,
/// height)` entry per *present* (non-zero) section in this exact order, and
/// `total`, the `Constraint::Length` vec, and the area back-mapping are all
/// derived from that one list — no parallel encodings to keep in sync.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Section {
    /// Separator row above the active region (in-flight block kind differs
    /// from the last scrollback row's kind). 1 row when present.
    ActiveSep,
    /// Rendered rows of the live conversation tail: held steps, then the
    /// in-flight block (the assistant text not yet printed, a thought, a
    /// step). Absent when none of them draws a row.
    Active,
    /// One deduplicated blank row between live conversation content and the
    /// Working indicator.
    WorkingSep,
    /// The live line: `⠋ Working  14s · 3.1k tokens · esc stop`.
    Working,
    /// One blank row between Working and the next lower rendered item. Omitted
    /// when Question already supplies its leading separator.
    WorkingTailSep,
    /// The question card (§9.11): an approval or a confirmation (blank ·
    /// card · an approval's keys row · blank).
    Question,
    /// One blank row above the shell card when nothing else supplies it, as
    /// for the aside card.
    ShellSep,
    /// The shell card (§9.18): the `!cmd` runs asking to be saved or left
    /// out, with its keys row under it.
    Shell,
    /// One blank row above the aside card when nothing else supplies it: no
    /// live line over it, and scrollback does not end in a blank; and always
    /// under a shell card.
    AsideSep,
    /// The aside card (§9.17): a side question and its answer, with its keys
    /// row under it.
    Aside,
    /// Queued user messages parked while a turn is in flight.
    Queue,
    /// Deduplicated blank row between the last rendered turn item and the
    /// input's top border.
    InputMargin,
    /// The input box's top border (§9.1).
    SepTop,
    /// The input box's text rows (1 to [`INPUT_MAX_ROWS`]).
    Input,
    /// The rule that sets the status row off from the text, inside the box
    /// and in its border style: `├──┤`. 1 row; gives its row up with the
    /// blank rows.
    Rule,
    /// The status row (§9.3), inside the input box under the rule; an open
    /// sheet, palette or file picker takes its place.
    Status,
    /// The input box's bottom border.
    SepBot,
    /// The `/` palette, inside the input box in the status row's place.
    Palette,
    /// An open sheet, inside the input box in the status row's place.
    Panel,
    /// The `@` file picker, inside the input box in the status row's place.
    FilePicker,
}

impl Section {
    /// The blank rows between blocks.
    const BLANKS: [Section; 6] = [
        Section::ActiveSep,
        Section::WorkingSep,
        Section::WorkingTailSep,
        Section::ShellSep,
        Section::AsideSep,
        Section::InputMargin,
    ];
    /// The lists inside the input box: a sheet, the palette, the file picker.
    const LISTS: [Section; 3] = [Section::Panel, Section::Palette, Section::FilePicker];
}

/// Computed chrome layout for one frame. `events::resize_viewport` calls this
/// to size the inline viewport before each draw (via `total`); `tui::render`
/// reads the same `sections` list to lay out chunks inside that viewport.
/// Keeping both off one list is what makes the dynamic chrome work without
/// flicker.
pub(crate) struct ChromeLayout {
    /// The present sections in top-to-bottom order, each with its row height.
    /// [`Section::Active`] carries the current live block's rendered row count;
    /// it is absent when that block intentionally renders no live rows.
    sections: Vec<(Section, u16)>,
    /// The rows an open list keeps before the live area's other parts give
    /// up theirs (all of them on a short screen), and the rows the question card keeps however short the
    /// screen: `(section, rows)`, for the lists and the question only.
    least: Vec<(Section, u16)>,
    /// Desired viewport height = the sum of every section's recorded height.
    pub total: u16,
}

impl ChromeLayout {
    /// The recorded (minimum) height of a section, or 0 when it is absent
    /// this frame.
    #[cfg(test)]
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn height_of(&self, section: Section) -> u16 {
        self.sections
            .iter()
            .find(|(s, _)| *s == section)
            .map_or(0, |(_, h)| *h)
    }

    /// The rows `section` keeps (its [`least`](Self::least) entry); 0 for a
    /// section without one.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn least_of(&self, section: Section) -> u16 {
        self.least
            .iter()
            .find(|(s, _)| *s == section)
            .map_or(0, |(_, rows)| *rows)
    }

    /// The sections that give up rows once the live block has given up all
    /// of its own, in order, each with the rows it keeps (§7). An open
    /// sheet, palette or file picker capped at its share of the screen gives
    /// up rows first, down to what it needs to be used (its filter, a row of
    /// its list, its keys); on a short screen it keeps all of them
    /// (`Sheet::least_height_on`). Then the blank rows, the
    /// queued messages, the aside card's answer rows and the live line, and
    /// the input's rows down to one (it scrolls to its caret), so on a short
    /// terminal the list takes the whole live area; then the list the rest.
    /// Last, the question card keeps its title and choices; the input keeps
    /// one row and the status row its row. The rule inside the box gives its
    /// row up with the blank rows.
    fn shrink_order(&self) -> Vec<(Section, u16)> {
        let mut order: Vec<(Section, u16)> = Section::LISTS
            .map(|list| (list, self.least_of(list)))
            .to_vec();
        order.extend(Section::BLANKS.map(|blank| (blank, 0)));
        order.push((Section::Rule, 0));
        order.extend([
            (Section::Queue, 0),
            (Section::Shell, self.least_of(Section::Shell)),
            (Section::Aside, self.least_of(Section::Aside)),
            (Section::Working, 0),
            (Section::Input, 1),
        ]);
        order.extend(Section::LISTS.map(|list| (list, 0)));
        order.push((Section::Question, self.least_of(Section::Question)));
        order
    }

    /// Each present section's height within `rows` of screen, in order. The
    /// live block takes what the rest leaves, so it gives up rows first;
    /// when that is not enough, the sections of
    /// [`shrink_order`](Self::shrink_order) give up theirs, so the input and
    /// its status row stay on screen.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn heights_within(&self, rows: u16) -> Vec<u16> {
        let rest: u16 = self
            .sections
            .iter()
            .filter(|(section, _)| *section != Section::Active)
            .map(|(_, h)| *h)
            .sum();
        let mut heights: Vec<u16> = self
            .sections
            .iter()
            .map(|(section, h)| {
                if *section == Section::Active {
                    rows.saturating_sub(rest)
                } else {
                    *h
                }
            })
            .collect();
        let mut over = rest.saturating_sub(rows);
        for (shrink, keeps) in self.shrink_order() {
            if let Some(i) = self.sections.iter().position(|(s, _)| *s == shrink) {
                let cut = over.min(heights[i].saturating_sub(keeps));
                heights[i] -= cut;
                over -= cut;
            }
        }
        heights
    }
}

/// How many rows the queued-message stack should take. Returns 0 when
/// the queue is empty. Capped at `QUEUE_MAX_VISIBLE + 1` (the extra
/// row is the `… N more` overflow line).
fn queue_height(app: &App) -> u16 {
    let n = app.turn.pending_user_msgs.len();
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
/// visible rather than growing without bound. `aside_rows` is the aside
/// card's ([`aside::height`], which wraps its answer at the same width).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn compute_chrome(
    app: &App,
    input_rows: u16,
    active_rows: u16,
    aside_rows: u16,
) -> ChromeLayout {
    let input_h = input_rows.clamp(1, INPUT_MAX_ROWS);
    let fp_h: u16 = file_picker_height(app);
    // Reserve one row above the active region as a section separator when
    // the first live block's kind (a held step, else the in-flight block)
    // differs from the last thing pushed to scrollback — same role as `section_separator` in
    // `scrollback::pending_lines`, just applied at the chrome edge. Without
    // it, the active region butts directly against the last scrollback row
    // with no margin (e.g. thinking text → tool call).
    //
    // But skip it when scrollback already ends in a blank line: a `UserBar`
    // always emits a trailing blank (`block_needs_trailing_blank`), so a
    // separator here too would double-space the gap above the active region.
    // This mirrors `push_with_dedup`'s "collapse consecutive blanks" rule at
    // the scrollback↔chrome seam.
    let active_sep: u16 = u16::from(
        active_rows > 0
            && !app.conversation.last_pushed_was_blank
            && app
                .conversation
                .transcript
                .held_steps
                .first()
                .or(app.conversation.transcript.running_steps.first())
                .or(app.conversation.transcript.active_block.as_ref())
                .zip(app.conversation.last_pushed_kind)
                .is_some_and(|(a, k)| crate::turn::BlockExt::kind(a) != k),
    );
    // Working is one rendered row. Its separator is a distinct section so the
    // layout enforces exactly one blank between rendered items without adding
    // trailing padding below the indicator. With no active block, reuse a blank
    // already emitted by scrollback rather than reserving a second one. Base
    // this on rendered rows, not merely `active_block.is_some()`: an active
    // block that draws nothing (a text tail that is only blank lines) is not
    // an item and must not reserve an invisible row here.
    let working_h: u16 = u16::from(app.turn.is_streaming);
    let working_sep: u16 = u16::from(
        app.turn.is_streaming && (active_rows > 0 || !app.conversation.last_pushed_was_blank),
    );
    // The question card (§9.11), just above the input chrome while an
    // approval or a confirmation waits: a blank row, the card, an approval's
    // keys row, a blank row.
    let question_h = question::height(app);
    // Keep Working one row away from the input chrome (or queued message). A
    // question already starts with a blank row, so reserving this row as
    // well would violate the same single-separator rule on that path.
    let working_tail_sep: u16 = u16::from(app.turn.is_streaming && question_h == 0);
    // Queued user messages (parked while a turn is in flight). One row
    // per message, capped at `QUEUE_MAX_VISIBLE` + 1 overflow row.
    let queue_h = queue_height(app);
    // The input border is also a rendered boundary, so it follows the same
    // one-blank-row rule as turn items. WorkingTailSep already supplies the
    // row on the normal streaming path, and Question owns a trailing blank.
    // A queued message comes after both, so it needs its own lower margin.
    // When only scrollback sits above the input, reuse its trailing blank.
    // The aside card sits above the input with a blank row between them. Its
    // own blank above comes from the live line's tail separator while a turn
    // runs, from the question's trailing blank, or from scrollback's.
    // The shell card (§9.18) sits above the aside card, set off the same way;
    // under it the aside card always needs its own blank.
    let shell_rows = shell::height(app);
    let card_sep = |rows: u16| {
        u16::from(
            rows > 0
                && !app.turn.is_streaming
                && question_h == 0
                && (active_rows > 0 || !app.conversation.last_pushed_was_blank),
        )
    };
    let shell_sep = card_sep(shell_rows);
    let aside_sep: u16 = if shell_rows > 0 {
        u16::from(aside_rows > 0)
    } else {
        card_sep(aside_rows)
    };
    let input_margin: u16 = u16::from(
        queue_h > 0
            || aside_rows > 0
            || shell_rows > 0
            || (question_h == 0
                && working_tail_sep == 0
                && (active_rows > 0 || !app.conversation.last_pushed_was_blank)),
    );
    let panel_h = inside_box(app.panel.height(app.screen_rows));
    let palette_h = inside_box(palette_height(app));
    let fp_h = inside_box(fp_h);
    // The rule and the status row sit inside the input box (§7). An open
    // sheet, palette or file picker takes the status row's place, under the
    // rule and inside the box: its top border is the rule, its bottom
    // border the box's.
    let rule_h: u16 = 1;
    let status_h: u16 = u16::from(panel_h == 0 && palette_h == 0 && fp_h == 0);

    // The ordered section list — the single source of truth. Listed in
    // top-to-bottom order; zero-height sections are skipped so the list
    // holds exactly the rows present this frame. `Active` uses the actual
    // rendered live-row count; an in-flight block that renders no live output
    // contributes 0 rows. The input box's two borders are always present.
    //
    //   active_sep + active + working_sep + working + working_tail_sep
    //   + question + aside_sep + aside + queue + input_margin + border + input
    //   + rule + (status | palette + panel + filepicker) + border + hints
    let candidates = [
        (Section::ActiveSep, active_sep),
        (Section::Active, active_rows),
        (Section::WorkingSep, working_sep),
        (Section::Working, working_h),
        (Section::WorkingTailSep, working_tail_sep),
        (Section::Question, question_h),
        (Section::ShellSep, shell_sep),
        (Section::Shell, shell_rows),
        (Section::AsideSep, aside_sep),
        (Section::Aside, aside_rows),
        (Section::Queue, queue_h),
        (Section::InputMargin, input_margin),
        (Section::SepTop, 1),
        (Section::Input, input_h),
        (Section::Rule, rule_h),
        (Section::Status, status_h),
        (Section::Palette, palette_h),
        (Section::Panel, panel_h),
        (Section::FilePicker, fp_h),
        (Section::SepBot, 1),
    ];
    let sections: Vec<(Section, u16)> = candidates.into_iter().filter(|(_, h)| *h > 0).collect();
    let total = sections.iter().map(|(_, h)| *h).sum();
    let least = vec![
        (
            Section::Panel,
            inside_box(app.panel.least_height(app.screen_rows)),
        ),
        (Section::Palette, inside_box(palette_least_height(app))),
        (
            Section::FilePicker,
            inside_box(file_picker_least_height(app)),
        ),
        (Section::Question, question::least_height(app)),
        (Section::Shell, shell::least_height(app)),
        (Section::Aside, aside::least_height(app)),
    ];
    ChromeLayout {
        sections,
        least,
        total,
    }
}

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

#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(crate) fn render(app: &mut App, frame: &mut crate::runtime::terminal::Frame) {
    // The open sheet's rows follow what changed since the last frame: the
    // config, a model list or a server that came in.
    app.refresh_panel();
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
    let aside_rows = aside::height(app, width);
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
            .position(|(s, _)| *s == section)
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
    let tail = active::tail_rows(app, width);
    render_active(frame, active_area, live_lines, tail);

    // ── the live line (above the input's top border) ─────────────────────────
    // The section is exactly one row; it owns no vertical padding.
    if let Some(a) = working_area {
        let elapsed = working_elapsed(app.turn.stream_start);
        let bar_row = a;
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
        let stop = crate::events::keys::keymap(app).binding(Action::Stop);
        frame.render_widget(
            Paragraph::new(working_line(
                spinner,
                label,
                glint,
                &elapsed,
                app.turn.stream_out_tokens,
                stop,
                bar_row.width as usize,
            )),
            bar_row,
        );
    }

    // ── the question card (above the input chrome, §9.11) ───────────────────
    if let Some(a) = question_area {
        question::render(app, frame, a);
    }

    // ── the shell card (above the aside card, §9.18) ─────────────────────────
    if let Some(a) = shell_area {
        shell::render(app, frame, a);
    }

    // ── the aside card (above the input, §9.17) ──────────────────────────────
    if let Some(a) = aside_area {
        aside::render(app, frame, a);
    }

    // ── queued user messages (a hint stack above the input) ──────────────────
    // Each row mirrors a parked `pending_user_msgs` entry. They drain
    // FIFO when the agent goes idle. Rows are `↳ <text>` in hint, then
    // `… N more` (§5, §7).
    if let Some(a) = queue_area {
        render_queue_stack(app, frame, a);
    }

    // ── the input box (§9.1): a rounded border around the text rows ─────────
    // The one box that has the keyboard borders itself in `hint`; the input,
    // the palette, the file picker and the open sheet each ask `focus`.
    let focus = focus::Focus::of(app);
    let look = input::InputLook::of(app);

    // ── an open list, in the status row's place (§7) ────────────────────────
    // Drawn first, one row taller above and below: its own borders fall on
    // the box's rule and bottom border, which the box then draws over, so
    // the list reads as part of the one box.
    if let Some(a) = palette_area {
        render_palette(app, frame, with_borders(a), focus == focus::Focus::List);
    }
    if let Some(a) = panel_area {
        app.panel
            .render(frame, with_borders(a), focus == focus::Focus::Sheet);
    }
    if let Some(a) = fp_area {
        render_file_picker(app, frame, with_borders(a), focus == focus::Focus::List);
    }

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
    {
        let text_area = Rect::new(
            input_area.x + input::BOX_SIDE,
            input_area.y,
            input_area.width.saturating_sub(2 * input::BOX_SIDE),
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

    // ── inside the box: the rule, then the status row (§9.3) ────────────────
    // The rule is drawn in the box's own border style, so it dims with the
    // border when a list has the keyboard.
    if let Some(a) = rule_area {
        frame.render_widget(Paragraph::new(rule_row(a.width)).style(look.border()), a);
    }
    if let Some(a) = status_area {
        render_status_bar(app, frame, a);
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

/// The live line (§7): `⠋ Reading  14s · 3.1k tokens · esc stop`. The
/// spinner in `accent`, the word in bold `accent` with the light (`glint`)
/// passing over it ([`activity_spans`]), the facts in `hint`, then the key that
/// stops the turn (`stop`, from the keymap; absent while `esc` has something
/// else to do first). The count is the tokens the model has written this
/// turn (`out_tok`); what it reads is the status row's meter. When the row
/// is too narrow the count goes first, then the time.
#[expect(clippy::too_many_arguments, reason = "over the 6-parameter limit")]
fn working_line(
    spinner: &str,
    label: &str,
    glint: std::ops::Range<usize>,
    elapsed: &str,
    out_tok: u32,
    stop: Option<Binding>,
    width: usize,
) -> Line<'static> {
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
        let msg = &app.turn.pending_user_msgs[i];
        // Take the first line only — multi-line submissions render
        // their leading line as the preview so each parked message
        // stays one row tall.
        let first = msg.text.lines().next().unwrap_or("");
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
mod tests;
