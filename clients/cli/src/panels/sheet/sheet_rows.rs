//! Drawing a [`Sheet`] (§9.12): a rounded box on the terminal's own
//! background, its border `hint` while it has the keyboard and `line`
//! otherwise ([`crate::theme::Theme::border`]), one column of padding, then
//! top to bottom the title row, the tabs, the filter with a rule under it,
//! the list (a blank row between its groups; `… N above` and `… N more`
//! when it scrolls), the detail line and the hint row, one blank row
//! between each part and the next. A short sheet gives up its blank rows
//! and the rule before any row of its list (§7).

use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Block, BorderType, Paragraph},
};

use super::{Item, Row, RowKind, Sheet, SheetActivity};
use crate::glyph::Glyph;
use crate::keymap::{hint_line, hint_spans, Action, Binding, Keymap};
use crate::runtime::terminal::Frame;
use crate::theme::theme;
use crate::ui_text::display_width;

/// Columns between the box's edge and its content: the border and one
/// column of padding.
const SIDE: u16 = 2;
/// A row's lead: ` › ` on the focused row, blank on the others.
const LEAD: usize = 3;
/// Between tabs.
const TAB_GAP: &str = "   ";
/// Between the label column and a row's description.
const LABEL_GAP: usize = 2;
/// What the filter row starts with: the label and one space, as the
/// input starts with `❯ `. The caret's cell follows it.
const FILTER: &str = "filter ";
/// One cell of the rule under the filter.
const RULE: &str = "─";
/// One typed character of a secret, in its field.
const MASK: &str = "•";
/// The widest the label column grows; a longer label overflows it (design
/// spec §9.12). The one 32: the sessions sheet cuts its titles to it.
pub(crate) const MAX_LABEL: usize = 32;
/// The fewest rows of its list a scrolled page shows beside its cues
/// (design spec §9.12); short of them the cues go before the rows do.
const LEAST_CUED_ROWS: usize = 3;

/// The parts of a sheet, top to bottom (§9.12's rhythm): the title row, the
/// tabs, the filter with its rule right under it, the list, the detail line
/// and the hint row, one blank row between each and the next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Title,
    Tabs,
    Filter,
    /// The rule under the filter, across the content, in `line`.
    Rule,
    List,
    Detail,
    Hints,
    /// The blank row above a part.
    Gap(Above),
}

/// The part a blank row sits above (every part but the first has one; the
/// rule sits right under the filter).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Above {
    Tabs,
    Filter,
    List,
    Detail,
    Hints,
}

impl Part {
    /// What a short sheet gives up first, in order, before any row of its
    /// list (§7): the blank rows, then the rule. (The blank rows between
    /// the list's groups go before all of these.)
    const SPACING: [Part; 6] = [
        Part::Gap(Above::Detail),
        Part::Gap(Above::Hints),
        Part::Gap(Above::Filter),
        Part::Gap(Above::List),
        Part::Gap(Above::Tabs),
        Part::Rule,
    ];
    /// The parts a short sheet gives up, in order, once its spacing is gone
    /// and before its list goes (the hint row never does). The filter,
    /// which holds the cursor while the list has the keyboard, goes last.
    const SHED: [Part; 4] = [Part::Detail, Part::Tabs, Part::Title, Part::Filter];
    /// The same while a destructive action asks: its question is on the
    /// detail line, so the detail line goes last.
    const SHED_ASKING: [Part; 4] = [Part::Tabs, Part::Title, Part::Filter, Part::Detail];
}

impl Sheet {
    /// Draw into `area`; the border is `hint` while the sheet
    /// `has_keyboard`, else `line`.
    pub(crate) fn render(&self, frame: &mut Frame, area: Rect, has_keyboard: bool) {
        self.render_with(frame, area, &self.keymap(), has_keyboard);
    }

