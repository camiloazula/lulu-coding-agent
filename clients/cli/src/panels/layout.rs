//! The one scroller, and the focused-row marker every list draws.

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

/// The focused-row marker (`›`, spec §5). The slash palette and the file
/// picker draw their selection with this (the sheet with its own lead);
/// unselected rows get [`SELECTION_GUTTER`] so columns line up.
pub(crate) const SELECTION_MARK: &str = crate::glyph::Glyph::Focus.marker();
/// Two cells of gutter matching [`SELECTION_MARK`]'s width.
pub(crate) const SELECTION_GUTTER: &str = "  ";
