//! The chrome's layout: width tiers, the sections of the live area and their heights.

use super::{
    aside_card, file_picker_height, file_picker_least_height, inside_box, palette_height,
    palette_least_height, question_card, shell_card, INPUT_MAX_ROWS, QUEUE_MAX_VISIBLE,
};
use crate::app::App;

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
    pub(super) sections: Vec<(Section, u16)>,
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
    pub(super) fn height_of(&self, section: Section) -> u16 {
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
    pub(super) fn heights_within(&self, rows: u16) -> Vec<u16> {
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
/// [`super::input_box::visual_row_count`] (or [`super::input_box::build_input_lines`]) so height,
/// rendered rows, and cursor placement all derive from one wrap. Capped at
/// [`INPUT_MAX_ROWS`]; beyond that the input area scrolls to keep the caret
/// visible rather than growing without bound. `aside_rows` is the aside
/// card's ([`aside_card::height`], which wraps its answer at the same width).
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
    let question_h = question_card::height(app);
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
    let shell_rows = shell_card::height(app);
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
        (Section::Question, question_card::least_height(app)),
        (Section::Shell, shell_card::least_height(app)),
        (Section::Aside, aside_card::least_height(app)),
    ];
    ChromeLayout {
        sections,
        least,
        total,
    }
}