    /// Draw with the hint row of `keymap`: the keys of the context that has
    /// the keyboard, for a sheet that shows a list the input still types
    /// into (the `/` palette, the file picker).
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn render_with(
        &self,
        frame: &mut Frame,
        area: Rect,
        keymap: &Keymap,
        has_keyboard: bool,
    ) {
        let t = theme();
        // No fill, like the input box: a box-drawing line sits mid-cell, so a
        // background either shows as a square past the rounded corners (on
        // the border cells) or leaves an unfilled band inside the line (off
        // them). The border alone frames the sheet; the focused row is `raised`.
        frame.render_widget(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .border_style(Style::default().fg(t.border(has_keyboard))),
            area,
        );
        let content = Rect::new(
            area.x.saturating_add(SIDE),
            area.y.saturating_add(1),
            area.width.saturating_sub(2 * SIDE),
            area.height.saturating_sub(2),
        );
        if content.width == 0 || content.height == 0 {
            return;
        }
        let (parts, list_gaps) = self.layout(content.height);
        // The title row carries the way out; the hint row shows every key.
        let title_key = keymap
            .binding(Action::Close)
            .or_else(|| keymap.binding(Action::Back));
        let title = self.title_line(title_key, content.width as usize);
        let hints: Vec<Binding> = keymap.bindings().to_vec();
        let mut y = content.y;
        for (part, height) in parts {
            let rect = Rect::new(content.x, y, content.width, height);
            y += height;
            let width = rect.width as usize;
            match part {
                Part::Title => self.draw_line(frame, rect, title.clone()),
                Part::Gap(_) => {}
                Part::Tabs => self.draw_line(frame, rect, self.tabs_line(width)),
                Part::Filter => self.draw_filter(frame, rect),
                Part::Rule => self.draw_line(
                    frame,
                    rect,
                    Line::from(Span::styled(
                        RULE.repeat(width),
                        Style::default().fg(t.line),
                    )),
                ),
                Part::List => self.draw_list(frame, rect, list_gaps, has_keyboard),
                Part::Detail => self.draw_line(frame, rect, self.detail_line()),
                Part::Hints => self.draw_line(frame, rect, hint_line(&hints, width)),
            }
        }
    }

    /// Every part the sheet has, top to bottom, one row each (the list's
    /// is its place): §9.12's rhythm, with a blank row between each block
    /// and the next, the rule right under the filter.
    pub(super) fn parts(&self) -> Vec<Part> {
        let mut parts = if self.untitled {
            Vec::new()
        } else {
            vec![Part::Title]
        };
        let mut block = |above: Above, block: &[Part]| {
            if !parts.is_empty() {
                parts.push(Part::Gap(above));
            }
            parts.extend_from_slice(block);
        };
        if !self.tabs.is_empty() {
            block(Above::Tabs, &[Part::Tabs]);
        }
        if self.has_filter() {
            block(Above::Filter, &[Part::Filter, Part::Rule]);
        }
        block(Above::List, &[Part::List]);
        if self.has_detail() {
            block(Above::Detail, &[Part::Detail]);
        }
        block(Above::Hints, &[Part::Hints]);
        parts
    }

