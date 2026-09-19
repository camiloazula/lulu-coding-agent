//! Redaction capability — scrubs credential-like secrets and PII from text
//! crossing the model boundary, in BOTH directions:
//!
//! - [`scrub_messages`] is the mandatory request-serialization boundary pass:
//!   it scrubs outgoing message text (`Text` and `ToolResult` parts, and the
//!   string values inside `ToolCall` arguments, of the per-request working
//!   copy) so a secret never reaches the provider OR the telemetry span;
//! - [`scrub_text`] applies the same pass to a free-standing string (the
//!   agent's tool-span payloads);
//! - [`Capability::after_tool`] scrubs a tool result before it enters context /
//!   history.
//!
//! `Thinking` parts are deliberately left untouched — rewriting their content
//! invalidates the Anthropic extended-thinking signature (a 400 on replay).
//!
//! Detection is a curated, **compile-checked Rust ruleset** (a `Kind` enum +
//! regex table, translated from the gitleaks/biip coverage rather than depending
//! on an immature crate). Credit cards are gated by a Luhn check and phone
//! numbers by a conservative E.164-shaped check; public-IP detection skips
//! private/loopback ranges. A Shannon-entropy pass for prefix-less secrets is
//! **opt-in** (off by default — it garbles a coding agent's
//! hashes/base64/minified code). Person-name detection is intentionally out of
//! scope (no lean pure-Rust NER).

use std::borrow::Cow;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, CapabilityKind};
use model::{Message, Part};
use regex::Regex;

mod entropy;
mod kind;
mod redacting_model;
mod validated;

pub use redacting_model::RedactingModel;

use entropy::ENTROPY_ON;
use kind::{leak_placeholder, Kind};
use validated::PHONE_ON;

// ── Whole-match regex ruleset ──────────────────────────────────────────────
//
// Each `(Kind, pattern)` redacts its entire match to `[redacted:<kind>]`. RE2
// syntax only (Rust `regex` has no lookaround/backreferences) — the
// `all_patterns_compile` test fails the build on a bad one. Order matters where
// patterns overlap: `AnthropicKey` (`sk-ant-…`) precedes `OpenAiKey` (`sk-…`),
// so an already-redacted Anthropic key isn't re-matched.

#[rustfmt::skip]
const RULES: &[(Kind, &str)] = &[
    (Kind::PrivateKey, r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----"),
    (Kind::AwsAccessKey, r"\b(?:AKIA|ASIA|AGPA|AIDA|AROA|ANPA|ANVA|A3T)[0-9A-Z]{16}\b"),
    (Kind::GithubToken, r"\b(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{40,})\b"),
    (Kind::GitlabToken, r"\bglpat-[A-Za-z0-9_\-]{20,}\b"),
    (Kind::SlackToken, r"\bxox[baprs]-[A-Za-z0-9-]{10,}\b"),
    (Kind::StripeKey, r"\b(?:sk|rk|pk)_live_[A-Za-z0-9]{16,}\b"),
    (Kind::SendgridKey, r"\bSG\.[A-Za-z0-9_\-]{16,}\.[A-Za-z0-9_\-]{16,}\b"),
    (Kind::TwilioSid, r"\b(?:SK|AC)[0-9a-fA-F]{32}\b"),
    (Kind::GoogleApiKey, r"\bAIza[0-9A-Za-z_\-]{35}\b"),
    (Kind::GoogleOauth, r"\bya29\.[0-9A-Za-z_\-]{20,}\b"),
    (Kind::AnthropicKey, r"\bsk-ant-[A-Za-z0-9_\-]{20,}\b"),
    (Kind::OpenAiKey, r"\bsk-(?:proj-)?[A-Za-z0-9_\-]{20,}\b"),
    (Kind::NpmToken, r"\bnpm_[A-Za-z0-9]{36}\b"),
    (Kind::PypiToken, r"\bpypi-[A-Za-z0-9_\-]{16,}\b"),
    (Kind::HuggingFace, r"\bhf_[A-Za-z0-9]{30,}\b"),
    (Kind::DigitalOcean, r"\bdop_v1_[0-9a-f]{64}\b"),
    (Kind::Shopify, r"\bshp(?:at|ca|pa|ss)_[0-9a-fA-F]{32}\b"),
    (Kind::CratesIo, r"\bcio[A-Za-z0-9]{32,}\b"),
    (Kind::Jwt, r"\beyJ[A-Za-z0-9_\-]+\.[A-Za-z0-9_\-]+\.[A-Za-z0-9_\-]+\b"),
    (Kind::BearerToken, r"(?i)\bbearer\s+[A-Za-z0-9._\-]{20,}"),
    (Kind::BasicAuth, r"(?i)\bbasic\s+[A-Za-z0-9+/=]{16,}"),
    (Kind::Ssn, r"\b[0-9]{3}-[0-9]{2}-[0-9]{4}\b"),
    // ConnectionString / UrlCredentials / GenericSecret / Email moved to
    // guard-aware closures below (host allowlist + placeholder rejection).
];

fn compiled_rules() -> &'static [(Kind, Regex)] {
    static RULES_C: OnceLock<Vec<(Kind, Regex)>> = OnceLock::new();
    RULES_C.get_or_init(|| {
        RULES
            .iter()
            .map(|(k, p)| {
                #[allow(
                    clippy::expect_used,
                    reason = "patterns are compile-time constants; a bad one is a build bug the all_patterns_compile test catches"
                )]
                (*k, Regex::new(p).expect("valid redaction regex"))
            })
            .collect()
    })
}

