//! A thought as the record keeps it: its first and last lines in the turn's
//! line, always, and, when it matters, the thought whole as a version line
//! of its own (`TraceEntry::Version`), outside the turn's line and so out of
//! reach of [`TURN_MAX_BYTES`](super::TURN_MAX_BYTES). The version is kept as
//! long as the turn is: a trim of the record drops both together.

use serde_json::{json, Value};

use super::{ends_scrubbed, BodyTail, PIECE_BYTES};
use crate::conversation::sent::Version;

/// A thought of at least this many bytes is kept whole whatever became of
/// its request: past it, a few lines at each end say little of it.
pub const WHOLE_THOUGHT_BYTES: usize = 8 * 1024;

/// The most bytes of thoughts a turn keeps whole only because they are
/// [`WHOLE_THOUGHT_BYTES`] long, the newest first. A thought whose request
/// ended badly is not counted against it, and is always kept.
pub const WHOLE_THOUGHTS_BUDGET: usize = 256 * 1024;

/// What a thought kept whole costs the budget: its bytes, to the
/// [`PIECE_BYTES`] the record keeps of one.
pub(in crate::turn::trace) fn whole_cost(text: &str) -> usize {
    text.len().min(PIECE_BYTES)
}

/// A thought as the record keeps it.
pub(in crate::turn::trace) struct KeptThought {
    /// Its first lines, its last ([`BodyTail`]) when they do not meet, and
    /// whether any was cut.
    pub(in crate::turn::trace) text: String,
    pub(in crate::turn::trace) cut: bool,
    pub(in crate::turn::trace) tail: Option<BodyTail>,
    /// The thought itself (its first [`PIECE_BYTES`] bytes), when the record
    /// keeps it whole and its ends do not already hold it.
    pub(in crate::turn::trace) whole: Option<WholeThought>,
}

/// A thought kept whole, as a version line of its own.
pub(in crate::turn::trace) struct WholeThought {
    pub(in crate::turn::trace) key: Version,
    /// The version line's body, which holds the thought's first
    /// [`PIECE_BYTES`] bytes ([`thought_in`] reads it back).
    pub(in crate::turn::trace) body: Value,
    /// The length of the redacted thought before that cut, so a reader
    /// knows whether the cut took part of it.
    pub(in crate::turn::trace) bytes: usize,
}

/// `text` as the record keeps it: redacted once, so what its ends and its
/// whole say of a secret is the same. `whole` asks that it be kept whole.
pub(in crate::turn::trace) fn keep_thought(text: &str, whole: bool) -> KeptThought {
    let mut scrubbed = text.to_string();
    redaction::scrub_text(&mut scrubbed);
    let (head, cut, tail) = ends_scrubbed(&scrubbed, true);
    let whole = (whole && cut).then(|| {
        let bytes = scrubbed.len();
        scrubbed.truncate(scrubbed.floor_char_boundary(PIECE_BYTES));
        WholeThought {
            key: Version::of_thought(&scrubbed),
            body: json!({ "thought": scrubbed }),
            bytes,
        }
    });
    KeptThought {
        text: head,
        cut,
        tail,
        whole,
    }
}

/// The thought a version line's `body` holds, when it holds one.
pub(in crate::turn::trace) fn thought_in(body: &Value) -> Option<&str> {
    body.get("thought")?.as_str()
}