    /// Each part's rows within `rows`, and whether the list keeps the blank
    /// rows between its groups. The list takes what the rest leave. While
    /// that cannot show [`SHORT_LIST_ROWS`](super::SHORT_LIST_ROWS) of its
    /// headings and rows (or all of them), the sheet gives up its spacing
    /// first: the list's blank rows, then [`Part::SPACING`]. Still short of
    /// rows, the parts in [`Part::SHED`] (or [`Part::SHED_ASKING`]) go, then
    /// the list.
    fn layout(&self, rows: u16) -> (Vec<(Part, u16)>, bool) {
        let mut parts = self.parts();
        let shown = self.shown();
        // Five of the list's headings and rows, and room for every blank row
        // between its groups while it keeps them.
        let wanted = |gaps: bool| {
            let items = Self::items(shown.iter().copied(), gaps);
            let blanks = items.iter().filter(|item| **item == Item::Gap).count();
            u16::try_from(items.len().clamp(1, super::SHORT_LIST_ROWS + blanks)).unwrap_or(u16::MAX)
        };
        let fits = |parts: &[Part], gaps: bool| parts.len() as u16 - 1 + wanted(gaps) <= rows;
        let list_gaps = fits(&parts, true);
        for spacing in Part::SPACING {
            if fits(&parts, list_gaps) {
                break;
            }
            parts.retain(|part| *part != spacing);
        }
        let shed_order = if matches!(self.step, SheetActivity::Confirming { .. }) {
            Part::SHED_ASKING
        } else {
            Part::SHED
        };
        for shed in shed_order {
            if parts.len() as u16 <= rows {
                break;
            }
            // The rule goes with its filter.
            parts.retain(|part| *part != shed && !(shed == Part::Filter && *part == Part::Rule));
        }
        let rest = parts.len() as u16 - 1;
        let mut parts: Vec<(Part, u16)> = parts
            .into_iter()
            .map(|part| {
                let height = if part == Part::List {
                    rows.saturating_sub(rest)
                } else {
                    1
                };
                (part, height)
            })
            .collect();
        parts.retain(|(_, height)| *height > 0);
        parts.truncate(rows as usize);
        (parts, list_gaps)
    }

    fn draw_line(&self, frame: &mut Frame, rect: Rect, line: Line<'static>) {
        let line = crate::ui_text::fit_line_to_width(line, rect.width as usize);
        frame.render_widget(Paragraph::new(line), rect);
    }

