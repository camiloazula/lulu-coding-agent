//! What the trace's recorder keeps across a conversation's turns: the ids it
//! has given out, the part the active block is, the session and provider the
//! conversation follows, and the window's own runs.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use model::ToolLabel;

use super::NodeId;

/// The recorder's state that outlives a turn's log ([`super::TraceLog`]).
#[derive(Debug, Default)]
pub(in crate::turn) struct TraceBook {
    /// The last trace node id given out ([`NodeId`]): ids are never given
    /// twice in a conversation.
    pub(in crate::turn) node_ids: u64,
    /// The trace part (a thought, a text) the active block is.
    pub(in crate::turn) active_part: Option<NodeId>,
    /// The session this conversation follows, once an event named it: a
    /// setting of another session of the same agent is not its.
    pub(in crate::turn) session: Option<String>,
    /// The provider of the model the session runs on, when known: a setting
    /// kept for another provider's model is not this session's.
    pub(in crate::turn) provider: Option<model::ProviderName>,
    /// The window's own runs (a revert, a commit from its Changes tab)
    /// started with no turn open, by call id: their tool, label and start,
    /// until their end makes them a node of the trace.
    pub(in crate::turn) window_runs: HashMap<String, (String, ToolLabel, Instant)>,
    /// The calls the frontend said are its own runs
    /// ([`super::super::Transcript::window_run`]) whose start has not come
    /// yet.
    pub(in crate::turn) window_marked: HashSet<String>,
}
