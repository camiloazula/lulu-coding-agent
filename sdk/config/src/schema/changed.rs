use super::Config;
use model::{BackendProtocol, ProviderName};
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

    /// The address `name` has in `config` now.
    pub(crate) fn of(config: &Config, name: &ProviderName) -> Self {
        Self {
            base_url: config
                .providers
                .get(name)
                .and_then(|section| section.base_url.as_deref())
                .map(crate::loader::address_spelling),
            protocol: config.protocol_of(name),
        }
    }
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
    /// kept, for another process added it.
    pub removed_providers: BTreeSet<ProviderName>,
}

/// What a save wrote of the keyring marks, for the live document that was
/// saved to take with [`Config::settle`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Settlement {
    marks: BTreeMap<ProviderName, bool>,
}

impl Settlement {
    /// The marks of the document that was written.
    pub(crate) fn of(written: &Config) -> Self {
        Self {
            marks: written
                .providers
                .iter()
                .map(|(name, section)| (name.clone(), section.has_keyring_secret))
                .collect(),
        }
    }
}

impl Config {
    /// This document was just saved as `settlement` says: take the marks as
    /// written (the writer may have dropped one this document still holds, and
    /// the next save must not put it back) and end the claims the save acted on.
    pub fn settle(&mut self, settlement: &Settlement) {
        for (name, mark) in &settlement.marks {
            if let Some(section) = self.providers.get_mut(name) {
                section.has_keyring_secret = *mark;
            }
        }
        self.changed_this_session = SessionChanges::default();
    }
}