    /// `Title   scope` on the left, `key action` on the right; short of
    /// room the key goes, then the scope.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn title_line(&self, key: Option<Binding>, width: usize) -> Line<'static> {
        let t = theme();
        let bold = Style::default().fg(t.text).add_modifier(Modifier::BOLD);
        // A sub-screen's trail: the first sheet's title in bold, the rest
        // and the arrows in `hint`, then this sheet's title in bold.
        let mut title = Vec::new();
        for (at, above) in self.trail.iter().enumerate() {
            title.push(if at == 0 {
                Span::styled(above.clone(), bold)
            } else {
                Span::styled(above.clone(), Style::default().fg(t.hint))
            });
            // §9.13 and the form mockup separate a trail with the focus
            // mark's symbol: `Settings  ›  Integrations`.
            title.push(Span::styled(
                format!("  {}  ", Glyph::Focus.as_str()),
                Style::default().fg(t.hint),
            ));
        }
        title.push(Span::styled(self.title.clone(), bold));
        let words = self.scope.words(&self.home);
        let scope: Vec<Span<'static>> = if words.is_empty() {
            Vec::new()
        } else {
            vec![Span::styled(
                format!("   {words}"),
                Style::default().fg(t.hint),
            )]
        };
        let right: Vec<Span<'static>> = key.map(|key| hint_spans(key).to_vec()).unwrap_or_default();
        let own = vec![Span::styled(self.title.clone(), bold)];
        let with_scope = [title.clone(), scope].concat();
        for (left, right) in [
            (with_scope.clone(), right),
            (with_scope, Vec::new()),
            (title, Vec::new()),
        ] {
            if let Some(line) = spread(left, right, width) {
                return line;
            }
        }
        // Short of room the trail goes too.
        Line::from(own)
    }

    /// The tab names apart; the active one in accent, bold and underlined
    /// (the one underline §4 allows). Too narrow for every tab (§7), the row
    /// shows the tabs around the active one, and `…` where others are left
    /// out.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn tabs_line(&self, width: usize) -> Line<'static> {
        let t = theme();
        let (first, last) = self.shown_tabs(width);
        let mut spans = Vec::new();
        if first > 0 {
            spans.push(Span::styled(
                format!("…{TAB_GAP}"),
                Style::default().fg(t.hint),
            ));
        }
        for (at, tab) in self.tabs.iter().enumerate().take(last + 1).skip(first) {
            if at > first {
                spans.push(Span::raw(TAB_GAP));
            }
            let style = if at == self.tab {
                Style::default()
                    .fg(t.accent)
                    .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
            } else {
                Style::default().fg(t.muted)
            };
            spans.push(Span::styled(tab.clone(), style));
        }
        if last + 1 < self.tabs.len() {
            spans.push(Span::styled(
                format!("{TAB_GAP}…"),
                Style::default().fg(t.hint),
            ));
        }
        Line::from(spans)
    }

    /// The first and last tab the tab row shows in `width` cells: every tab
    /// when they fit, else the active one and as many of its neighbours as
    /// fit beside the `…` marks, one to the right, then one to the left.
    fn shown_tabs(&self, width: usize) -> (usize, usize) {
        let count = self.tabs.len();
        let active = self.tab.min(count.saturating_sub(1));
        let gap = display_width(TAB_GAP);
        let cells = |first: usize, last: usize| {
            let names: usize = self.tabs[first..=last]
                .iter()
                .map(|tab| display_width(tab))
                .sum();
            let marks = usize::from(first > 0) + usize::from(last + 1 < count);
            names + (last - first) * gap + marks * (1 + gap)
        };
        if count == 0 || cells(0, count - 1) <= width {
            return (0, count.saturating_sub(1));
        }
        let (mut first, mut last) = (active, active);
        loop {
            let mut grew = false;
            if last + 1 < count && cells(first, last + 1) <= width {
                last += 1;
                grew = true;
            }
            if first > 0 && cells(first - 1, last) <= width {
                first -= 1;
                grew = true;
            }
            if !grew {
                return (first, last);
            }
        }
    }

    /// `filter ` then the typed text, or the caret's cell and the
    /// placeholder (`filter  type to narrow the list`, as the mockups).
    /// The terminal's cursor sits in the filter while the list has the
    /// keyboard, as it sits in the input box.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn draw_filter(&self, frame: &mut Frame, rect: Rect) {
        let t = theme();
        let hint = Style::default().fg(t.hint);
        let text = self.list.filter();
        let mut spans = vec![Span::styled(FILTER, hint)];
        // The caret's column comes from the text before the line is fitted:
        // too narrow for `filter `, the fitted line keeps only `…`.
        let mut caret = FILTER.len();
        if text.is_empty() {
            spans.push(Span::styled(" type to narrow the list", hint));
        } else {
            // The filter scrolls to its caret: the cursor is always on screen.
            let room = (rect.width as usize).saturating_sub(FILTER.len() + 1);
            let (shown, column) = text.window(room);
            caret += column;
            spans.push(Span::styled(shown, Style::default().fg(t.text)));
        }
        let line = crate::ui_text::fit_line_to_width(Line::from(spans), rect.width as usize);
        if self.step == SheetActivity::List {
            let x = rect.x as usize + caret;
            frame.set_cursor_position((
                u16::try_from(x).unwrap_or(u16::MAX).min(rect.right() - 1),
                rect.y,
            ));
        }
        frame.render_widget(Paragraph::new(line), rect);
    }

    /// The rows the filter keeps, under their group headings (a blank row
    /// between groups while it has `gaps`), scrolled so the focused row is
    /// on screen. A scrolled list says so (design spec §9.12): `… N above`
    /// on its first row and `… N more` on its last, in `hint`.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn draw_list(&self, frame: &mut Frame, rect: Rect, gaps: bool, has_keyboard: bool) {
        let t = theme();
        let shown = self.shown();
        let items = Self::items(shown.iter().copied(), gaps);
        if items.is_empty() {
            let (words, colour) = if self.list.filter().is_empty() {
                let (words, failed) = &self.empty;
                (words.as_str(), if *failed { t.err } else { t.hint })
            } else {
                ("nothing matches the filter", t.hint)
            };
            let line = Line::from(vec![
                Span::raw(" ".repeat(LEAD)),
                Span::styled(words.to_string(), Style::default().fg(colour)),
            ]);
            self.draw_line(frame, Rect::new(rect.x, rect.y, rect.width, 1), line);
            return;
        }
        let focused = self.focused().map(|row| row.id.clone());
        let at = items
            .iter()
            .position(|item| matches!(item, Item::Row(row) if Some(&row.id) == focused.as_ref()))
            .unwrap_or(0);
        let page = ListPage::of(&items, rect.height as usize, at);
        let cue = |frame: &mut Frame, y: u16, words: String| {
            let line = Line::from(vec![
                Span::raw(" ".repeat(LEAD)),
                Span::styled(words, Style::default().fg(t.hint)),
            ]);
            self.draw_line(frame, Rect::new(rect.x, y, rect.width, 1), line);
        };
        let mut y = rect.y;
        if page.above > 0 {
            cue(frame, y, crate::format::above(page.above));
            y += 1;
        }
        let columns = Columns::of(self.list.rows());
        for item in &items[page.first..page.first + page.count] {
            let row_rect = Rect::new(rect.x, y, rect.width, 1);
            y += 1;
            match item {
                // A heading starts in the content column, left of the rows.
                Item::Group(name) => {
                    let line = Line::from(Span::styled(
                        (*name).to_string(),
                        Style::default().fg(t.hint).add_modifier(Modifier::BOLD),
                    ));
                    self.draw_line(frame, row_rect, line);
                }
                Item::Row(row) => {
                    let is_focused = Some(&row.id) == focused.as_ref();
                    self.draw_row(frame, row_rect, row, (is_focused, has_keyboard), columns);
                }
                Item::Gap => {}
            }
        }
        if page.below > 0 {
            cue(frame, y, crate::format::more(page.below));
        }
    }

    /// One row: the lead, the choice mark, the label, the description, and
    /// the value on the right; the focused row on `raised`. While its value
    /// is edited, the field follows the label and holds the cursor.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn draw_row(
        &self,
        frame: &mut Frame,
        rect: Rect,
        row: &Row,
        (focused, has_keyboard): (bool, bool),
        columns: Columns,
    ) {
        let t = theme();
        let width = rect.width as usize;
        let mut left = vec![if focused {
            Span::styled(
                format!(" {}", Glyph::Focus.marker()),
                Style::default().fg(t.accent),
            )
        } else {
            Span::raw(" ".repeat(LEAD))
        }];
        match row.kind {
            RowKind::Choice { chosen } => left.push(Glyph::choice(chosen).span()),
            _ if columns.marks => left.push(Span::raw("  ")),
            _ => {}
        }
        let label_colour = match row.kind {
            RowKind::Action { destructive: true } => t.err,
            _ if row.dormant => t.muted,
            _ => t.text,
        };
        let mut label_style = Style::default().fg(label_colour);
        if focused {
            label_style = label_style.add_modifier(Modifier::BOLD);
        }
        // A label wider than the column overflows it rather than being cut.
        let label_width = columns.label.max(display_width(&row.label)) + LABEL_GAP;
        left.extend(label_spans(row, label_width, label_style));

        let editing = match &self.step {
            // A secret's field shows a mask, one cell per character, unless
            // `ctrl+r` shows what was typed in this edit and the sheet still
            // has the keyboard (a question over it hides the text again).
            // The mask is one char per char, so the caret counts the same.
            SheetActivity::Editing {
                row: id,
                field,
                revealed,
            } if *id == row.id && row.secret && !(*revealed && has_keyboard) => {
                Some((MASK.repeat(field.chars().count()), field.caret()))
            }
            SheetActivity::Editing { row: id, field, .. } if *id == row.id => {
                Some((field.text().to_string(), field.caret()))
            }
            _ => None,
        };
        let line = if let Some((text, caret)) = editing {
            let lead = crate::ui_text::line_width(&Line::from(left.clone()));
            // The unit follows the cursor's cell, which stays free.
            let unit = if row.unit.is_empty() {
                String::new()
            } else {
                format!(" {}", row.unit)
            };
            let room = width.saturating_sub(lead + 1 + display_width(&unit));
            // The field scrolls to its caret: the cursor is always on screen.
            let (shown, column) = agent::field::window(&text, caret, room);
            let x = rect.x as usize + lead + column;
            left.push(Span::styled(
                shown,
                Style::default()
                    .fg(t.text)
                    .add_modifier(Modifier::UNDERLINED),
            ));
            if !unit.is_empty() {
                left.push(Span::styled(
                    format!(" {unit}"),
                    Style::default().fg(t.hint),
                ));
            }
            frame.set_cursor_position((
                u16::try_from(x).unwrap_or(u16::MAX).min(rect.right() - 1),
                rect.y,
            ));
            crate::ui_text::fit_line_to_width(Line::from(left), width)
        } else {
            // The lead, the mark and the label stay whole; a long value
            // loses its end to them.
            let keep = crate::ui_text::line_width(&Line::from(left.clone()));
            if !row.description.is_empty() {
                left.push(Span::styled(
                    row.description.clone(),
                    Style::default().fg(t.muted),
                ));
            }
            let mut right = value_spans(row);
            if let (RowKind::Value { value: Some(_), .. }, false) = (&row.kind, row.unit.is_empty())
            {
                right.push(Span::styled(
                    format!(" {}", row.unit),
                    Style::default().fg(t.hint),
                ));
            }
            if row.failed {
                right = right
                    .into_iter()
                    .map(|span| span.style(Style::default().fg(t.err)))
                    .collect();
            } else if row.dormant {
                right = right
                    .into_iter()
                    .map(|span| span.style(Style::default().fg(t.hint)))
                    .collect();
            }
            if !right.is_empty() {
                right.push(Span::raw(" "));
            }
            spread_fit(left, right, keep, width)
        };
        let mut paragraph = Paragraph::new(line);
        if focused {
            paragraph = paragraph.style(Style::default().bg(t.raised));
        }
        frame.render_widget(paragraph, rect);
    }

    /// The focused row's detail (the sheet's note when it has none); while a
    /// destructive action asks, its question.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn detail_line(&self) -> Line<'static> {
        let t = theme();
        if let SheetActivity::Confirming { row, .. } = &self.step {
            let Some(row) = self
                .list
                .rows()
                .iter()
                .find(|candidate| candidate.id == *row)
            else {
                return Line::default();
            };
            // A question that is whole sentences already (`Remove skill x?
            // Its folder is deleted.`) is said as it stands; a bare one gets
            // its `?`.
            let whole = row.question().ends_with(['.', '?']);
            let question = if whole {
                row.question().to_string()
            } else {
                format!("{}?", row.question())
            };
            let mut spans = vec![
                Glyph::Halted.span(),
                Span::styled(
                    question,
                    Style::default().fg(t.warn).add_modifier(Modifier::BOLD),
                ),
            ];
            // A question of its own names the row too (§9.11's card:
            // `⊘ Delete session 3fa2c1?  Turns end early`).
            // A row that says what stays true after the action says that instead.
            if !row.consequence.is_empty() {
                spans.push(Span::styled(
                    format!("  {}", row.consequence),
                    Style::default().fg(t.muted),
                ));
            } else if !whole && !row.question().ends_with(&row.label) {
                spans.push(Span::styled(
                    format!("  {}", row.label),
                    Style::default().fg(t.muted),
                ));
            }
            return Line::from(spans);
        }
        let detail = self
            .focused()
            .map(|row| row.detail.as_str())
            .filter(|detail| !detail.is_empty())
            .unwrap_or(&self.note);
        // An action that failed says why in `err` (`Test connection`).
        let colour = if self
            .focused()
            .is_some_and(|row| row.failed && matches!(row.kind, RowKind::Action { .. }))
        {
            t.err
        } else {
            t.hint
        };
        Line::from(Span::styled(
            detail.to_string(),
            Style::default().fg(colour),
        ))
    }
}

