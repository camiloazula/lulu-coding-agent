//! The redaction engine — scrubs credential-like secrets and PII from text
//! crossing the model boundary, in BOTH directions:
//!
//! - [`scrub_messages`] (and [`scrub_messages_for_session`], which reuses the
//!   session's cache) is the mandatory request-serialization boundary pass:
//!   it scrubs outgoing message text (`Text` and `ToolResult` parts, and the
//!   string values inside `ToolCall` arguments, of the per-request working
//!   copy) so a secret never reaches the provider OR the telemetry span;
//! - [`scrub_text`] applies the same pass to a free-standing string (the
//!   agent's tool-span payloads, a tool result before it enters history);
//! - [`RedactingModel`] applies it to the auxiliary requests a capability
//!   sends through the model handle it is given.
//!
//! This is a library, not a capability: the run loop calls it directly
//! because "every request is scrubbed" is a guarantee, not a switch.
//! `capability-redaction` keeps only the controls (its config, status and
//! `after_tool` hook) and seeds the opt-in passes through [`set_options`].
//!
//! `Thinking` parts are deliberately left untouched — rewriting their content
//! invalidates the Anthropic extended-thinking signature (a 400 on replay).
//!
//! What is a secret is the secrets guard's to say (`milo_guards::secrets`,
//! behind its `secrets` feature): this engine replaces each thing the guard
//! finds, credentials and personal data alike, with `[redacted:<rule>]`, where
//! `<rule>` is the guard's own wire name (`api_key`, `cloud_key`,
//! `generic_secret`, `email`). The table of shapes, its masking and its
//! hostile-text tests are the guard's. Four things are this engine's own, and
//! each has rows in its suite:
//!
//! - **Learned secrets** (`learned.rs`, [`learn_secret`]): a value lulu read
//!   from its credential store and handed an MCP server is scrubbed wherever
//!   it appears, as `[redacted:stored_secret]`, whatever its shape.
//!
//! - **Switches, both opt-in.** Phone numbers (the guard always finds them) and
//!   the guard's Shannon-entropy pass for prefix-less secrets (off by default:
//!   it garbles a coding agent's base64 fixtures and minified code).
//! - **What stays readable** (`spans.rs`, `stays_readable`): the password of
//!   an address on a reserved or private host, a whole Stripe `sk_test_` or
//!   `rk_test_` key, and a value that says it is yours to fill in (`your-…`,
//!   `…replace…`). The scrub has always left these, though the guard finds
//!   them. An exemption keeps a span readable only when the whole span is that
//!   one thing, never a span that holds a live key beside it.
//! - **Supplements** (`supplements.rs`): a few shapes wider than the guard on
//!   purpose, because a scrub may over-redact where the gate that asks before a
//!   write must not over-ask: any `sk-` key of 20 or more characters with a digit, and an
//!   unquoted `NAME: value` under an `UPPER_SNAKE` secret name (env and compose
//!   files). They never feed the gate. The trade-off: a lowercase or camelCase
//!   `name: value` with no digit (`password: correcthorsebattery`) is not
//!   scrubbed, because Ruby, Swift, Dart and Elixir code ends lines with
//!   `password: password`; the guard's own reading applies to it.
//!
//! Person-name detection is intentionally out of scope.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use capabilities_core::RecoverPoisonedLock;
use model::{Message, Part};

mod learned;
mod redacting_model;
mod spans;
mod supplements;

pub use learned::{learn_secret, LEARNED_RULE, MIN_LEARNED_SECRET};
pub use redacting_model::RedactingModel;

use spans::{redact, ENTROPY_ON, PHONE_ON};

// ── Opt-in passes ──────────────────────────────────────────────────────────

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

/// Redact secrets + PII from a free-standing string in place (a telemetry
/// payload, a log line). Same pass as the message-boundary scrub; returns the
/// hit count.
pub fn scrub_text(text: &mut String) -> u32 {
    redact(text)
}

/// Scrub every string leaf of a JSON value in place, recursing through
/// objects and arrays. Object keys are left alone: they name parameters, not
/// secrets. Returns the summed hit count.
fn redact_json(value: &mut serde_json::Value) -> u32 {
    match value {
        serde_json::Value::String(text) => redact(text),
        serde_json::Value::Array(items) => items.iter_mut().map(redact_json).sum(),
        serde_json::Value::Object(fields) => fields.values_mut().map(redact_json).sum(),
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => 0,
    }
}

/// Scrub a single message part's text, leaving `Thinking` (signed) and `Image`
/// (binary) untouched. Returns the hit count.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn redact_part(part: &mut Part) -> u32 {
    match part {
        Part::Text { content } | Part::ToolResult { content, .. } => {
            let mut s = content.to_string();
            let hits = redact(&mut s);
            if hits > 0 {
                *content = s.into();
            }
            hits
        }
        // Tool-call arguments replay to the provider on every later request
        // (a key the model echoed into a `bash` command line, say), so their
        // string values are scrubbed like any other outbound text.
        Part::ToolCall { args, .. } => redact_json(args),
        // Thinking carries an Anthropic signature over its content — rewriting it
        // 400s on replay; Image data is base64 binary.
        Part::Thinking { .. } | Part::Image { .. } => 0,
    }
}

