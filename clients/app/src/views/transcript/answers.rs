//! The answers the transcript draws. A long one has a view its Markdown is
//! parsed and drawn in, kept while its row is out of sight: one the library
//! makes as a row is drawn is dropped with the row, and a long text is parsed
//! off the window's thread, so the row was laid out empty again, the list
//! kept that height, and the reader was thrown elsewhere. A short one is
//! parsed as its row is drawn, so it needs none, and a session is not parsed
//! whole as it opens.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::component::text::TextViewState;
use gpui_kit::{AppContext as _, Context, Entity, Subscription};

use super::prose::Linked;
use crate::views::SessionView;

/// The longest text the library parses as it is set: its private
/// `MAX_SYNC_FULL_REPLACE_BYTES`. A smaller value here is safe (a view is
/// kept that need not be); a larger one lays answers out empty again, and the
/// list jumps.
const PARSED_AT_ONCE: usize = 4 * 1024;

/// One answer of the transcript.
#[derive(Clone)]
pub(super) struct DrawnAnswer {
    /// The stamp of the block's text it was made from.
    pub stamp: u64,
    pub linked: Linked,
    /// Its view, once its linked text has been longer than
    /// [`PARSED_AT_ONCE`].
    pub kept: Option<KeptView>,
}

/// An answer's linked text as Markdown, parsed, and kept.
#[derive(Clone)]
pub(super) struct KeptView {
    pub view: Entity<TextViewState>,
    /// Whether `view` holds a parse of its text: it has no height until then.
    parsed: Rc<Cell<bool>>,
    /// Watches `view` for a parse that lands.
    _watch: Rc<Subscription>,
}

impl DrawnAnswer {
    /// The answer at block `block` of turn `turn`. A long one starts parsing
    /// now, before its row is drawn.
    pub(super) fn new(
        turn: usize,
        block: usize,
        stamp: u64,
        linked: Linked,
        cx: &mut Context<SessionView>,
    ) -> Self {
        let kept = (linked.text.len() > PARSED_AT_ONCE)
            .then(|| KeptView::new(turn, block, &linked.text, cx));
        Self {
            stamp,
            linked,
            kept,
        }
    }

    /// The block's text changed, as a streamed one does: give a kept view the
    /// new one, keeping what it shows until that is parsed. One that grows
    /// long here gets its view made of the short text it showed, parsed at
    /// once, so that no frame is empty while the new one is parsed.
    pub(super) fn set_text(
        &mut self,
        turn: usize,
        block: usize,
        stamp: u64,
        linked: Linked,
        cx: &mut Context<SessionView>,
    ) {
        if self.kept.is_none() && linked.text.len() > PARSED_AT_ONCE {
            self.kept = Some(KeptView::new(turn, block, &self.linked.text, cx));
        }
        if let Some(kept) = &self.kept {
            kept.view
                .update(cx, |view, cx| view.set_text(&linked.text, cx));
        }
        self.stamp = stamp;
        self.linked = linked;
    }
}

impl KeptView {
    /// Whether no parse has landed in the view yet, so that it shows nothing.
    pub(super) fn awaits_parse(&self) -> bool {
        !self.parsed.get()
    }

    /// A view of `text` for the answer at block `block` of turn `turn`: its
    /// row is measured again whenever a parse of its text lands.
    fn new(turn: usize, block: usize, text: &str, cx: &mut Context<SessionView>) -> Self {
        let view = cx.new(|cx| TextViewState::markdown(text, cx));
        let parsed = Rc::new(Cell::new(text.len() <= PARSED_AT_ONCE));
        let landed = parsed.clone();
        let mut rendered = view.read(cx).rendered_text();
        let watch = cx.observe(&view, move |session_view, view, cx| {
            // A selection dragged over the answer notifies too: only text
            // newly parsed changes a height.
            let now = view.read(cx).rendered_text();
            if now != rendered {
                rendered = now;
                landed.set(true);
                session_view.transcript.remeasure_answer(turn, block, cx);
            }
        });
        Self {
            view,
            parsed,
            _watch: Rc::new(watch),
        }
    }
}
