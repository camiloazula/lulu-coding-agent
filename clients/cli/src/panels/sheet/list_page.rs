//! A page of a sheet's list: which items it shows and the cues for the
//! rows it hides (§9.12), and the one scroller.

use super::Item;

/// The fewest rows of its list a scrolled page shows beside its cues
/// (design spec §9.12); short of them the cues go before the rows do.
const LEAST_CUED_ROWS: usize = 3;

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
            let mut first = scroll_offset(total, count, at);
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

/// Index of the first visible row in a windowed list, chosen so that
/// `selected` stays in view (centered when there's room above and below).
/// `total` is the item count, `page` the number of visible rows. Returns 0
/// when everything fits or the inputs are degenerate.
pub(super) fn scroll_offset(total: usize, page: usize, selected: usize) -> usize {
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