/// What a page of the list shows (design spec §9.12): the items from
/// `first`, `count` of them, with the rows hidden `above` and `below` them,
/// each a cue row (`… N above`, `… N more`) when there are any. The cues
/// count rows, not headings or blank rows, and are never focused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ListPage {
    pub(super) first: usize,
    pub(super) count: usize,
    pub(super) above: usize,
    pub(super) below: usize,
}

impl ListPage {
    /// The page of `rows` rows that keeps `items[at]` on screen. A list
    /// that fits has no cues; a scrolled one gives a row of its page to
    /// each cue it needs, unless that would leave it fewer than
    /// [`LEAST_CUED_ROWS`] rows: then the cues go before the rows (§7's
    /// rule for a short sheet). A scrolled page never starts on a blank
    /// row, which would stand under the rhythm's own: it starts on the
    /// heading after it.
    pub(super) fn of(items: &[Item<'_>], rows: usize, at: usize) -> Self {
        let total = items.len();
        let rows_in = |first: usize, end: usize| {
            items[first.min(total)..end.min(total)]
                .iter()
                .filter(|item| matches!(item, Item::Row(_)))
                .count()
        };
        if rows == 0 {
            return Self {
                first: 0,
                count: 0,
                above: 0,
                below: 0,
            };
        }
        let window = |count: usize| {
            let count = count.max(1);
            let mut first = crate::panels::scroll_offset(total, count, at);
            if first > 0 && items.get(first) == Some(&Item::Gap) {
                first += 1;
            }
            // Scrolled past nothing but a heading, the page starts at the
            // top instead, while that keeps the focused row on it.
            if rows_in(0, first) == 0 && at < count {
                first = 0;
            }
            let end = (first + count).min(total);
            Self {
                first,
                count: end - first,
                above: rows_in(0, first),
                below: rows_in(end, total),
            }
        };
        if total <= rows {
            return window(rows);
        }
        // Each cue takes a row of the page, so the page is refitted with
        // the cues it turns out to need; the fit settles within three
        // passes (a cue a narrower window needs, a wider one needs too).
        let mut cues = (false, false);
        let mut page = window(rows);
        for _ in 0..3 {
            let needed = (page.above > 0, page.below > 0);
            if needed == cues {
                break;
            }
            cues = needed;
            page = window(rows.saturating_sub(usize::from(cues.0) + usize::from(cues.1)));
        }
        if rows_in(page.first, page.first + page.count) < LEAST_CUED_ROWS {
            return Self {
                above: 0,
                below: 0,
                ..window(rows)
            };
        }
        page
    }
}

/// The widths every row lines up on.
#[derive(Clone, Copy, Debug)]
struct Columns {
    /// The widest label, at most [`MAX_LABEL`].
    label: usize,
    /// Some row is a choice, so every row keeps the mark's two cells.
    marks: bool,
}

impl Columns {
    /// Taken over every row, not only those the filter keeps, so the
    /// columns hold still while the filter narrows the list.
    fn of(rows: &[Row]) -> Self {
        Self {
            label: rows
                .iter()
                .map(|row| display_width(&row.label))
                .max()
                .unwrap_or(0)
                .min(MAX_LABEL),
            marks: rows
                .iter()
                .any(|row| matches!(row.kind, RowKind::Choice { .. })),
        }
    }
}

/// A row's label padded to `width`: its [lead](Row::lead) in `muted`, the
/// characters a query [matched](Row::hits) bold, the rest in `style`.
fn label_spans(row: &Row, width: usize, style: Style) -> Vec<Span<'static>> {
    let padded = crate::panels::pad(&row.label, width);
    if row.hits.is_empty() && row.lead == 0 {
        return vec![Span::styled(padded, style)];
    }
    let muted = style.fg(theme().muted);
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut run = String::new();
    let mut run_style = style;
    for (at, ch) in padded.chars().enumerate() {
        let mut ch_style = if at < row.lead { muted } else { style };
        if row.hits.contains(&at) {
            ch_style = ch_style.add_modifier(Modifier::BOLD);
        }
        if ch_style != run_style && !run.is_empty() {
            spans.push(Span::styled(std::mem::take(&mut run), run_style));
        }
        run_style = ch_style;
        run.push(ch);
    }
    if !run.is_empty() {
        spans.push(Span::styled(run, run_style));
    }
    spans
}

