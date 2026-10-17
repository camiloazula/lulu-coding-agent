//! Where this process keeps provider keys: the OS keyring, unless
//! `LULU_KEYRING` says otherwise, under the service of the Lulu home in force.
//! The SDK takes both as arguments (`KeySource::from_setting_in`); choosing
//! them is the terminal client's.

use agent::boot_keys::{KeySource, KEYRING_ENV};

/// The OS keyring, unless [`KEYRING_ENV`] says `memory` or `unavailable`.
/// Under the service of the Lulu home in force: every home, the default one
/// included, has `lulu-coding-agent:<canonical path of the home>`, so a
/// sandbox (`--home`, `LULU_HOME`, or only another `HOME`) neither reads nor
/// overwrites the user's keys.
pub(crate) fn from_env() -> KeySource {
    KeySource::from_setting_in(
        std::env::var(KEYRING_ENV).ok().as_deref(),
        agent::credentials::service_for_home(agent::StorageDirs::lulu_home().root()),
    )
}
