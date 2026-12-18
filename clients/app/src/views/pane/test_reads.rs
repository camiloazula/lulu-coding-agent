//! What a pin reads of the pane's state: the step drawn, the fields made,
//! the reads kept, the searches' places and words, and where the keyboard is.

use gpui_kit::{App, Window};

use super::{Pane, StepKey};

impl Pane {
    /// The step or page drawn, by its key, its block and its page's view:
    /// what a frame writes, for a pin.
    pub(in crate::views) fn drawn_at(
        &self,
    ) -> Option<(StepKey, usize, Option<agent::turn::trace::PageTab>)> {
        self.drawn
            .as_ref()
            .map(|drawn| (drawn.key.clone(), drawn.block, drawn.tab))
    }

    /// Which of the toolbars' fields were made: the Steps search, the
    /// Changes filter and the Files search.
    pub(in crate::views) fn fields_made(&self) -> [bool; 3] {
        [
            self.find.is_some(),
            self.filter.is_some(),
            self.files.find().is_some(),
        ]
    }

    /// The turns the page reads keep, each with the address of its read.
    pub(in crate::views) fn traced(&self) -> Vec<(usize, usize)> {
        self.pages.traced()
    }

    /// How far the front file is in bringing its line into view.
    pub(in crate::views) fn file_reveal(&self) -> Option<String> {
        self.files.front_reveal()
    }

    /// What the commit dialog says is wrong, when it is open and says so.
    pub(in crate::views) fn commit_error(&self) -> Option<String> {
        self.changes.commit()?.error.clone()
    }

    /// The Steps search: the line it brings into view and the occurrence
    /// it is on.
    pub(in crate::views) fn found(&self) -> (Option<usize>, Option<usize>) {
        (
            self.reveal,
            self.find.as_ref().map(|find| find.search.current),
        )
    }

    /// The words the Steps search holds, when its field is made.
    pub(in crate::views) fn search_words(&self, cx: &App) -> Option<String> {
        self.find
            .as_ref()
            .map(|find| find.input.read(cx).value().to_string())
    }

    /// Whether the keyboard is in the pane itself, not in a field of it.
    pub(in crate::views) fn focused(&self, window: &Window) -> bool {
        self.focus.is_focused(window)
    }
}
