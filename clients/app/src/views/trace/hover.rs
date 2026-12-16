//! The caption on the plane: which one shows, what the pointer rests on and
//! the wait before its caption shows, whether the pointer put it up, and how
//! tall it was drawn.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::Task;

use super::CaptionTarget;

/// The caption shown and the pointer's rest that brings one.
pub(super) struct Hover {
    /// The caption shown, on a node or a turn's block.
    caption: Option<CaptionTarget>,
    /// What the pointer rests on, and the wait before its caption shows.
    hovered: Option<CaptionTarget>,
    wait: Option<Task<()>>,
    /// The caption was put up by the pointer resting on its node: only the
    /// pointer leaving puts that one away (a key, or a search hit, put up
    /// the others).
    by_pointer: bool,
    /// How tall the caption was drawn, and for what: what it is held in
    /// the plane by.
    caption_h: Rc<Cell<Option<(CaptionTarget, f32)>>>,
}

impl Hover {
    /// No caption, and the pointer on nothing.
    pub(super) fn new() -> Self {
        Self {
            caption: None,
            hovered: None,
            wait: None,
            by_pointer: false,
            caption_h: Rc::new(Cell::new(None)),
        }
    }

    /// The caption shown, if any.
    pub(super) const fn caption(&self) -> Option<CaptionTarget> {
        self.caption
    }

    /// The caption goes (a press, a pan, a zoom), and the wait for one.
    pub(super) fn hide(&mut self) {
        self.caption = None;
        self.wait = None;
        // What the pointer rests on is heard again from its next move: a
        // node unmounted (culled, the view changed) never says it was left.
        self.hovered = None;
    }

    /// Put up the caption of `target` now, by the pointer or not.
    pub(super) fn put(&mut self, target: CaptionTarget, by_pointer: bool) {
        self.wait = None;
        self.caption = Some(target);
        self.by_pointer = by_pointer;
    }

    /// The pointer came onto `target`: whether it was not on it already.
    pub(super) fn point_at(&mut self, target: CaptionTarget) -> bool {
        if self.hovered == Some(target) {
            return false;
        }
        self.hovered = Some(target);
        true
    }

    /// Whether the pointer rests on `target`.
    pub(super) fn is_on(&self, target: CaptionTarget) -> bool {
        self.hovered == Some(target)
    }

    /// The wait before the caption of what the pointer rests on shows.
    pub(super) fn wait(&mut self, wait: Task<()>) {
        self.wait = Some(wait);
    }

    /// The pointer left `target`: only a caption the pointer put up goes
    /// with it. Whether a caption went.
    pub(super) fn leave(&mut self, target: CaptionTarget) -> bool {
        if self.hovered != Some(target) {
            return false;
        }
        self.hovered = None;
        self.wait = None;
        // Only a caption the pointer put up goes with it: gpui says a
        // resting pointer left after any key, and a caption a key or a
        // search hit put up must stay.
        if self.caption == Some(target) && self.by_pointer {
            self.caption = None;
            return true;
        }
        false
    }

    /// How tall the caption was last drawn, and for what.
    pub(super) fn measured(&self) -> Option<(CaptionTarget, f32)> {
        self.caption_h.get()
    }

    /// Where a caption drawn writes how tall it is.
    pub(super) fn measure(&self) -> Rc<Cell<Option<(CaptionTarget, f32)>>> {
        self.caption_h.clone()
    }
}
