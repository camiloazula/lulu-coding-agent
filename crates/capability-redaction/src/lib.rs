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
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, CapabilityKind};
use model::{Message, Part};
use regex::Regex;

// ── Kinds (single source of truth for the `[redacted:<kind>]` label) ───────

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    PrivateKey,
    AwsAccessKey,
    GithubToken,
    GitlabToken,
    SlackToken,
    StripeKey,
    SendgridKey,
    TwilioSid,
    GoogleApiKey,
    GoogleOauth,
    AnthropicKey,
    OpenAiKey,
    NpmToken,
    PypiToken,
    HuggingFace,
    DigitalOcean,
    Shopify,
    CratesIo,
    Jwt,
    BearerToken,
    BasicAuth,
    ConnectionString,
    UrlCredentials,
    GenericSecret,
    Email,
    Ssn,
    CreditCard,
    Phone,
    IpAddress,
    HighEntropy,
}

impl Kind {
    fn as_str(self) -> &'static str {
        match self {
            Kind::PrivateKey => "private-key",
            Kind::AwsAccessKey => "aws-access-key",
            Kind::GithubToken => "github-token",
            Kind::GitlabToken => "gitlab-token",
            Kind::SlackToken => "slack-token",
            Kind::StripeKey => "stripe-key",
            Kind::SendgridKey => "sendgrid-key",
            Kind::TwilioSid => "twilio-sid",
            Kind::GoogleApiKey => "google-api-key",
            Kind::GoogleOauth => "google-oauth",
            Kind::AnthropicKey => "anthropic-key",
            Kind::OpenAiKey => "api-key",
            Kind::NpmToken => "npm-token",
            Kind::PypiToken => "pypi-token",
            Kind::HuggingFace => "huggingface-token",
            Kind::DigitalOcean => "digitalocean-token",
            Kind::Shopify => "shopify-token",
            Kind::CratesIo => "crates-io-token",
            Kind::Jwt => "jwt",
            Kind::BearerToken => "bearer-token",
            Kind::BasicAuth => "basic-auth",
            Kind::ConnectionString => "connection-string",
            Kind::UrlCredentials => "url-credentials",
            Kind::GenericSecret => "secret",
            Kind::Email => "email",
            Kind::Ssn => "ssn",
            Kind::CreditCard => "credit-card",
            Kind::Phone => "phone",
            Kind::IpAddress => "ip",
            Kind::HighEntropy => "high-entropy",
        }
    }

    fn placeholder(self) -> String {
        format!("[redacted:{}]", self.as_str())
    }
}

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

// ── Validated matchers (candidate regex + a checksum/parse gate) ───────────

/// One-off cached compile for the validated matchers' candidate regexes.
fn candidate(re: &'static str) -> &'static Regex {
    static CACHE: OnceLock<Mutex<HashMap<&'static str, &'static Regex>>> = OnceLock::new();
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut g = map.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(r) = g.get(re) {
        return r;
    }
    #[allow(clippy::expect_used, reason = "constant pattern, covered by tests")]
    let leaked: &'static Regex = Box::leak(Box::new(Regex::new(re).expect("valid regex")));
    g.insert(re, leaked);
    leaked
}

/// `Regex::replace_all` with a validating decision, but allocating a new
/// `String` only once the FIRST candidate is actually accepted. `decide`
/// returns `Some(replacement)` to substitute the whole match, `None` to keep it
/// verbatim. When every match is rejected — the common case for the broad PII
/// nets (every RFC1918 IP, every `example.com` email, every 13–19 digit run) —
/// this returns `Cow::Borrowed(text)` with zero allocation, instead of the
/// full-length throwaway copy the closure form of `replace_all` always builds on
/// any match. Sets `changed` on the first real substitution.
fn replace_validated<'t>(
    re: &Regex,
    text: &'t str,
    changed: &Cell<bool>,
    decide: impl Fn(&regex::Captures) -> Option<&'static str>,
) -> Cow<'t, str> {
    let mut out: Option<String> = None;
    let mut last = 0;
    for caps in re.captures_iter(text) {
        let Some(m) = caps.get(0) else { continue };
        let Some(rep) = decide(&caps) else { continue };
        let buf = out.get_or_insert_with(|| String::with_capacity(text.len()));
        // Copy everything since the last substitution (including any rejected
        // matches in between) verbatim, then the placeholder.
        buf.push_str(&text[last..m.start()]);
        buf.push_str(rep);
        last = m.end();
        changed.set(true);
    }
    match out {
        Some(mut buf) => {
            buf.push_str(&text[last..]);
            Cow::Owned(buf)
        }
        None => Cow::Borrowed(text),
    }
}

