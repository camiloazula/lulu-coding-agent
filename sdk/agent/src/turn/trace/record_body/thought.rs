//! A thought as the record keeps it: its first and last lines in the turn's
//! line, always, and, when it matters, the thought whole as a version line
//! of its own (`TraceEntry::Version`), outside the turn's line and so out of
//! reach of [`TURN_MAX_BYTES`](super::TURN_MAX_BYTES). The version is kept as
//! long as the turn is: a trim of the record drops both together.

use super::{ends_scrubbed, BodyTail, PIECE_BYTES};
use crate::conversation::sent::Version;

/// A thought of at least this many bytes is kept whole whatever became of
/// its request: past it, a few lines at each end say little of it.
pub(in crate::turn) const WHOLE_THOUGHT_BYTES: usize = 8 * 1024;

/// A thought as the record keeps it.
pub(in crate::turn::trace) struct KeptThought {
    /// Its first lines, its last ([`BodyTail`]) when they do not meet, and
    /// whether any was cut.
    pub(in crate::turn::trace) text: String,
    pub(in crate::turn::trace) cut: bool,
    pub(in crate::turn::trace) tail: Option<BodyTail>,
    /// The thought itself (its first [`PIECE_BYTES`] bytes), by its version,
    /// when the record keeps it whole and its ends do not already hold it.
    pub(in crate::turn::trace) whole: Option<(Version, String)>,
}

/// `text` as the record keeps it: redacted once, so what its ends and its
/// whole say of a secret is the same. `whole` asks that it be kept whole.
pub(in crate::turn::trace) fn keep_thought(text: &str, whole: bool) -> KeptThought {
    let mut scrubbed = text.to_string();
    redaction::scrub_text(&mut scrubbed);
    let (head, cut, tail) = ends_scrubbed(&scrubbed, true);
    let whole = (whole && cut).then(|| {
        scrubbed.truncate(scrubbed.floor_char_boundary(PIECE_BYTES));
        (Version::of_text(&scrubbed), scrubbed)
    });
    KeptThought {
        text: head,
        cut,
        tail,
        whole,
    }
}
