//! What the search aims at on a page, and what a page records as it draws:
//! the parts it can take you to, where each was laid out, and the mark on
//! the one aimed at.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::{
    px, Bounds, Div, ElementId, IntoElement, ParentElement as _, Pixels, ScrollHandle, Stateful,
    Styled as _,
};

use crate::theme::Tokens;

/// What a page draws that the search can take you to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PagePart {
    Heading,
    Field,
    Row,
    Choice,
}

/// One heading, field, row or choice a page drew, with the id it gave it and
/// the words it shows for it (a choice's label, a heading's text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrawnPart {
    pub part: PagePart,
    pub id: ElementId,
    pub label: String,
}

/// What the page being drawn is told, for the length of the draw.
#[derive(Default)]
struct Drawing {
    /// The element a search sent the person to.
    aim: Option<SearchAim>,
    /// Where a test collects what the page drew.
    drawn: Option<Vec<DrawnPart>>,
}

thread_local! {
    static DRAWING: RefCell<Drawing> = RefCell::new(Drawing::default());
}

/// The element a search sent the person to: marked while the page draws it,
/// and the place it was laid out, which [`Self::reveal`] scrolls into view.
#[derive(Clone)]
pub struct SearchAim {
    id: ElementId,
    bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
}

/// How far a page's scroll keeps an element from its edge when it brings it
/// into view.
const REVEAL_MARGIN: f32 = 16.;
/// How far a marked element reaches left of its words, so the mark does not
/// move them: its 2 px bar and the padding after it.
const MARK_BLEED: f32 = 8.;
/// The width of the mark's bar.
const MARK_BAR: f32 = 2.;

impl SearchAim {
    #[must_use]
    pub fn new(id: ElementId) -> Self {
        Self {
            id,
            bounds: Rc::default(),
        }
    }

    /// Where the element was laid out in the last frame that drew it; `None`
    /// when that frame did not draw it.
    #[must_use]
    pub fn bounds(&self) -> Option<Bounds<Pixels>> {
        self.bounds.get()
    }

    /// Forget where the element was: the page about to be drawn says it again
    /// if it draws the element.
    pub fn forget(&self) {
        self.bounds.set(None);
    }

    /// Both are the one aim (a clone of it), not two aims at the same id.
    #[must_use]
    pub fn same(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.bounds, &other.bounds)
    }

    /// A child that fills the element and tells where it was laid out.
    fn sense(&self) -> impl IntoElement {
        let bounds = self.bounds.clone();
        gpui_kit::canvas(move |at, _, _| bounds.set(Some(at)), |_, (), _, _| {})
            .absolute()
            .size_full()
    }

    /// Scroll `page` the least it takes to show the element, with a margin
    /// round it; one taller than the page shows its top. Nothing moves when
    /// it is not laid out.
    pub fn reveal(&self, page: &ScrollHandle) {
        let Some(target) = self.bounds.get() else {
            return;
        };
        let (view, margin) = (page.bounds(), px(REVEAL_MARGIN));
        let mut offset = page.offset();
        if target.size.height > view.size.height - margin * 2. || target.top() < view.top() + margin
        {
            offset.y += view.top() + margin - target.top();
        } else if target.bottom() > view.bottom() - margin {
            offset.y -= target.bottom() - (view.bottom() - margin);
        }
        offset.y = offset.y.min(px(0.)).max(-page.max_offset().y);
        page.set_offset(offset);
    }
}

/// Draw with `aim` the element a search sent the person to: the heading, field,
/// row or choice with its id is marked and reports where it sits.
pub fn aiming<R>(aim: Option<&SearchAim>, draw: impl FnOnce() -> R) -> R {
    let before = DRAWING.with(|drawing| drawing.borrow_mut().aim.take());
    DRAWING.with(|drawing| drawing.borrow_mut().aim = aim.cloned());
    let drawn = draw();
    DRAWING.with(|drawing| drawing.borrow_mut().aim = before);
    drawn
}

/// Run `draw` and say which headings, fields, rows and choices it drew: for
/// the test that keeps the search's index in step with the pages.
pub fn recording<R>(draw: impl FnOnce() -> R) -> (R, Vec<DrawnPart>) {
    let before = DRAWING.with(|drawing| drawing.borrow_mut().drawn.replace(Vec::new()));
    let result = draw();
    let drawn = DRAWING.with(|drawing| std::mem::replace(&mut drawing.borrow_mut().drawn, before));
    (result, drawn.unwrap_or_default())
}

/// A part of a page, on its way into the tree: told to the test that records,
/// and, when a search aimed at it, given the sensor and (for a heading, a
/// field or a row) the mark, a bar of `accent` at its left. A choice is not marked: it is chosen or hovered
/// already.
pub(in crate::views::settings) fn reach(
    element: Stateful<Div>,
    id: &ElementId,
    part: PagePart,
    label: &str,
    tokens: &Tokens,
) -> Stateful<Div> {
    let aim = DRAWING.with(|drawing| {
        let mut drawing = drawing.borrow_mut();
        if let Some(list) = drawing.drawn.as_mut() {
            list.push(DrawnPart {
                part,
                id: id.clone(),
                label: label.to_string(),
            });
        }
        drawing.aim.clone().filter(|aim| aim.id == *id)
    });
    let Some(aim) = aim else {
        return element;
    };
    let element = element.relative().child(aim.sense());
    if part == PagePart::Choice {
        return element;
    }
    // A bar of `accent` at the left and no fill, as the sidebar's current row
    // has: a fill would swallow a switch's off track, which is a dark grey.
    element
        .border_l_2()
        .border_color(tokens.accent)
        .ml(px(-MARK_BLEED))
        .pl(px(MARK_BLEED - MARK_BAR))
}

/// The id of the heading `text`, as the index names it.
#[must_use]
pub fn heading_id(text: &str) -> ElementId {
    (ElementId::from("heading"), text.to_string()).into()
}

/// Where a box was last drawn, set by its own draw: what a press is measured
/// against.
pub type Reach = Rc<Cell<Option<Bounds<Pixels>>>>;