/// Replace card-shaped digit runs (13–19 digits, optionally space/dash grouped)
/// only when they pass a Luhn check — so random numeric IDs aren't scrubbed.
fn redact_cards<'t>(text: &'t str, changed: &Cell<bool>) -> Cow<'t, str> {
    replace_validated(candidate(r"\b(?:\d[ -]?){13,19}\b"), text, changed, |c| {
        let digits: Vec<u8> = c[0].bytes().filter(u8::is_ascii_digit).collect();
        ((13..=19).contains(&digits.len()) && luhn3::valid(&digits))
            .then(|| leak_placeholder(Kind::CreditCard))
    })
}

/// Phone redaction is OPT-IN (off by default). Phone-shaped strings commonly
/// appear in docs/examples, and the payoff (phone PII in tool output) is low.
/// Seeded by [`configure_from`].
static PHONE_ON: AtomicBool = AtomicBool::new(false);

/// Replace `+`-prefixed phone-shaped runs only when they look like E.164.
/// Conservative: requires the leading `+`, so bare digit runs (timestamps, IDs)
/// are never touched. No-op unless [`PHONE_ON`].
fn redact_phones<'t>(text: &'t str, changed: &Cell<bool>) -> Cow<'t, str> {
    if !PHONE_ON.load(Ordering::Relaxed) {
        return Cow::Borrowed(text);
    }
    replace_validated(
        candidate(r"\+[0-9][0-9 .\-()]{7,}[0-9]"),
        text,
        changed,
        |c| is_e164_shaped(&c[0]).then(|| leak_placeholder(Kind::Phone)),
    )
}

fn is_e164_shaped(s: &str) -> bool {
    let digits: String = s.chars().filter(char::is_ascii_digit).collect();
    (8..=15).contains(&digits.len()) && s.trim_start().starts_with('+') && !digits.starts_with('0')
}

/// Replace IPv4 addresses, skipping private/loopback/link-local/reserved ranges
/// (a coding agent's output is full of `127.0.0.1`/`0.0.0.0`/RFC1918).
fn redact_ips<'t>(text: &'t str, changed: &Cell<bool>) -> Cow<'t, str> {
    replace_validated(
        candidate(r"\b(?:[0-9]{1,3}\.){3}[0-9]{1,3}\b"),
        text,
        changed,
        |c| {
            matches!(c[0].parse::<std::net::Ipv4Addr>(), Ok(ip) if is_public_v4(ip))
                .then(|| leak_placeholder(Kind::IpAddress))
        },
    )
}

fn is_public_v4(ip: std::net::Ipv4Addr) -> bool {
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || (ip.octets()[0] == 100 && (ip.octets()[1] & 0xC0) == 64))
}

// ── Guard-aware closures (host allowlist / placeholder rejection) ──────────

