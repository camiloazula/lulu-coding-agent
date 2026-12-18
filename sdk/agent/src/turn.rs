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
//! - [`Transcript::begin`] opens a turn with the person's message and
//!   [`Transcript::turns`] groups the blocks under it, with what a done turn
//!   says of itself and where its work ends and its answer begins
//!   ([`TurnView`], [`work_end`]), and whether a finished turn's work folds
//!   to one row ([`folds_work`]);
//! - [`Transcript::deny`] settles a denied call and the calls it stops;
//! - [`steps`] holds what a step is beyond its words and the fold rule;
//! - [`job`] ties a `wait` or a `stop` step to the `bash` step that started
//!   the job it is about;
//! - [`detail`] holds what the detail view shows of a step: which steps exist,
//!   what a step opens on, stepping, search and copy;
//! - [`saved_turn`] reads a saved transcript into turns, your words apart from
//!   the images and `!cmd` runs saved with them;
//! - [`Transcript::trace`] reads the turns as a graph of typed nodes with
//!   their times and the cells they sit in ([`trace`]).
//!
//! Nothing here draws: a block has no colour, glyph, width or key. The words
//! a block says come from [`crate::present`]. How a frontend takes blocks
//! (prints them as they settle, sends them, draws them all) is its own;
//! [`Transcript::pending`] and [`Transcript::taken`] are the hand-over.

mod activity;
mod block;
pub mod detail;
pub mod diff;
mod draft;
pub mod job;
mod phase;
mod release;
mod step_calls;
pub mod steps;
pub mod trace;
mod turn_view;
mod turns;

pub mod saved_turn;
mod transcript;
// `saved_turn` by the name it had before, kept for one release.
pub use saved_turn as saved;

#[cfg(test)]
mod tests;

pub use activity::{Activity, Signal, Signaller, TurnStop, FAILED_FOR};
pub use block::{Block, Failure, Progress, Redo, Tally, ToolStatus, UnfinishedStep};
pub use draft::ReplySoFar;
pub use phase::Phase;
pub use release::TakenBlock;
pub use step_calls::{status_of, Started, Unstarted};
pub use steps::{Verb, FOLD_AT, LOCAL_RUN};
pub use transcript::{Applied, Live, Transcript, UserMessage};
pub use turn_view::{
    first_sentence, folds_work, work_end, work_start, Standing, TurnView, WORK_FOLDS_AT,
};
