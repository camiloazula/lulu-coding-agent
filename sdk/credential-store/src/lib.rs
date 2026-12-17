//! Secrets in the operating system's keyring, never in a file.
//!
//! A provider's API key lives in the macOS Keychain, the Linux Secret Service
//! or the Windows Credential Manager, under the service of the Lulu home
//! ([`service_for_home`]: `lulu-coding-agent:<canonical path of the home>`)
//! and the account `provider:<name>` ([`provider_account`]); an MCP server's
//! secret under `mcp:<server>:<variable>` ([`mcp_server_account`]). This crate is the
//! storage layer only: it knows nothing of providers' config, and it never
//! falls back to a file: with no keyring a call answers
//! [`CredentialError::Unavailable`] (or [`CredentialError::Off`], where the
//! person chose to leave it alone) and the caller decides what to tell the
//! user.
//!
//! - [`CredentialStore`] is the trait: `get`, `set`, `delete`, `is_available`,
//!   and `accounts` (the names kept, where the platform can list them).
//! - [`KeyringStore`] is the real OS keyring. The native store for the
//!   platform is compiled in explicitly (`keyring-core` plus one store crate
//!   per OS); there is no mock fallback, and an unsupported platform is
//!   `Unavailable`. [`KeyringStore::new`] takes the service, so every home
//!   can use its own.
//! - [`BoundKey`] is what a provider's entry holds: the key with the address it
//!   was entered for, in one small versioned text (`encode`, `decode`), so a key
//!   is used only where it was entered. The store itself keeps plain strings.
//! - [`MemoryStore`] is an in-process store for tests and for a host that
//!   embeds the SDK; [`MemoryStore::unavailable`] is one that has no keyring,
//!   for the callers' no-keyring paths.
//!
//! # Blocking
//!
//! The trait is synchronous: Keychain and Secret Service calls block, and may
//! wait for the user (a Keychain prompt, an unlock dialog). Every call of
//! [`KeyringStore`] can block, `is_available` and `backend_name` included
//! (the first call opens the store: on Linux a D-Bus connection that may start
//! the Secret Service and wait up to the bus timeout). Call them from a thread
//! meant to wait (`spawn_blocking`, boot, a settings save), never from a render
//! path or while holding an async executor thread. Build one [`KeyringStore`]
//! per service and share it: each one opens its own connection.
//!
//! A failed open is not final: it is remembered for [`RETRY_AFTER`] so
//! `is_available` stays cheap, then tried again, so a Secret Service started
//! later is found. An operation that fails for any reason but the user's refusal
//! drops the open store, so one whose daemon restarted is reopened by the next
//! call.
//!
//! # Limits
//!
//! A secret must fit the platform: a Windows credential blob holds 2560 bytes
//! (about 1280 UTF-16 units); an API key is far shorter.
//!
//! # Tests
//!
//! The suite runs against [`MemoryStore`] and a scripted fake backend; on
//! macOS and Windows one test also builds the native store, which does no
//! I/O. The tests against the real keyring need a logged-in desktop session
//! and are `#[ignore]`d:
//!
//! ```text
//! cargo test -p credential-store -- --ignored
//! ```

mod account;
mod bound;
mod error;
mod keyring_store;
mod memory_store;
mod platform;
mod store;

pub use account::{
    mcp_server_account, parse_mcp_server_account, provider_account, service_for_home,
    DEFAULT_SERVICE, MCP_ACCOUNT_PREFIX,
};
pub use bound::{BindError, BoundKey, KeyAddress};
pub use error::CredentialError;
pub use keyring_store::{KeyringStore, RETRY_AFTER};
pub use memory_store::MemoryStore;
pub use store::CredentialStore;

#[cfg(test)]
mod tests;
