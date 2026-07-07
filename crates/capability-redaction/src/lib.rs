//! Redaction capability — scrubs credential-like secrets and PII from text
//! crossing the model boundary, in BOTH directions:
//!
//! - [`scrub_messages`] is the mandatory request-serialization boundary pass:
//!   it scrubs outgoing message text (`Text` and `ToolResult` parts of the
//!   per-request working copy) so a secret never reaches the provider OR the
//!   telemetry span;
//! - [`Capability::after_tool`] scrubs a tool result before it enters context /
//!   history.
//!
//! `Thinking` parts are deliberately left untouched — rewriting their content
//! invalidates the Anthropic extended-thinking signature (a 400 on replay).
//!
//! Detection is a curated, **compile-checked Rust ruleset** (a [`Kind`] enum +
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
mod validated;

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
        // Thinking carries an Anthropic signature over its content — rewriting it
        // 400s on replay; Image data is base64 binary; ToolCall args are JSON.
        Part::Thinking { .. } | Part::Image { .. } | Part::ToolCall { .. } => 0,
    }
}

// ── Capability ─────────────────────────────────────────────────────────────

/// The `Arc<str>` content of a redactable part (`Text`/`ToolResult`), or
/// `None` for a part [`redact_part`] passes through untouched
/// (`Thinking`/`Image`/`ToolCall`). Positional placeholder so a per-message
/// cache entry lines up 1:1 with `Message.parts` regardless of part kind.
fn redactable_content(part: &Part) -> Option<Arc<str>> {
    match part {
        Part::Text { content } | Part::ToolResult { content, .. } => Some(Arc::clone(content)),
        Part::Thinking { .. } | Part::Image { .. } | Part::ToolCall { .. } => None,
    }
}

/// One message's redaction cache entry: `originals` is the pre-redaction
/// content `Arc` of each redactable part (`None` for a pass-through part),
/// used to recognize via `Arc::ptr_eq` — not value equality, which would cost
/// as much as just re-redacting — that a later `before_request` call is
/// looking at the exact same source message; `redacted` is the already-
/// scrubbed replacement parts to splice back in on a hit.
struct CachedMessage {
    originals: Vec<Option<Arc<str>>>,
    redacted: Vec<Part>,
}

pub struct RedactionCapability {}

/// Per-message redaction cache, in history order. Request assembly receives the
/// full accumulated history as a fresh clone every model call (the durable
/// history itself is never mutated), so without this the regex pipeline reruns
/// over every already-seen message on every single call. A cache hit,
/// recognized by `Arc::ptr_eq` against the part's own content rather than by
/// index alone, splices in the cached redacted parts instead of re-scanning.
static REQUEST_CACHE: OnceLock<Mutex<Vec<CachedMessage>>> = OnceLock::new();

/// Scrub outgoing request messages at the final serialization boundary.
///
/// This is deliberately callable outside the capability hook chain: request
/// assembly may add context after peer `before_request` hooks, and compaction
/// has its own model call path. The pass mutates only the request working copy;
/// durable history is left unchanged.
pub fn scrub_messages(messages: &mut [Message]) -> u32 {
    let mut hits = 0u32;
    let cache = REQUEST_CACHE.get_or_init(|| Mutex::new(Vec::new()));
    let mut cache = cache.lock().unwrap_or_else(PoisonError::into_inner);
    // A shorter history than last time (e.g. `/clear`, or compaction
    // collapsing the prefix into a summary) invalidates any cache entries past
    // the new end; the per-message ptr_eq check below catches a changed prefix
    // within the remaining range.
    cache.truncate(messages.len());

    for (i, msg) in messages.iter_mut().enumerate() {
        let originals: Vec<Option<Arc<str>>> = msg.parts.iter().map(redactable_content).collect();
        let cache_hit = cache.get(i).is_some_and(|c| {
            c.originals.len() == originals.len()
                && c.originals.iter().zip(&originals).all(|pair| match pair {
                    (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                    (None, None) => true,
                    _ => false,
                })
        });
        if cache_hit {
            msg.parts.clone_from(&cache[i].redacted);
            continue;
        }
        for part in &mut msg.parts {
            hits += redact_part(part);
        }
        let entry = CachedMessage {
            originals,
            redacted: msg.parts.clone(),
        };
        if i < cache.len() {
            cache[i] = entry;
        } else {
            cache.push(entry);
        }
    }

    hits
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
