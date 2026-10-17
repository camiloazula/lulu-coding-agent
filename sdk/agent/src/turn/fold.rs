//! Folding reads and searches (design spec §9.6): [`super::FOLD_AT`] or more
//! in a row are one [`Block::Steps`].
//!
//! A consumer that cannot redraw what it printed does not take a settled read
//! at once: it waits in [`Transcript::held`], where the run may still add to
//! it (the turn is running and nothing else has started, or the step running
//! now has the same verb). Anything else releases the run: three or more as
//! one fold, fewer one block each. A consumer that can redraw folds a whole
//! transcript at once with [`super::steps::fold_runs`].

use super::steps::{self, Verb};
use super::{Block, Transcript};

impl Transcript {
    /// The blocks to take now, in order: `blocks` with each settled read or
    /// search moved into the held run, and the run itself once it has ended.
    pub fn fold_settle(&mut self, blocks: Vec<Block>) -> Vec<Block> {
        let mut out = Vec::new();
        for block in blocks {
            match steps::fold_verb(&block) {
                Some(verb) if self.held_verb().is_none_or(|held| held == verb) => {
                    self.held_steps.push(block);
                }
                Some(_) => {
                    self.release_held(&mut out);
                    self.held_steps.push(block);
                }
                None => {
                    self.release_held(&mut out);
                    out.push(block);
                }
            }
        }
        if !self.may_grow() {
            self.release_held(&mut out);
        }
        out
    }

    /// The held run as it reads now: folded once it is long enough.
    #[must_use]
    pub fn held_view(&self) -> Vec<Block> {
        steps::fold(self.held_steps.clone())
    }

    fn held_verb(&self) -> Option<Verb> {
        self.held_steps.first().and_then(steps::fold_verb)
    }

    /// Whether the next thing the run does can still join the held run.
    fn may_grow(&self) -> bool {
        let Some(verb) = self.held_verb() else {
            return false;
        };
        self.live.streaming
            && match &self.active_block {
                None => true,
                Some(Block::ToolCall { name, status, .. })
                    if *status == super::ToolStatus::Running =>
                {
                    Verb::of(name) == Some(verb)
                }
                Some(_) => false,
            }
    }

    fn release_held(&mut self, out: &mut Vec<Block>) {
        out.extend(steps::fold(std::mem::take(&mut self.held_steps)));
    }
}
