//! What a session on its way takes from the empty session it replaces
//! (`app.md` §9.16): the carries the open sessions hold until each new
//! session is there.

use std::collections::HashMap;

use super::starting::Carry;
use super::StartingAgent;

/// What each session on its way takes, by the marker of its start: a part
/// of the open sessions.
#[derive(Default)]
pub(super) struct Carries {
    held: HashMap<StartingAgent, Carry>,
}

impl Carries {
    /// The session on its way for `marker` takes `carry` from the empty
    /// session it replaces, unless it has one already.
    pub(super) fn carry(&mut self, marker: StartingAgent, carry: Carry) {
        self.held.entry(marker).or_insert(carry);
    }

    /// What the session on its way for `marker` takes, once.
    pub(super) fn take_carry(&mut self, marker: &StartingAgent) -> Option<Carry> {
        self.held.remove(marker)
    }

    /// What the sessions on their way take.
    pub(super) fn carries(&self) -> impl Iterator<Item = &Carry> {
        self.held.values()
    }
}
