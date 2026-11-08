//! Secrets this process was handed, scrubbed wherever they appear: the values
//! lulu read from its credential store for an MCP server ([`learn_secret`]).
//!
//! The guard finds secrets by their shape, and a vendor's key may have none
//! (a Tavily key is `tvly-` and random letters, an Exa key a bare UUID). A
//! value lulu set in a server's environment is known exactly, so a server that
//! echoes it in an error, or a tool result that quotes it, is scrubbed by the
//! value itself.
//!
//! The set is the process's, not a session's: an MCP server is shared by every
//! session of the MCP capability that started it (the app's sessions of one
//! folder share it), so a key one of them read is a secret in all of them. It
//! only grows; a secret is never unlearned while the process runs.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{PoisonError, RwLock};

/// What a learned secret is replaced by, after `redacted:`.
pub const LEARNED_RULE: &str = "stored_secret";

/// The shortest value learned, in bytes. A shorter one is not a credential a
/// vendor issues, and scrubbing it everywhere would garble ordinary text.
pub const MIN_LEARNED_SECRET: usize = 8;

/// The learned values, longest first, so a value that holds another is
/// replaced whole.
static LEARNED: RwLock<Vec<String>> = RwLock::new(Vec::new());

/// Bumped each time a value is learned: a request cache scrubbed before it
/// must scrub again.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// Scrub `value` from every later scrub in this process, as
/// `[redacted:stored_secret]`. Returns whether it is scrubbed: `false` for a
/// value shorter than [`MIN_LEARNED_SECRET`] bytes (surrounding whitespace not
/// counted).
pub fn learn_secret(value: &str) -> bool {
    let value = value.trim();
    if value.len() < MIN_LEARNED_SECRET {
        return false;
    }
    let mut learned = LEARNED.write().unwrap_or_else(PoisonError::into_inner);
    if learned.iter().any(|known| known == value) {
        return true;
    }
    learned.push(value.to_owned());
    learned.sort_by_key(|known| std::cmp::Reverse(known.len()));
    GENERATION.fetch_add(1, Ordering::SeqCst);
    true
}

/// How many times a secret was learned: changes when the set does.
pub(crate) fn generation() -> u64 {
    GENERATION.load(Ordering::SeqCst)
}

/// Replace every learned value in `text`. Returns whether any was found.
pub(crate) fn scrub(text: &mut String) -> bool {
    let learned = LEARNED.read().unwrap_or_else(PoisonError::into_inner);
    let mut found = false;
    for value in learned.iter() {
        if text.contains(value.as_str()) {
            *text = text.replace(value.as_str(), &format!("[redacted:{LEARNED_RULE}]"));
            found = true;
        }
    }
    found
}
