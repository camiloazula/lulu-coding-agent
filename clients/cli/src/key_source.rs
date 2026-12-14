//! Where this process keeps provider keys: the OS keyring or the environment
//! (the user's own config's `key_store`), unless `LULU_KEYRING` says otherwise
//! for this run, under the service of the Lulu home in force. The SDK takes all
//! three as arguments (`KeySource::choose_saved`); choosing them is the
//! terminal client's.
//!
//! The saved setting is read from the file's YAML alone
//! ([`agent::config::saved_global_key_store`]), never from the loaded `Config`:
//! a file that does not load as a whole (a provider with no protocol) loads as
//! the defaults, which say `keyring`, and a person who chose `env` must not be
//! put back on the OS keyring because of it.

use agent::boot_keys::{KeySource, KEYRING_ENV};
use agent::config::SavedKeyStore;

/// The saved `key_store` of the user's own config file (a project's is never
/// read), unless [`KEYRING_ENV`] says `keyring`, `memory` or `unavailable`.
/// Under the service of the Lulu home in force: every home, the default one
/// included, has `lulu-coding-agent:<canonical path of the home>`, so a sandbox
/// (`--home`, `LULU_HOME`, or only another `HOME`) neither reads nor overwrites
/// the user's keys.
pub(crate) fn from_env() -> KeySource {
    from_variable(
        std::env::var(KEYRING_ENV).ok().as_deref(),
        &agent::config::saved_global_key_store(),
    )
}

/// [`from_env`] with the variable's value and the saved setting given: what the
/// tests drive, since the environment is the process's and shared by every test
/// in it.
fn from_variable(variable: Option<&str>, saved: &SavedKeyStore) -> KeySource {
    KeySource::choose_saved(
        variable,
        saved,
        agent::credentials::service_for_home(agent::StorageDirs::lulu_home().root()),
    )
}

#[cfg(test)]
mod tests;
