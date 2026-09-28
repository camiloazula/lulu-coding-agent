//! Shared panel layout and rendering primitives.

use ratatui::{
    layout::{Constraint, Direction, Layout, Rect},
    style::Style,
    text::{Line, Span},
    widgets::Paragraph,
};

use crate::runtime::terminal::Frame;

use crate::keymap::{Action, Binding, Key, Keymap};
use crate::theme::theme;

/// Left inset for panel content that does not carry a selection-arrow slot:
/// tabs, summaries, read-only prose, empty states, and footer hints. Selectable
/// rows deliberately use the full panel width so `→` occupies column zero.
pub(crate) const PANEL_CONTENT_GUTTER: u16 = 2;

/// Inset non-selectable panel content while preserving the original right edge.
pub(crate) fn inset_panel_content(area: Rect) -> Rect {
    let gutter = PANEL_CONTENT_GUTTER.min(area.width);
    Rect::new(
        area.x.saturating_add(gutter),
        area.y,
        area.width.saturating_sub(gutter),
        area.height,
    )
}

/// Move through a panel's rows. Panels keep `home` / `end` until they move
/// onto the sheet (roadmap PR 6), so their hint row shows them.
pub(crate) const MOVE: Binding =
    Binding::new(&[Key::UP, Key::DOWN, Key::HOME, Key::END], Action::Move);
/// Close a panel: `esc`, and `←` in panels without sections.
pub(crate) const CLOSE: Binding = Binding::new(&[Key::ESC, Key::LEFT], Action::Close);
/// Close a panel whose `←` switches section.
pub(crate) const CLOSE_ESC: Binding = Binding::new(&[Key::ESC], Action::Close);
/// Back from a panel's sub-screen to its list.
pub(crate) const BACK: Binding = Binding::new(&[Key::ESC, Key::LEFT], Action::Back);
/// `enter` and `space` both use the focused row in today's panels.
pub(crate) const USE_ROW: &[Key] = &[Key::ENTER, Key::SPACE];

/// The choose-one panels (permissions, effort, profile): use the focused
/// option for this session, or `s` to also save it as the default (the
/// sheet's `ctrl+s` replaces `s` in roadmap PR 6).
pub(crate) fn choose_one_keymap() -> Keymap {
    Keymap::sheet(vec![
        MOVE,
        Binding::new(USE_ROW, Action::UseForSession),
        Binding::new(const { &[Key::char('s')] }, Action::SaveDefault),
        CLOSE,
    ])
}

/// Layout helper: split the panel area into `[body, hints]` without adding a
/// horizontal gutter. Selection arrows occupy the first panel column and each
/// row owns only its structural indentation. The bordered header was removed —
/// panels are identified by the slash command that opened them, no need for an
/// in-frame title. Hint slot is 2 rows: a blank separator row above the actual
/// hint line.
pub(crate) fn split_panel(area: Rect) -> (Rect, Rect) {
    let chunks = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(1),    // body
            Constraint::Length(2), // blank + hint row
        ])
        .split(area);
    (chunks[0], chunks[1])
}

/// Index of the first visible row in a windowed list, chosen so that
/// `selected` stays in view (centered when there's room above and below).
/// `total` is the item count, `page` the number of visible rows. Returns 0
/// when everything fits or the inputs are degenerate.
pub(crate) fn scroll_offset(total: usize, page: usize, selected: usize) -> usize {
    if page == 0 || total <= page {
        return 0;
    }
    let half = page / 2;
    if selected < half {
        0
    } else if selected >= total - half {
        total - page
    } else {
        selected - half
    }
}
/// The focused-row marker (`›`, spec §5). Every list in the TUI (panels,
/// the slash palette, the file picker) draws its selection with this;
/// unselected rows get [`SELECTION_GUTTER`] so columns line up.
pub(crate) const SELECTION_MARK: &str = crate::glyph::Glyph::Focus.marker();
/// Two cells of gutter matching [`SELECTION_MARK`]'s width.
pub(crate) const SELECTION_GUTTER: &str = "  ";

/// The selection-marker span for a list row: [`SELECTION_MARK`] when
/// selected, the gutter otherwise, styled in the accent color.
pub(crate) fn prefix_span(is_sel: bool) -> Span<'static> {
    Span::styled(
        if is_sel {
            SELECTION_MARK
        } else {
            SELECTION_GUTTER
        },
        Style::default().fg(theme().accent),
    )
}
/// Render pre-built panel rows with consistent, cell-aware overflow handling.
pub(crate) fn render_panel_lines(frame: &mut Frame, area: Rect, lines: Vec<Line<'static>>) {
    let lines = lines
        .into_iter()
        .map(|line| crate::ui_text::fit_line_to_width(line, area.width as usize))
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(lines), area);
}

/// Render a TableList-style scrollable selectable list. Returns (visible, offset).
pub(crate) fn render_table_list<F>(
    frame: &mut Frame,
    area: Rect,
    items: usize,
    selected: usize,
    mut render_row: F,
) where
    F: FnMut(usize, bool) -> Line<'static>,
{
    let page = area.height as usize;
    if items == 0 || page == 0 {
        let para = Paragraph::new(Line::from(Span::styled(
            "(nothing to show)",
            Style::default().fg(theme().hint),
        )));
        frame.render_widget(para, inset_panel_content(area));
        return;
    }
    let offset = scroll_offset(items, page, selected);
    let mut lines: Vec<Line<'static>> = Vec::new();
    for i in 0..page.min(items - offset) {
        let real = offset + i;
        let sel = real == selected;
        lines.push(crate::ui_text::fit_line_to_width(
            render_row(real, sel),
            area.width as usize,
        ));
    }
    frame.render_widget(Paragraph::new(lines), area);
}