// ── The scrub pipeline ─────────────────────────────────────────────────────

/// Redact secrets + PII from `text` in place. Returns the number of rule *kinds*
/// that matched (for logging). Fail-safe: over-redaction is acceptable; the risk
/// is leaking, so matchers bias toward recall, with validators cutting the worst
/// false positives.
fn redact(text: &mut String) -> u32 {
    let mut hits = 0u32;
    // 1. Whole-match structured rules (run in declared order).
    for (kind, re) in compiled_rules() {
        match re.replace_all(text, regex::NoExpand(leak_placeholder(*kind))) {
            Cow::Borrowed(_) => {}
            Cow::Owned(s) => {
                hits += 1;
                *text = s;
            }
        }
    }
    // 2. Guard-aware + validated matchers. Conn/url before email so an embedded
    //    `pass@host` is not caught as an email; entropy runs last.
    hits += validated::redact_validated(text);
    hits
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

// ── Capability ─────────────────────────────────────────────────────────────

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

pub struct RedactionCapability {}

/// Per-message cache scoped by the caller to one active session. Request
/// assembly receives the full accumulated history as a fresh clone every model
/// call; pointer-identical messages can reuse their scrubbed parts without a
/// process-global cache retaining another session's history.
#[derive(Default)]
pub struct RedactionCache {
    messages: Vec<CachedMessage>,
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
pub fn scrub_messages_cached(messages: &mut [Message], cache: &mut RedactionCache) -> u32 {
    let mut hits = 0u32;
    // A shorter history than last time (e.g. `/clear`, or compaction
    // collapsing the prefix into a summary) invalidates any cache entries past
    // the new end; the per-message ptr_eq check below catches a changed prefix
    // within the remaining range.
    cache.messages.truncate(messages.len());

    for (i, msg) in messages.iter_mut().enumerate() {
        let originals: Vec<PartKey> = msg.parts.iter().map(PartKey::of).collect();
        let cache_hit = cache.messages.get(i).is_some_and(|cached| {
            cached.originals.len() == originals.len()
                && cached
                    .originals
                    .iter()
                    .zip(&originals)
                    .all(|(a, b)| a.same(b))
        });
        if cache_hit {
            msg.parts.clone_from(&cache.messages[i].redacted);
            continue;
        }
        for part in &mut msg.parts {
            hits += redact_part(part);
        }
        let entry = CachedMessage {
            originals,
            redacted: msg.parts.clone(),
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

/// Scrub through a cache owned by the active engine session.
pub fn scrub_messages_for_session(
    messages: &mut [Message],
    session_state: &capabilities_core::SessionState,
) -> u32 {
    let cache = session_state.get_or_insert_with(
        SESSION_STATE_OWNER,
        SESSION_CACHE_KEY,
        Mutex::<RedactionCache>::default,
    );
    let mut cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
    scrub_messages_cached(messages, &mut cache)
}

#[async_trait]
impl Capability for RedactionCapability {
    fn name(&self) -> &'static str {
        "redaction"
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Mandatory
    }

    fn description(&self) -> &'static str {
        "Secret redaction."
    }

    fn configure(&self, cfg: &config::Config) {
        configure_from(cfg);
    }

    fn default_config(&self) -> serde_json::Map<String, serde_json::Value> {
        // Entropy is opt-in (it garbles a coding agent's code/hashes); the
        // structured rules are always on.
        let mut m = serde_json::Map::new();
        m.insert("entropy".into(), serde_json::Value::String("false".into()));
        m.insert("phone".into(), serde_json::Value::String("false".into()));
        m
    }

    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
        name: &str,
        _args: &serde_json::Value,
        result: &mut String,
    ) {
        let hits = redact(result);
        if hits > 0 {
            tracing::debug!(
                tool = name,
                pattern_kinds = hits,
                "redacted secrets from tool result"
            );
        }
    }
}

/// Seed the opt-in entropy flag from config at boot (mirrors how `thinking` /
/// `browser` seed their process-global state). Called from `main.rs`.
pub fn configure_from(cfg: &config::Config) {
    ENTROPY_ON.store(
        cfg.capability_config_str("redaction", "entropy", "false") == "true",
        Ordering::Relaxed,
    );
    PHONE_ON.store(
        cfg.capability_config_str("redaction", "phone", "false") == "true",
        Ordering::Relaxed,
    );
}

/// Build the redaction capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(RedactionCapability {})
}

#[cfg(test)]
mod tests;