/// RFC 2606 / 6761 reserved + loopback/private hosts that legitimately appear in
/// docs/examples — emails and connection strings on these are NOT redacted, so
/// `postgres://user:password@localhost` in a README stays readable.
#[allow(
    clippy::case_sensitive_file_extension_comparisons,
    reason = "`h` is already lowercased; these are DNS suffixes, not file extensions"
)]
fn is_reserved_host(host: &str) -> bool {
    let h = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if h == "localhost"
        || h.ends_with(".localhost")
        || h.ends_with(".local")
        || h.ends_with(".test")
        || h.ends_with(".invalid")
        || h.ends_with(".example")
        || matches!(h.as_str(), "example.com" | "example.org" | "example.net")
        || h.ends_with(".example.com")
        || h.ends_with(".example.org")
        || h.ends_with(".example.net")
    {
        return true;
    }
    // A literal private/loopback IP host is also example-safe.
    h.parse::<std::net::Ipv4Addr>()
        .is_ok_and(|ip| !is_public_v4(ip))
}

/// A captured assignment value that is obviously a placeholder / reference, not a
/// real secret — so the generic rule doesn't scrub example config or env wiring
/// (`${X}`, `process.env.X`, `your-key-here`, `REPLACE_ME`, `undefined`).
fn is_placeholder_value(v: &str) -> bool {
    let lv = v.to_ascii_lowercase();
    v.starts_with("${")
        || v.starts_with('<')
        || lv.starts_with("process.env")
        || lv.starts_with("your-")
        || lv.starts_with("your_")
        || lv.starts_with("[redacted")
        || lv.ends_with("-here")
        || lv.ends_with("_here")
        || lv.contains("replace")
        || lv.contains("changeme")
        || lv.contains("xxxx")
        || matches!(
            lv.as_str(),
            "undefined" | "null" | "none" | "true" | "false"
        )
}

fn redact_emails<'t>(text: &'t str, changed: &Cell<bool>) -> Cow<'t, str> {
    replace_validated(
        candidate(r"\b[A-Za-z0-9._%+\-]+@[A-Za-z0-9.\-]+\.[A-Za-z]{2,}\b"),
        text,
        changed,
        |c| {
            let host = c[0].rsplit('@').next().unwrap_or("");
            (!is_reserved_host(host)).then(|| leak_placeholder(Kind::Email))
        },
    )
}

/// Redact `scheme://user:pass@host…` only when `host` isn't a docs/example host.
fn redact_authed_url<'t>(
    text: &'t str,
    re: &'static str,
    kind: Kind,
    changed: &Cell<bool>,
) -> Cow<'t, str> {
    replace_validated(candidate(re), text, changed, |c| {
        let host = c.get(1).map_or("", |m| m.as_str());
        (!is_reserved_host(host)).then(|| leak_placeholder(kind))
    })
}

fn redact_conn_strings<'t>(text: &'t str, changed: &Cell<bool>) -> Cow<'t, str> {
    redact_authed_url(
        text,
        r"\b(?:postgres(?:ql)?|mysql|mongodb(?:\+srv)?|redis|amqp)://[^\s:@/]+:[^\s:@/]+@([^\s:/?]+)\S*",
        Kind::ConnectionString,
        changed,
    )
}

fn redact_url_creds<'t>(text: &'t str, changed: &Cell<bool>) -> Cow<'t, str> {
    redact_authed_url(
        text,
        r"\b(?:https?|ftp)://[^\s:@/]+:[^\s:@/]+@([^\s:/?]+)\S*",
        Kind::UrlCredentials,
        changed,
    )
}

/// Generic `keyword[:=]value` secret. The keyword may be a SUFFIX of a longer
/// identifier (`DD_API_KEY`, `AWS_SECRET_ACCESS_KEY`, `AccountKey`), and the
/// value is rejected when it's an obvious placeholder/reference.
fn redact_generic<'t>(text: &'t str, changed: &Cell<bool>) -> Cow<'t, str> {
    replace_validated(
        candidate(
            r#"(?i)\b[A-Za-z0-9_]*(?:password|passwd|pwd|secret|api[_-]?key|api[_-]?token|access[_-]?key|access[_-]?token|auth[_-]?token|client[_-]?secret|private[_-]?token|account[_-]?key)\b\s*[:=]\s*["']?([^\s"']{6,})["']?"#,
        ),
        text,
        changed,
        |c| {
            let value = c.get(1).map_or("", |m| m.as_str());
            (!is_placeholder_value(value)).then(|| leak_placeholder(Kind::GenericSecret))
        },
    )
}

