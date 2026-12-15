//! A step, or a page of the Trace view, by something that does not change as
//! the conversation grows: what the pane shows, and what the walk and the
//! trace name it by.

use agent::turn::trace::{Opens, StepRef, WalkStop};

/// A step, by something that does not change as the conversation grows: a
/// tool call by what no other call shares (its turn, its id and how many of
/// the turn's calls had that id before it), a thought or a rejected draft by
/// its place in its turn.
///
/// A node of the Trace view that is no step opens a page of its own in the
/// Steps tab: a request, your message, a fold, a hook or a cut, a saved
/// answer (`Node`, by its turn and its trace id) and a whole turn (`Turn`,
/// its end or its block at Far).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum StepKey {
    Call(agent::turn::trace::CallRef),
    Block(usize, usize),
    Node {
        turn: usize,
        id: agent::turn::trace::NodeId,
    },
    Turn(usize),
}

impl StepKey {
    /// A page of the Trace view, not a step of the conversation.
    #[must_use]
    pub const fn is_page(&self) -> bool {
        matches!(self, Self::Node { .. } | Self::Turn(_))
    }

    /// The trace's name for a step, when it is one.
    pub(in crate::views) fn step_ref(&self) -> Option<StepRef> {
        match self {
            Self::Call(call) => Some(StepRef::Call(call.clone())),
            Self::Block(turn, at) => Some(StepRef::Block {
                turn: *turn,
                at: *at,
            }),
            Self::Node { .. } | Self::Turn(_) => None,
        }
    }

    /// The key of the step the trace names `step`
    /// (`agent::turn::trace::steps_of`).
    pub(in crate::views) fn of_ref(step: StepRef) -> Self {
        match step {
            StepRef::Call(call) => Self::Call(call),
            StepRef::Block { turn, at } => Self::Block(turn, at),
        }
    }

    /// What the pane shows for `stop`.
    #[must_use]
    pub fn of_stop(stop: &WalkStop) -> Self {
        match &stop.opens {
            Opens::Step(StepRef::Call(call)) => Self::Call(call.clone()),
            Opens::Step(StepRef::Block { turn, at }) => Self::Block(*turn, *at),
            Opens::Page => Self::Node {
                turn: stop.turn,
                id: stop.node,
            },
            Opens::Turn => Self::Turn(stop.turn),
        }
    }

    /// Whether this is what `stop` opens.
    pub(super) fn is(&self, stop: &WalkStop) -> bool {
        match (self, &stop.opens) {
            (Self::Call(call), Opens::Step(StepRef::Call(other))) => call == other,
            (Self::Block(turn, at), Opens::Step(StepRef::Block { turn: of, at: was })) => {
                turn == of && at == was
            }
            (Self::Node { turn, id }, Opens::Page) => *turn == stop.turn && *id == stop.node,
            (Self::Turn(turn), Opens::Turn) => *turn == stop.turn,
            _ => false,
        }
    }

    /// The turn it is of.
    pub(super) const fn turn(&self) -> usize {
        match self {
            Self::Block(turn, _) | Self::Node { turn, .. } | Self::Turn(turn) => *turn,
            Self::Call(call) => call.turn,
        }
    }
}

#[cfg(test)]
mod tests {
    use agent::turn::Block;

    use super::StepKey;

    #[test]
    fn a_step_is_known_by_its_call_or_its_place() {
        let call = Block::ToolCall {
            call_id: "c1".to_string(),
            name: "read".to_string(),
            label: agent::ToolLabel {
                verb: "Read".to_string(),
                target: agent::model::LabelTarget::None,
            },
            args: serde_json::json!({}),
            status: agent::turn::ToolStatus::Done,
            result: None,
            progress: agent::turn::Progress::default(),
            elapsed_ms: None,
        };
        let thought = Block::Thinking {
            text: "hm".to_string(),
            elapsed_ms: None,
        };
        let keys: Vec<StepKey> = agent::turn::trace::steps_of(2, [&thought, &call, &call])
            .into_iter()
            .map(|(_, step, _)| StepKey::of_ref(step))
            .collect();
        let call_of = |nth| {
            StepKey::Call(agent::turn::trace::CallRef {
                turn: 2,
                id: "c1".to_string(),
                nth,
            })
        };
        // A call given its id again in the same turn is another call.
        assert_eq!(keys, [StepKey::Block(2, 0), call_of(0), call_of(1)]);
    }
}
