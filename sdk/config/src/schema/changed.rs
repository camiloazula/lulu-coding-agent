use super::Config;
use model::{BackendProtocol, ProviderName};
use secure_storage::FileStamp;
use std::collections::{BTreeMap, BTreeSet};

/// Where a provider's key goes: its `base_url` (spelled the way
/// `key_route` compares them: `None` is the protocol's official endpoint) and
/// its protocol as it resolves. A key is entered for one address, so this is
/// what a keyring mark belongs to.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Address {
    base_url: Option<String>,
    protocol: Option<BackendProtocol>,
}

impl Address {
    /// The address as a keyring entry records it; `None` when the protocol does
    /// not resolve (a provider that is not configured).
    pub(crate) fn for_key(&self) -> Option<credential_store::KeyAddress> {
        Some(credential_store::KeyAddress {
            base_url: self.base_url.clone(),
            protocol: self.protocol?.as_str().to_string(),
        })
    }

    /// The address `provider` has in `cfg` now.
    pub(crate) fn of(cfg: &Config, provider: &ProviderName) -> Self {
        Self {
            base_url: cfg
                .providers
                .get(provider)
                .and_then(|section| section.base_url.as_deref())
                .map(crate::loader::address_spelling),
            protocol: cfg.protocol_of(provider),
        }
    }
}

/// What a save of a [`Config`] merges against ([`Config::save_base`]):
/// what this process changed since the document was last read from the file
/// or saved to it, and the providers the file had then. Never saved: each
/// describes this process.
#[derive(Clone, Default)]
pub struct SaveBase {
    /// What this process changed since this document was last read from the file
    /// or saved to it, that a save must not lose to another process's write of it: see
    /// [`SessionChanges`]. Not saved. Public for the same reason as
    /// [`Config::held_keys`].
    pub changed_this_session: SessionChanges,
    /// The names of the providers the file had when this document was last
    /// read from it or saved to it, `None` for a document that was not (built in
    /// code): the base a save merges three ways against. A provider this
    /// document holds, the file lacks now, and this process did not change was
    /// deleted by another process, and the save keeps it out
    /// ([`crate::save_config_to_path`]); one that is not here was added by this
    /// process, and stays. Not saved. Public for the same reason as
    /// [`Config::held_keys`].
    pub providers_in_file: Option<BTreeSet<ProviderName>>,
    /// The providers the last save kept out of the file because another process
    /// had deleted them, which this document still holds (until it is reloaded):
    /// one of them that the file has again (created anew elsewhere) is the
    /// file's, whole, at the next save, never this document's old section. Not
    /// saved. Public for the same reason as [`Config::held_keys`].
    pub providers_deleted_elsewhere: BTreeSet<ProviderName>,
}

/// What this process changed in the user-global document since that document
/// was last read from the file or saved to it, as far as a save must not be
/// taken back by what another lulu process wrote to the file in the meantime.
/// A reload from disk replaces the document and so starts the record over; a
/// successful save ends it too ([`Config::settle`]): a claim covers what this
/// process changed since its last save, not the rest of the session.
///
/// The writer saves a whole document, built from the one this process loaded.
/// Another process may have changed the file since: with no record, the save
/// would put back the older value of everything it holds. These sets are the
/// record, kept for the two things that cost more than a setting to lose: the
/// keyring mark (a key in the keyring that nothing fetches any more, or one
/// fetched for an address it was not entered for) and a provider's section (see
/// [`crate::save_config_to_path`] for the merge). Not saved: they describe this
/// process.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionChanges {
    /// Providers whose section this process created, renamed onto or re-pointed
    /// (address or protocol), or whose key it entered, each with the addresses
    /// this process gave the provider, taken at the moment of each claim
    /// (before a re-pointing). A mark claimed by re-pointing alone stands only
    /// while the file confirms it (marked, at an address that is this
    /// document's or one of these); every provider not here has the file's
    /// mark, and only while the address is the file's too.
    pub key_marks: BTreeMap<ProviderName, BTreeSet<Address>>,
    /// Providers whose key this process entered, or moved with a rename or
    /// creation (`apply_key_change`, `add_provider`): its mark stands unless the
    /// file has the provider marked at an address that is neither this
    /// document's nor one in `key_marks`: another process re-pointed it and
    /// entered its key there.
    pub entered: BTreeSet<ProviderName>,
    /// Providers this process deleted or renamed away: they stay out of the
    /// file. Every other provider the file has and this document lacks is
    /// kept, for another process added it. (One deleted and made again here is
    /// this process's own, whatever the way it was made.)
    pub removed_providers: BTreeSet<ProviderName>,
    /// This process chose where keys are kept (`Config::set_key_store`) since
    /// the document was read or last saved. Every other save takes the file's
    /// `key_store`: a process that never touched it must not put back the older
    /// value it loaded over a choice another one saved (a stale save that took
    /// `env` away would turn the user's choice back into the OS keyring, and
    /// nothing would say so).
    pub key_store: bool,
}