// ── Opt-in Shannon-entropy pass ────────────────────────────────────────────

/// Whether the entropy pass runs. OFF by default — over a coding agent's output
/// it false-positives on hashes/base64/UUIDs/minified code. Seeded from config
/// at boot via [`configure_from`].
static ENTROPY_ON: AtomicBool = AtomicBool::new(false);

const ENTROPY_MIN_LEN: usize = 20;
const ENTROPY_MIN_BITS: f64 = 4.0;

fn shannon_bits_per_char(s: &str) -> f64 {
    let mut counts = [0u32; 256];
    let mut n = 0u32;
    for b in s.bytes() {
        counts[b as usize] += 1;
        n += 1;
    }
    if n == 0 {
        return 0.0;
    }
    let n = f64::from(n);
    counts
        .iter()
        .filter(|&&c| c > 0)
        .map(|&c| {
            let p = f64::from(c) / n;
            -p * p.log2()
        })
        .sum()
}

/// A token looks secret-ish: long, high-entropy, key-charset, and NOT an obvious
/// non-secret (pure hex hash, path). Conservative on purpose.
fn looks_secret(tok: &str) -> bool {
    if tok.chars().count() < ENTROPY_MIN_LEN {
        return false;
    }
    if !tok
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'+' | b'/'))
    {
        return false; // has path sep / punctuation → not a bare token
    }
    if tok.bytes().all(|b| b.is_ascii_hexdigit()) {
        return false; // git SHAs, md5/sha hashes
    }
    let has_upper = tok.bytes().any(|b| b.is_ascii_uppercase());
    let has_lower = tok.bytes().any(|b| b.is_ascii_lowercase());
    let has_digit = tok.bytes().any(|b| b.is_ascii_digit());
    // Mixed charset (digits, or both cases) AND high entropy.
    (has_digit || has_upper && has_lower) && shannon_bits_per_char(tok) >= ENTROPY_MIN_BITS
}

fn redact_entropy<'t>(text: &'t str, changed: &Cell<bool>) -> Cow<'t, str> {
    if !ENTROPY_ON.load(Ordering::Relaxed) {
        return Cow::Borrowed(text);
    }
    // Split on whitespace, redact qualifying tokens, rejoin with single spaces
    // (entropy is a coarse net; exact whitespace fidelity isn't a goal).
    let mut out = String::with_capacity(text.len());
    for (i, tok) in text.split_whitespace().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        if looks_secret(tok) {
            changed.set(true);
            out.push_str(&Kind::HighEntropy.placeholder());
        } else {
            out.push_str(tok);
        }
    }
    Cow::Owned(out)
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
    //    `pass@host` isn't caught as an email; entropy last.
    for f in [
        redact_generic,
        redact_conn_strings,
        redact_url_creds,
        redact_emails,
        redact_ips,
        redact_cards,
        redact_phones,
        redact_entropy,
    ] {
        if apply(text, f) {
            hits += 1;
        }
    }
    hits
}

/// Run one validated matcher over `text`, writing back and reporting a change.
/// The matchers replace via a closure, which forces a `Cow::Owned` even when a
/// candidate matched but was rejected by validation (placeholder value,
/// reserved host, failed Luhn/E.164 check, …) — so the `Cow` discriminant
/// alone can't signal a REAL change. Each matcher sets `changed` itself, from
/// inside the closure, only on an actual substitution; that's the single
/// source of truth here instead of a post-hoc `new == *text` comparison
/// (a full second scan of `text`, redundant with the regex pass that just ran).
/// Returns `true` (and overwrites `text`) only on a real change.
fn apply(text: &mut String, f: impl for<'a> Fn(&'a str, &Cell<bool>) -> Cow<'a, str>) -> bool {
    let changed = Cell::new(false);
    let new = f(text, &changed);
    if changed.get() {
        *text = new.into_owned();
    }
    changed.get()
}

