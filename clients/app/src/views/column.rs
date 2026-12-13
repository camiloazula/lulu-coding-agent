//! The reading column (`app.md` §15, "The column"): the measure the
//! transcript, the live area and the composer share, and its side margin.

use gpui_kit::{div, px, IntoElement, ParentElement as _, Styled as _};

use super::empty;

/// The side margin of the centre column: the composer's box sits this far
/// from the column's edges, and the transcript's rows this far from its left
/// edge (at its right they keep the turn rail's gutter, `app.md` §7).
pub(super) const COLUMN_MARGIN: f32 = 16.;
/// The most the reading column spans, centred: the transcript, the live area
/// and the composer share it (`app.md` §15, "The column"). It is the welcome's
/// block ([`empty::WIDTH`]), so the composer keeps its width when the first
/// message is sent. In a centre column narrower than it plus its margins
/// nothing is capped.
pub(super) const MEASURE: f32 = empty::WIDTH;

/// How far the reading column's left edge is from the centre column's, in a
/// centre column `column` wide: the margin, or what centres [`MEASURE`].
/// The composer and the live area take the same (`centred`), so the three
/// start on one line at every width.
pub(super) fn column_side(column: f32) -> f32 {
    COLUMN_MARGIN.max((column - MEASURE) / 2.)
}

/// `inner`, which has the column's margins in its own padding, held to the
/// measure and centred in the centre column (the composer and the live area:
/// `column_side` is where the transcript's rows start).
pub(super) fn centred(inner: impl IntoElement) -> gpui_kit::Div {
    div().w_full().flex().justify_center().child(
        div()
            .w_full()
            .max_w(px(MEASURE + 2. * COLUMN_MARGIN))
            .child(inner),
    )
}
