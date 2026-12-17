//! The calls of the turn's steps as the reducer follows them: started,
//! announced by a permission request, settled without their own end, renamed
//! by a question or a rewrite, and what their work has come to. (What a step
//! is beyond its calls, its words and its fold, is `steps.rs`'s.)

use std::collections::{HashMap, HashSet};

use model::ToolLabel;
use serde_json::Value;

use super::{Started, Tally, Unstarted};

/// The turn's calls, by call id, and the work they have done.
#[derive(Debug, Default)]
pub(super) struct StepCalls {
    pub(super) started: HashMap<String, Started>,
    /// Calls announced by their permission request whose start has not come.
    pub(super) announced: HashMap<String, Unstarted>,
    pub(super) settled: HashSet<String>,
    /// What the turn's work has come to so far, counted as its steps settle:
    /// the footer says it ([`super::Block::Stats`]).
    pub(super) work: Tally,
    /// The model's own label and arguments of a started call a question or
    /// a rewrite renamed, until a rewrite says a hook changed them.
    pub(super) models_own: HashMap<String, (ToolLabel, Value)>,
}
