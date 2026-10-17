//! The turn reducer: [`AgentEvent`]s in, a transcript out.
//!
//! Every frontend shows a turn the same way (see `docs/design/frontends.md`),
//! so the rules that decide what a turn is live here once, and a frontend
//! only draws, or sends, what the [`Transcript`] holds:
//!
//! - [`Transcript::apply`] folds an event into blocks ([`Block`]: the
//!   person's message, thoughts, answer text, rejected drafts, steps with
//!   their state and meta, notices, the footer and the problems), the live
//!   [`Phase`], the token and context gauges and the way forward a problem
//!   offers ([`Redo`]);
//! - [`Transcript::deny`] settles a denied call and the calls it stops;
//! - [`steps`] holds what a step is beyond its words and the fold rule.
//!
//! Nothing here draws: a block has no colour, glyph, width or key. The words
//! a block says come from [`crate::present`]. How a frontend takes blocks
//! (prints them as they settle, sends them, draws them all) is its own;
//! [`Transcript::pending`] and [`Transcript::taken`] are the hand-over.

mod block;
mod draft;
mod fold;
mod phase;
mod release;
pub mod steps;

mod transcript;

#[cfg(test)]
mod tests;

pub use block::{Block, Cell, Failure, Redo, ToolStatus};
pub use phase::Phase;
pub use release::take_narration;
pub use steps::{Verb, FOLD_AT, LOCAL_RUN};
pub use transcript::{status_of, Applied, Live, Started, Transcript, Unstarted};
