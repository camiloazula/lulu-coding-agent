//! The scrub of one string: what the secrets guard (`milo_guards::secrets`)
//! finds, replaced by `[redacted:<rule>]`, where `<rule>` is the guard's own
//! stable wire name (`api_key`, `cloud_key`, `generic_secret`).
//!
//! The table of shapes lives in the guard, with its masking and hostile-text
//! tests; this module only decides which findings to scrub and replaces them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use milo_guards::secrets::{find_high_entropy, find_spans, Rule, Span};
use regex::Regex;

use crate::supplements;

/// Whether the entropy pass runs. OFF by default: over a coding agent's output
/// it false-positives on base64 fixtures, encoded images and minified code.
/// Seeded from config at boot via [`set_options`](crate::set_options).
pub(super) static ENTROPY_ON: AtomicBool = AtomicBool::new(false);

/// Whether phone numbers are scrubbed. OFF by default: they are common in docs
/// and examples, and phone PII in tool output is rare. The guard always finds
/// them; this switch is `redaction`'s own choice about what to scrub.
pub(super) static PHONE_ON: AtomicBool = AtomicBool::new(false);

/// The Shannon bits per character a run needs for the entropy pass to scrub
/// it. 4.0 is what the pass has always used. The guard's page suggests 4.5 for
/// random base64, but a run of 20 characters (the shortest) can reach at most
/// `log2(20)` = 4.32 bits, so 4.5 would never scrub a token shorter than 23
/// characters. The guard already leaves hashes, UUIDs and integrity hashes
/// out of this pass, which is what 4.0 needed a hex check for.
const ENTROPY_BITS: f64 = 4.0;