/// A row's value column (§9.12).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn value_spans(row: &Row) -> Vec<Span<'static>> {
    let t = theme();
    let text = Style::default().fg(t.text);
    let hint = Style::default().fg(t.hint);
    match &row.kind {
        RowKind::Choice { .. } if row.aside.is_empty() => Vec::new(),
        RowKind::Choice { .. } => vec![Span::styled(row.aside.clone(), hint)],
        // An action that is running says so in the value column (`testing…`).
        RowKind::Action { .. } if row.aside.is_empty() => Vec::new(),
        RowKind::Action { .. } => vec![Span::styled(row.aside.clone(), hint)],
        RowKind::Toggle { on: true } => vec![Span::styled("on", Style::default().fg(t.ok))],
        RowKind::Toggle { on: false } => vec![Span::styled("off", hint)],
        RowKind::Value {
            value: Some(value), ..
        } => vec![Span::styled(value.clone(), text)],
        RowKind::Value { value: None, unset } => vec![Span::styled(unset.clone(), hint)],
        RowKind::Link { value } => vec![
            Span::styled(value.clone(), if row.quiet { hint } else { text }),
            Span::raw(" "),
            Span::styled(Glyph::Folded.as_str(), hint),
        ],
        RowKind::Locked => vec![Span::styled("locked", hint.add_modifier(Modifier::ITALIC))],
    }
}

