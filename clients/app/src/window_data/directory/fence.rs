//! The fence between the reads of the lists and the changes made to what
//! they list.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Orders the reads of the lists against the changes made to what they list:
/// reads are not ordered on the bridge, so one issued before a session was
/// archived, restored or deleted may land after the change and bring its row
/// back for a frame. Each read takes a stamp when it is issued
/// ([`Self::issue`]); when a change is made ([`Self::settle`]) every read
/// issued so far is out of date, and its result is dropped
/// ([`Self::admits`]); the read issued after the change is the one that counts.
/// Two reads of one list with no change between them land in any order too,
/// and the older one would bring back what the newer one replaced (a name
/// taken back): of the reads of a list, one older than the newest landed is
/// dropped as well ([`Self::lands`]).
#[derive(Debug, Default)]
pub struct Fence {
    pub(super) issued: u64,
    pub(super) settled: u64,
    /// The newest stamp landed of each list: a workspace's folder, archived or
    /// not.
    pub(super) landed: HashMap<(PathBuf, bool), u64>,
}

impl Fence {
    /// A read is issued: its stamp.
    pub fn issue(&mut self) -> u64 {
        self.issued += 1;
        self.issued
    }

    /// A change has been made: the reads issued so far are out of date.
    pub fn settle(&mut self) {
        self.settled = self.issued;
    }

    /// Whether the result of the read stamped `stamp` is current.
    #[must_use]
    pub const fn admits(&self, stamp: u64) -> bool {
        stamp > self.settled
    }

    /// Whether the result of the read stamped `stamp` of the list of `folder`
    /// (its archived sessions when `archived`) is current: admitted, and no
    /// newer read of that list landed before it. A current one is taken as
    /// the newest landed.
    pub fn lands(&mut self, stamp: u64, folder: &Path, archived: bool) -> bool {
        if !self.admits(stamp) {
            return false;
        }
        let newest = self
            .landed
            .entry((folder.to_path_buf(), archived))
            .or_default();
        if stamp < *newest {
            return false;
        }
        *newest = stamp;
        true
    }
}