/// `NoExpand` needs a `&str`; intern each kind's placeholder once so we hand it a
/// `'static` reference without per-call allocation.
fn leak_placeholder(kind: Kind) -> &'static str {
    static CACHE: OnceLock<Mutex<HashMap<&'static str, &'static str>>> = OnceLock::new();
    let map = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut g = map.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(s) = g.get(kind.as_str()) {
        return s;
    }
    let leaked: &'static str = Box::leak(kind.placeholder().into_boxed_str());
    g.insert(kind.as_str(), leaked);
    leaked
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
mod tests {
    use super::*;

    static OPTION_LOCK: Mutex<()> = Mutex::new(());

    fn reset_options() {
        ENTROPY_ON.store(false, Ordering::Relaxed);
        PHONE_ON.store(false, Ordering::Relaxed);
    }

    fn scrub(s: &str) -> String {
        let mut t = s.to_string();
        redact(&mut t);
        t
    }

    fn fixture(parts: &[&str]) -> String {
        parts.concat()
    }

    fn fake_aws_key() -> String {
        fixture(&["AKIA", "IOSFODNN7", "EXAMPLE"])
    }

    fn fake_github_token() -> String {
        fixture(&["ghp_", "0123456789abcdefghijkl", "mnopqrstuvwxyz1"])
    }

    fn fake_anthropic_key() -> String {
        fixture(&["sk-ant-", "abcdefghijklmnopqrstuvwxyz", "0123"])
    }

    fn fake_openai_key() -> String {
        fixture(&["sk-", "abcdefghijklmnopqrstuvwxyz", "0123"])
    }

    fn fake_npm_token() -> String {
        fixture(&["npm_", "aB3dEf6GhIjKlM9nOpQr", "StUvWxYz12cD3456"])
    }

    fn fake_pypi_token() -> String {
        fixture(&["pypi-", "AgEIcHlwaS5vcmcC", "JDk2YzZmZWQ4LTk1MjA"])
    }

    fn fake_password_assignment() -> String {
        "password=fixture-secret-value".to_string()
    }

    #[test]
    fn all_patterns_compile() {
        assert_eq!(compiled_rules().len(), RULES.len());
    }

    #[test]
    fn redaction_is_mandatory_not_toggleable_open_capability() {
        assert_eq!(register().kind(), CapabilityKind::Mandatory);
    }

    #[test]
    fn configure_seeds_phone_flag_from_config() {
        let _guard = OPTION_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        reset_options();
        let mut cfg = config::Config::default();
        cfg.set_capability_config_str("redaction", "phone", "true");

        RedactionCapability {}.configure(&cfg);

        assert!(scrub("Call +12025550199 anytime").contains("[redacted:phone]"));
        reset_options();
    }

    #[test]
    fn redacts_structured_secrets() {
        assert!(scrub(&format!("key={} x", fake_aws_key())).contains("[redacted:aws-access-key]"));
        assert!(scrub(&fake_github_token()).contains("[redacted:github-token]"));
        assert!(scrub(&fake_anthropic_key()).contains("[redacted:anthropic-key]"));
        assert!(scrub(&fake_openai_key()).contains("[redacted:api-key]"));
        assert!(scrub("Authorization: Bearer abcdef0123456789abcdef0123")
            .contains("[redacted:bearer-token]"));
        // Real (non-reserved) host → redacted.
        assert!(scrub("postgres://user:fixture-pass@db.acme-corp.io/app")
            .contains("[redacted:connection-string]"));
        assert!(scrub(&fake_password_assignment()).contains("[redacted:secret]"));
        assert!(scrub("ping me at jane.doe@acme-corp.io ok").contains("[redacted:email]"));
        assert!(scrub("ssn 123-45-6789 here").contains("[redacted:ssn]"));
    }

