//! What lulu showed a person when they trusted a project plugin, kept in a
//! folder of lulu's storage, so that trusting it again can say what changed.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::install::{FileDigests, PartsListing};
use crate::record_file;

/// The most one listing may hold: a plugin of the most files lulu hashes, with
/// long names, is well under it.
const MAX_LISTING_BYTES: u64 = 8 * 1024 * 1024;

/// One project plugin as it was when it was trusted, in
/// `<home>/plugin-trust`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TrustedListing {
    /// The plugin's trust key ([`super::trust_key`]).
    pub(crate) plugin: String,
    /// The hash of the folder that was listed: the pin it was trusted by.
    pub(crate) content_hash: String,
    pub(crate) parts: PartsListing,
    pub(crate) files: FileDigests,
}

impl TrustedListing {
    /// The listing kept for the plugin whose trust key is `plugin`.
    pub(crate) fn read(trust_root: &Path, plugin: &str) -> Option<Self> {
        let listing: Self = record_file::read(trust_root, plugin, MAX_LISTING_BYTES)?;
        (listing.plugin == plugin).then_some(listing)
    }

    pub(crate) fn write(&self, trust_root: &Path) -> std::io::Result<()> {
        record_file::write(trust_root, &self.plugin, self)
    }

    pub(crate) fn forget(trust_root: &Path, plugin: &str) {
        record_file::forget(trust_root, plugin);
    }
}
