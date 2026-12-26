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
//! A text that begins with JSON objects or arrays, as a tool result does, is
//! not scanned as written: its line ends are the two characters `\n`, and a
//! value would run on into the next line. Each string of those documents is
//! decoded and scrubbed as the text it stands for, and every other byte stays
//! (`json.rs`). A value under a key is also read with its key, which may be
//! what makes it a secret, and the whole text is first read for the shapes
//! that can lie across strings.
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
//! `generic_secret`, `email`). That is the mark, and [`find_marks`] finds it
//! again, so that a file is not written with a mark where the real text was.
//! The table of shapes, its masking and its
//! hostile-text tests are the guard's. Five things are this engine's own, and
//! each has rows in its suite:
//!
//! - **Private keys behind a prefix** (`prefixed_keys.rs`): a key each of whose
//!   lines begins with a line number, a file name, a diff's sign or a log's
//!   prefix, as `read`, `grep` and `git diff` write them. The prefixes are taken
//!   off and the guard judges what is left. A key in one column of tabbed text
//!   is read with each tab as a line end.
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

use std::sync::Mutex;

use capabilities_core::RecoverPoisonedLock;
use model::{Message, Part};

mod cache;
mod json;
mod learned;
mod marks;
mod options;
mod prefixed_keys;
mod redacting_model;
mod spans;
mod supplements;

pub use cache::RedactionCache;
pub use learned::{learn_secret, LEARNED_RULE, MIN_LEARNED_SECRET};
pub use marks::find_marks;
pub use options::{options, set_options, Options};
pub use redacting_model::RedactingModel;

use cache::{CachedMessage, PartKey};
use spans::redact;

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
fn redact_part(part: &mut Part) -> u32 {
    match part {
        Part::Text { content } | Part::ToolResult { content, .. } => {
            let mut text = content.to_string();
            let hits = redact(&mut text);
            if hits > 0 {
                *content = text.into();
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
                    .all(|(current, original)| current.same(original))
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