    #[test]
    fn precision_keeps_examples_and_placeholders() {
        let _guard = OPTION_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        reset_options();
        // Reserved/example hosts (RFC 2606) stay readable.
        for keep in [
            "Connect with postgres://user:password@localhost:5432/mydb",
            "curl https://user:pass@api.example.com/v1/ping",
            "// Copyright (c) 2021 Jane Doe <jane.doe@example.com>",
            // Placeholder / env-reference assignment values.
            r#"api_key = "your-api-key-here""#,
            "client_secret: ${CLIENT_SECRET}",
            "const x = { auth_token: process.env.AUTH_TOKEN }",
            "api-key=REPLACE_WITH_YOUR_KEY",
            "private_token: undefined",
            // Stripe's public test key + opt-in phone (off by default).
            "Use sk_test_4eC39HqLyjWDarjtT1zdp7dc in the sandbox",
            "Call +12025550199 anytime",
        ] {
            assert!(!scrub(keep).contains("[redacted"), "over-redacted: {keep}");
        }
    }

    // Lazy-alloc `replace_validated`: a REJECTED candidate followed by an
    // ACCEPTED one in the same string must keep the first (and all text between
    // and around) verbatim while redacting only the second — exercising the
    // prefix-copy path that allocates a new String only on the first accepted
    // match.
    #[test]
    fn mixed_reject_then_accept_preserves_rejected_and_surrounding_text() {
        let out = scrub("mail jane@example.com then bob@acme-corp.io done");
        assert!(
            out.contains("jane@example.com"),
            "reserved-host email kept: {out}"
        );
        assert!(
            out.contains("[redacted:email]"),
            "real email redacted: {out}"
        );
        assert!(
            !out.contains("bob@acme-corp.io"),
            "real email must be gone: {out}"
        );
        assert!(
            out.contains("mail ") && out.contains(" then ") && out.contains(" done"),
            "surrounding + between text intact: {out}"
        );
    }

    #[test]
    fn recall_catches_suffix_keywords_and_vendor_prefixes() {
        for redact in &[
            // Keyword as a suffix of a longer identifier.
            "aws_secret = wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_string(),
            "DD_API_KEY=8f7e6d5c4b3a29180716253443526170aabbccdd".to_string(),
            "AccountKey=Zm9vYmFyYmF6cXV4Y29ycmVjdGhvcnNlYmF0dGVyeTEy".to_string(),
            // Vendor prefixes.
            format!("token {}", fake_npm_token()),
            format!("upload {}", fake_pypi_token()),
            "HF hf_aBcDeFgHiJkLmNoPqRsTuVwXyZ0123456789AB".to_string(),
            "DO dop_v1_8a7b6c5d4e3f2a1b0c9d8e7f6a5b4c3d2e1f0a9b8c7d6e5f4a3b2c1d0e9f8a7b"
                .to_string(),
        ] {
            assert!(scrub(redact).contains("[redacted"), "leaked: {redact}");
        }
    }

    #[test]
    fn private_key_block_is_redacted_keeping_surroundings() {
        let pem = "before\n-----BEGIN OPENSSH PRIVATE KEY-----\nabc\ndef\n-----END OPENSSH PRIVATE KEY-----\nafter";
        let out = scrub(pem);
        assert!(out.contains("[redacted:private-key]"));
        assert!(out.contains("before") && out.contains("after"));
    }

    #[test]
    fn credit_card_only_when_luhn_valid() {
        // 4111 1111 1111 1111 is a valid Visa test number.
        assert!(scrub("card 4111 1111 1111 1111 ok").contains("[redacted:credit-card]"));
        // A random 16-digit run that fails Luhn is left alone.
        assert!(!scrub("id 1234567812345678 ok").contains("[redacted:credit-card]"));
    }