/// Scrub every finding of the guard (and, when switched on, the entropy pass)
/// in `text`, in place. Returns the number of rules that matched, for logging.
///
/// Fail-safe: a secret the guard cannot read is not found, and what it finds is
/// replaced in whole, so no byte of a found secret stays in the text.
pub(super) fn redact(text: &mut String) -> u32 {
    // A value lulu handed a server first: it is known exactly, whatever its
    // shape, and the guard then reads text that no longer holds it.
    let learned = u32::from(crate::learned::scrub(text));
    let phone_on = PHONE_ON.load(Ordering::Relaxed);
    let mut spans: Vec<Span> = find_spans(text)
        .into_iter()
        .filter(|span| (phone_on || span.rule != Rule::Phone) && !stays_readable(text, span))
        .collect();
    let mut guessed = supplements::find(text);
    if ENTROPY_ON.load(Ordering::Relaxed) {
        guessed.extend(find_high_entropy(text, ENTROPY_BITS));
    }
    if !guessed.is_empty() {
        spans = merge(spans, guessed);
    }
    if spans.is_empty() {
        return learned;
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut rules: Vec<Rule> = Vec::new();
    for span in &spans {
        out.push_str(&text[last..span.start]);
        out.push_str("[redacted:");
        out.push_str(span.rule.name());
        out.push(']');
        last = span.end;
        if !rules.contains(&span.rule) {
            rules.push(span.rule);
        }
    }
    out.push_str(&text[last..]);
    *text = out;
    u32::try_from(rules.len())
        .unwrap_or(u32::MAX)
        .saturating_add(learned)
}

/// The guard's spans and the guessed ones (the supplements' and the entropy
/// pass's), in order and apart. Where two
/// overlap they become one span that covers both, with the guard's rule, so
/// no part of either stays in the text.
fn merge(found: Vec<Span>, guessed: Vec<Span>) -> Vec<Span> {
    let mut all: Vec<(Span, bool)> = found
        .into_iter()
        .map(|span| (span, true))
        .chain(guessed.into_iter().map(|span| (span, false)))
        .collect();
    all.sort_by_key(|(span, _)| (span.start, span.end));
    let mut merged: Vec<(Span, bool)> = Vec::with_capacity(all.len());
    for (span, from_guard) in all {
        match merged.last_mut() {
            Some((last, last_from_guard)) if span.start < last.end => {
                last.end = last.end.max(span.end);
                if from_guard && !*last_from_guard {
                    last.rule = span.rule;
                    *last_from_guard = true;
                }
            }
            _ => merged.push((span, from_guard)),
        }
    }
    merged.into_iter().map(|(span, _)| span).collect()
}

// ── What stays readable ────────────────────────────────────────────────────
//
// The guard finds a value by what it is and judges a stand-in by the shape of
// its whole value, never by a prefix; it also finds a key's published test
// value and a password in an address on a name reserved for examples. The
// scrub has always left three kinds of those readable, because they are what
// documents and tests write on purpose, and the rows of this crate's suite
// pin each one. They are `redaction`'s own, kept as they were; the guard is
// not asked to forget them (its permission use must still ask about them).
//
// An exemption applies to a span only when the WHOLE span is that one thing:
// the guard merges overlapping hits into one span, and a span that holds a
// test key and, beside it, a live key must be scrubbed. The address and stand-in exemptions also read the span's own text once
// more, and a span in which the guard finds anything is never left readable
// (the Stripe key is itself a finding of the guard, so its whole-span match is
// the test).

/// Whether `span` is one of the three things the scrub leaves readable, and
/// nothing else.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn stays_readable(text: &str, span: &Span) -> bool {
    let value = &text[span.start..span.end];
    let exempt = match span.rule {
        // `postgres://user:password@localhost/db`, `https://u:p@api.example.com`:
        // the password of an address on a reserved or private host.
        Rule::ConnectionString | Rule::UrlCredentials => {
            host_after(&text[span.end..]).is_some_and(is_reserved_host)
        }
        // Stripe's published test keys (`sk_test_…`) are no secret: the whole
        // span is one.
        Rule::ApiKey => return stripe_test_key().is_match(value),
        // `NPM_TOKEN=your-npm-token-here-0`, `api-key=REPLACE_WITH_YOUR_KEY`:
        // a value that says it is yours to fill in, one token of a name's
        // alphabet (a `,` or a `:` in it is more than a stand-in).
        Rule::GenericSecret => {
            supplements::is_stand_in(value)
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        }
        Rule::PrivateKey
        | Rule::CloudKey
        | Rule::Jwt
        | Rule::BasicAuth
        | Rule::BearerToken
        | Rule::CreditCard
        | Rule::GovernmentId
        | Rule::Email
        | Rule::Phone
        | Rule::PublicIp => false,
    };
    exempt && find_spans(value).is_empty()
}

/// `sk_test_` or `rk_test_` and 24 to 99 letters and digits, and nothing more.
pub(super) fn stripe_test_key() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        #[expect(clippy::expect_used, reason = "a constant pattern, run by the suite")]
        Regex::new(r"^[sr]k_test_[0-9A-Za-z]{24,99}$").expect("a valid pattern")
    })
}

/// The host of the address whose password ends just before `rest` (`@host…`).
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn host_after(rest: &str) -> Option<&str> {
    let host = rest.strip_prefix('@')?;
    let end = host
        .find(|c: char| c.is_whitespace() || matches!(c, ':' | '/' | '?'))
        .unwrap_or(host.len());
    Some(&host[..end])
}

/// RFC 2606 / 6761 reserved names, `localhost` and a private or loopback IPv4
/// literal: the hosts a doc or an example writes.
fn is_reserved_host(host: &str) -> bool {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    let suffixes = [
        ".localhost",
        ".local",
        ".test",
        ".invalid",
        ".example",
        ".example.com",
        ".example.org",
        ".example.net",
    ];
    if host == "localhost"
        || matches!(host.as_str(), "example.com" | "example.org" | "example.net")
        || suffixes.iter().any(|suffix| host.ends_with(suffix))
    {
        return true;
    }
    host.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| {
        ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified()
    })
}