/// What a save wrote of the keyring marks, for the live document that was
/// saved to take with [`Config::settle`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settlement {
    marks: BTreeMap<ProviderName, bool>,
    /// The providers the save kept out of the file because another process had
    /// deleted them: the document still holds them, and they stay deleted.
    deleted_elsewhere: BTreeSet<ProviderName>,
    /// The providers whose section the save took from the file whole (made anew
    /// by the process that had deleted them): the document keeps its old one,
    /// and the mark here is the file's, not its own.
    recreated: BTreeSet<ProviderName>,
    merged_over: Option<FileStamp>,
    written: Option<FileStamp>,
    /// The `key_store` the save wrote, which may be the file's.
    key_store: Option<String>,
}

impl Settlement {
    /// The marks of the document that was written, and the file's stamp (its
    /// modification time and inode) as the save found it (under its lock, of
    /// the version it read) and as it left it (of the version it wrote).
    pub(crate) fn of(
        written_cfg: &Config,
        merged: crate::loader::Merged,
        merged_over: Option<FileStamp>,
        left: Option<FileStamp>,
    ) -> Self {
        Self {
            marks: written_cfg
                .providers
                .iter()
                .map(|(name, section)| (name.clone(), section.has_keyring_secret))
                .collect(),
            deleted_elsewhere: merged.deleted.into_iter().collect(),
            recreated: merged.recreated.into_iter().collect(),
            merged_over,
            written: left,
            key_store: written_cfg.key_store.clone(),
        }
    }

    /// The stamp of the file version the save read to merge over, `None` when
    /// there was no file. A client that last saw the file at another stamp knows
    /// another process wrote it since.
    #[must_use]
    pub fn merged_over(&self) -> Option<FileStamp> {
        self.merged_over
    }

    /// The stamp of the file version the save wrote, for a client to take as
    /// the one it last saw (its own write is not an edit from outside).
    #[must_use]
    pub fn written(&self) -> Option<FileStamp> {
        self.written
    }
}

impl Config {
    /// This document was just saved as `settlement` says: take the marks as
    /// written (the writer may have dropped one this document still holds, and
    /// the next save must not put it back), end the claims the save acted on, and
    /// remember the providers the file has now, and those it was kept free of
    /// ([`Config::save_base`]): what the next save compares a deletion
    /// by another process against. A provider deleted elsewhere stays in this
    /// document until it is reloaded, and stays out of the file meanwhile.
    pub fn settle(&mut self, settlement: &Settlement) {
        for (name, mark) in &settlement.marks {
            // A provider taken from the file whole keeps the document's section
            // as it is: the file's mark does not belong to its address (nor does
            // a key held for it).
            if settlement.recreated.contains(name) {
                continue;
            }
            if let Some(section) = self.providers.get_mut(name) {
                section.has_keyring_secret = *mark;
            }
        }
        // The saved `key_store` is the file's unless this process chose it:
        // the document says so too, or its next save would claim nothing and
        // its page would show the older value.
        self.key_store.clone_from(&settlement.key_store);
        self.save_base.changed_this_session = SessionChanges::default();
        self.save_base.providers_in_file = Some(
            settlement
                .marks
                .keys()
                .chain(&settlement.deleted_elsewhere)
                .cloned()
                .collect(),
        );
        // Kept while the document holds the name unclaimed (each save derives
        // it again): a claim here or a reload from the file ends it.
        self.save_base.providers_deleted_elsewhere = settlement
            .deleted_elsewhere
            .union(&settlement.recreated)
            .cloned()
            .collect();
    }
}