    #[test]
    fn ip_skips_private_keeps_public() {
        let out = scrub("local 127.0.0.1 and 192.168.1.5 and public 8.8.8.8");
        assert!(out.contains("127.0.0.1"), "loopback kept: {out}");
        assert!(out.contains("192.168.1.5"), "rfc1918 kept: {out}");
        assert!(
            out.contains("[redacted:ip]") && !out.contains("8.8.8.8"),
            "public redacted: {out}"
        );
    }

    #[test]
    fn entropy_off_keeps_git_sha() {
        let _guard = OPTION_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        reset_options();
        // With entropy off (default), a git SHA is NOT redacted — critical so the
        // coding agent's view of code isn't garbled.
        assert!(!scrub("commit a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0").contains("[redacted"));
    }

    #[test]
    fn entropy_on_redacts_high_entropy_token() {
        let _guard = OPTION_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        reset_options();
        ENTROPY_ON.store(true, Ordering::Relaxed);
        let out = scrub("token Xk9Qm2Lp7Rt4Wv1Zb8Nc3Yd6 done");
        reset_options();
        assert!(out.contains("[redacted:high-entropy]"), "got: {out}");
    }

    #[test]
    fn redact_part_scrubs_text_not_thinking() {
        let mut t = Part::Text {
            content: format!("key {}", fake_anthropic_key()).into(),
        };
        redact_part(&mut t);
        if let Part::Text { content } = &t {
            assert!(content.contains("[redacted:anthropic-key]"));
        }
        // Thinking is left intact (signature would break).
        let mut th = Part::Thinking {
            content: fake_anthropic_key().into(),
            signature: "sig".to_string(),
        };
        assert_eq!(redact_part(&mut th), 0);
        if let Part::Thinking { content, .. } = &th {
            assert!(content.contains("sk-ant-"), "thinking must be untouched");
        }
    }

    // Regression for the request-boundary cache: every call gets a FRESH clone
    // of the durable history (the real run loop rebuilds the working copy from
    // `history` each iteration), so the cache must recognize "already
    // redacted" via the content `Arc`'s pointer identity, not by index alone.
    // A cache bug here means a secret could either leak or get redundantly
    // re-scanned; this asserts the leak-shaped failure can't happen across
    // cache hits AND that a freshly appended message is still redacted.
    #[test]
    fn scrub_messages_cache_redacts_unchanged_prefix_and_new_tail() {
        REQUEST_CACHE
            .get_or_init(|| Mutex::new(Vec::new()))
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        let history = vec![
            Message::user(format!("api_key={}", fake_anthropic_key())),
            Message::assistant_text("ok, got it"),
        ];

        // Call 1: a fresh clone of `history`, exactly like the real run loop
        // builds the per-iteration working copy.
        let mut messages = history.clone();
        scrub_messages(&mut messages);
        assert!(messages[0].text_content().contains("[redacted"));
        assert_eq!(
            REQUEST_CACHE
                .get()
                .expect("cache initialized")
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len(),
            2
        );

        // Call 2: ANOTHER fresh clone of the unchanged `history` prefix (new
        // `Arc` allocations only at the `Vec`/`Message` shell — `Arc<str>`
        // clone preserves the original content pointer), plus one brand-new
        // message carrying a second secret.
        let mut messages = history;
        messages.push(Message::user(fake_password_assignment()));
        scrub_messages(&mut messages);
        assert!(
            messages[0].text_content().contains("[redacted"),
            "cache-hit message must still be redacted, not the raw secret"
        );
        assert!(
            messages[2].text_content().contains("[redacted"),
            "newly appended message must be redacted"
        );
        assert_eq!(
            REQUEST_CACHE
                .get()
                .expect("cache initialized")
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len(),
            3
        );

        // A shrinking history (e.g. `/clear`) must not panic and must not
        // leave stale cache entries pointing past the new end.
        let mut messages = vec![Message::user("hello")];
        scrub_messages(&mut messages);
        assert_eq!(
            REQUEST_CACHE
                .get()
                .expect("cache initialized")
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .len(),
            1
        );
    }
}
