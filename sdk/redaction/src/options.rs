//! The engine's opt-in passes, set once for the process.

use std::sync::atomic::Ordering;

use crate::spans::{ENTROPY_ON, PHONE_ON};

/// The engine's opt-in passes, both off by default. The structured rules are
/// always on and have no switch.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    /// The Shannon-entropy pass for prefix-less secrets. Off by default: it
    /// garbles a coding agent's hashes, base64 and minified code.
    pub entropy: bool,
    /// E.164-shaped phone numbers. Off by default: they are common in docs
    /// and examples, and phone PII in tool output is rare.
    pub phone: bool,
}

/// Set the opt-in passes for every later scrub in this process. The
/// redaction capability calls this from its config at boot.
pub fn set_options(options: Options) {
    ENTROPY_ON.store(options.entropy, Ordering::Relaxed);
    PHONE_ON.store(options.phone, Ordering::Relaxed);
}

/// The opt-in passes currently in force (for status and tests).
pub fn options() -> Options {
    Options {
        entropy: ENTROPY_ON.load(Ordering::Relaxed),
        phone: PHONE_ON.load(Ordering::Relaxed),
    }
}