// ── Request-boundary cache ─────────────────────────────────────────────────

/// Cache identity of one message part, positional so a per-message entry
/// lines up 1:1 with `Message.parts` regardless of part kind.
enum PartKey {
    /// `Text`/`ToolResult`: the pre-redaction content `Arc`, recognised via
    /// `Arc::ptr_eq` — not value equality, which would cost as much as just
    /// re-redacting — so a later `before_request` call can tell it is looking
    /// at the exact same source message.
    Content(Arc<str>),
    /// `ToolCall`: its (unique) call id. Args are scrubbed too, and history is
    /// append-only, so the id pins the exact call whose scrubbed args the
    /// entry holds.
    Call(String),
    /// `Thinking`/`Image`: passed through untouched by [`redact_part`].
    PassThrough,
}

impl PartKey {
    fn of(part: &Part) -> Self {
        match part {
            Part::Text { content } | Part::ToolResult { content, .. } => {
                Self::Content(Arc::clone(content))
            }
            Part::ToolCall { id, .. } => Self::Call(id.clone()),
            Part::Thinking { .. } | Part::Image { .. } => Self::PassThrough,
        }
    }

    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Content(a), Self::Content(b)) => Arc::ptr_eq(a, b),
            (Self::Call(a), Self::Call(b)) => a == b,
            (Self::PassThrough, Self::PassThrough) => true,
            _ => false,
        }
    }
}

/// One message's redaction cache entry: `originals` is the [`PartKey`] of
/// each part, used to recognize that a later `before_request` call is looking
/// at the exact same source message; `redacted` is the already-scrubbed
/// replacement parts to splice back in on a hit.
struct CachedMessage {
    originals: Vec<PartKey>,
    redacted: Vec<Part>,
}

/// Per-message cache scoped by the caller to one active session. Request
/// assembly receives the full accumulated history as a fresh clone every model
/// call; pointer-identical messages can reuse their scrubbed parts without a
/// process-global cache retaining another session's history.
#[derive(Default)]
pub struct RedactionCache {
    messages: Vec<CachedMessage>,
    /// The learned secrets the entries were scrubbed with: one learned since
    /// makes every entry stale.
    learned: u64,
}

/// Scrub outgoing request messages at the final serialization boundary.
///
/// This is deliberately callable outside the capability hook chain: request
/// assembly may add context after peer `before_request` hooks, and compaction
/// has its own model call path. The pass mutates only the request working copy;
/// durable history is left unchanged.
pub fn scrub_messages(messages: &mut [Message]) -> u32 {
    scrub_messages_cached(messages, &mut RedactionCache::default())
}

/// Scrub outgoing messages while reusing a caller-owned session cache.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub fn scrub_messages_cached(messages: &mut [Message], cache: &mut RedactionCache) -> u32 {
    let mut hits = 0u32;
    let learned = learned::generation();
    if cache.learned != learned {
        cache.messages.clear();
        cache.learned = learned;
    }
    // A shorter history than last time (e.g. `/clear`, or compaction
    // collapsing the prefix into a summary) invalidates any cache entries past
    // the new end; the per-message ptr_eq check below catches a changed prefix
    // within the remaining range.
    cache.messages.truncate(messages.len());

    for (i, message) in messages.iter_mut().enumerate() {
        let originals: Vec<PartKey> = message.parts.iter().map(PartKey::of).collect();
        let cache_hit = cache.messages.get(i).is_some_and(|cached| {
            cached.originals.len() == originals.len()
                && cached
                    .originals
                    .iter()
                    .zip(&originals)
                    .all(|(a, b)| a.same(b))
        });
        if cache_hit {
            message.parts.clone_from(&cache.messages[i].redacted);
            continue;
        }
        for part in &mut message.parts {
            hits += redact_part(part);
        }
        let entry = CachedMessage {
            originals,
            redacted: message.parts.clone(),
        };
        if i < cache.messages.len() {
            cache.messages[i] = entry;
        } else {
            cache.messages.push(entry);
        }
    }

    hits
}

const SESSION_STATE_OWNER: &str = "redaction";
const SESSION_CACHE_KEY: &str = "request-cache";

/// Scrub through a cache owned by the active agent session.
pub fn scrub_messages_for_session(
    messages: &mut [Message],
    session_state: &capabilities_core::SessionState,
) -> u32 {
    let cache = session_state.get_or_insert_with(
        SESSION_STATE_OWNER,
        SESSION_CACHE_KEY,
        Mutex::<RedactionCache>::default,
    );
    let mut cache = cache.lock().recover_poisoned();
    scrub_messages_cached(messages, &mut cache)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod tests_guard;

#[cfg(test)]
mod tests_supplements;