/// `left`, then `right` flush with the right edge, when both fit in
/// `width` with a cell between them.
fn spread(
    left: Vec<Span<'static>>,
    right: Vec<Span<'static>>,
    width: usize,
) -> Option<Line<'static>> {
    let left_width = crate::ui_text::line_width(&Line::from(left.clone()));
    let right_width = crate::ui_text::line_width(&Line::from(right.clone()));
    let gap = usize::from(!right.is_empty());
    if left_width + gap + right_width > width {
        return None;
    }
    let mut spans = left;
    spans.push(Span::raw(" ".repeat(width - left_width - right_width)));
    spans.extend(right);
    Some(Line::from(spans))
}

/// Like [`spread`], but the value on the right gives up its end so the first
/// `keep` cells of the left stay whole, then the rest of the left gives up
/// its end so the value shows. `right` ends with its padding space.
fn spread_fit(
    left: Vec<Span<'static>>,
    mut right: Vec<Span<'static>>,
    keep: usize,
    width: usize,
) -> Line<'static> {
    let pad = right.pop();
    let room = width.saturating_sub(keep + 1 + usize::from(pad.is_some()));
    let mut right = crate::ui_text::fit_line_to_width(Line::from(right), room).spans;
    right.extend(pad);
    let right_width = crate::ui_text::line_width(&Line::from(right.clone()));
    let left_room = width.saturating_sub(right_width + usize::from(!right.is_empty()));
    let left = crate::ui_text::fit_line_to_width(Line::from(left), left_room).spans;
    spread(left, right.clone(), width)
        .unwrap_or_else(|| crate::ui_text::fit_line_to_width(Line::from(right), width))
}
