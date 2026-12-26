//! The scrub of one string: what the secrets guard (`milo_guards::secrets`)
//! finds, replaced by `[redacted:<rule>]`, where `<rule>` is the guard's own
//! stable wire name (`api_key`, `cloud_key`, `generic_secret`). The JSON
//! objects and arrays that begin a string are read string by string
//! (`json.rs`), any other text as plain text.
//!
//! The table of shapes lives in the guard, with its masking and hostile-text
//! tests; this module only decides which findings to scrub and replaces them.

use std::cmp::Reverse;
use std::ops::Range;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use milo_guards::secrets::{find_high_entropy, find_spans, Rule, Span};
use regex::Regex;

use crate::marks::mark;
use crate::{prefixed_keys, supplements};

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

/// How many strings deep a JSON document is still read as one; a text nested
/// further is read as plain text. An escape written as `\u005c` grows by a few
/// bytes a level, so the size of a text does not bound its depth.
const MAX_NESTING: u8 = 8;

/// What a scrub took out, across a text and every string inside it.
#[derive(Default)]
pub(super) struct Matched {
    rules: Vec<Rule>,
    learned: bool,
}

impl Matched {
    pub(super) fn add(&mut self, rule: Rule) {
        if !self.rules.contains(&rule) {
            self.rules.push(rule);
        }
    }

    pub(super) fn merge(&mut self, other: Self) {
        self.learned |= other.learned;
        for rule in other.rules {
            self.add(rule);
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        !self.learned && self.rules.is_empty()
    }

    /// The number of rules that matched, the learned secrets counted as one.
    fn count(&self) -> u32 {
        u32::try_from(self.rules.len())
            .unwrap_or(u32::MAX)
            .saturating_add(u32::from(self.learned))
    }
}

/// Scrub every finding of the guard (and, when switched on, the entropy pass)
/// in `text`, in place. Returns the number of rules that matched, for logging.
///
/// Fail-safe: a secret the guard cannot read is not found, and what it finds is
/// replaced in whole, so no byte of a found secret stays in the text.
pub(super) fn redact(text: &mut String) -> u32 {
    let mut matched = Matched::default();
    scrub(text, &mut matched, 0);
    matched.count()
}

/// [`redact`] for a text `nesting` JSON strings deep, adding what it took out
/// to `matched`.
pub(super) fn scrub(text: &mut String, matched: &mut Matched, nesting: u8) {
    // A value lulu handed a server first: it is known exactly, whatever its
    // shape, and the guard then reads text that no longer holds it.
    matched.learned |= crate::learned::scrub(text);
    if nesting >= MAX_NESTING || !crate::json::scrub(text, matched, nesting) {
        scrub_plain(text, matched);
    }
}

/// Scrub `text` as plain text: as one string, whatever it holds.
pub(super) fn scrub_plain(text: &mut String, matched: &mut Matched) {
    let spans = findings(text);
    replace(text, &spans, matched);
}

/// Scrub the shaped secrets that can lie across the strings of a document, or
/// need the key beside their string: a private key split over lines or array
/// items, and a cloud key, API key or registry login the guard knows by what
/// is written around it. For a text that is then read string by string.
///
/// A span of the last three that may reach outside one string is left to that
/// reading: its mark would break the document. So is a private key that does
/// not reach outside one. Returns whether it took any out.
pub(super) fn scrub_across_strings(text: &mut String, matched: &mut Matched) -> bool {
    let mut spans = find_spans(text);
    for span in &mut spans {
        // A password before a key that runs on into it is one span with the
        // key: it begins at the key here, and the password is its string's.
        if span.rule == Rule::PrivateKey {
            span.start += text[span.start..span.end].find("----").unwrap_or(0);
        }
    }
    spans.retain(|span| match span.rule {
        // A key inside one string is left to that string's reading, which has
        // the lines as they are (`prefixed_keys` also ends one at a tab, as the
        // guard does at a written `\t`): here the guard may see only the first
        // of them, and a mark over the opening would hide the rest from that
        // reading.
        Rule::PrivateKey => leaves_its_string(&text[key_opening(text, span)..span.end]),
        Rule::CloudKey | Rule::ApiKey | Rule::BasicAuth => {
            is_within_a_string(&text[span.start..span.end]) && is_scrubbed(text, span)
        }
        Rule::ConnectionString
        | Rule::UrlCredentials
        | Rule::Jwt
        | Rule::BearerToken
        | Rule::GenericSecret
        | Rule::CreditCard
        | Rule::GovernmentId
        | Rule::Email
        | Rule::Phone
        | Rule::PublicIp => false,
    });
    replace(text, &spans, matched);
    !spans.is_empty()
}

/// Where the key found at `span` opens: at the span, or, for a `PuTTY` file,
/// whose span is its private lines, at the `Private-Lines` above them.
fn key_opening(text: &str, span: &Span) -> usize {
    if text[span.start..].starts_with("----") {
        span.start
    } else {
        text[..span.start].rfind("Private-Lines").unwrap_or(0)
    }
}

/// Whether `found`, a part of a document's text, holds a quote that no
/// backslash escapes, and so goes on past the string it begins in.
fn leaves_its_string(found: &str) -> bool {
    let mut escaped = false;
    found.chars().any(|ch| {
        let ends_a_string = ch == '"' && !escaped;
        escaped = ch == '\\' && !escaped;
        ends_a_string
    })
}

/// Whether `found`, a part of a document's text, lies inside one string: it
/// holds no quote, no escape, nothing that stands between values, and more
/// than a bare number does.
fn is_within_a_string(found: &str) -> bool {
    let leaves =
        |ch: char| matches!(ch, '"' | '\\' | ',' | '[' | ']' | '{' | '}') || ch.is_whitespace();
    !found.contains(leaves)
        && found
            .bytes()
            .any(|byte| !matches!(byte, b'0'..=b'9' | b'-' | b'+' | b'.' | b'e' | b'E'))
}

/// The characters that show nothing and that the guard reads past.
const INVISIBLE: [char; 8] = [
    '\u{200b}', '\u{200c}', '\u{200d}', '\u{2060}', '\u{feff}', '\u{ad}', '\u{34f}', '\u{180e}',
];

/// The rule of the secret that is `assignment[value]`, invisible characters
/// around it aside, where `assignment` is a key and its value as written
/// (`"password": "…"`). A secret that is only a part of the value does not
/// count: a key such as `text` would hand the whole of a long value to the
/// mark.
pub(super) fn named_secret(assignment: &str, value: &Range<usize>) -> Option<Rule> {
    let invisible = |rest: &str| rest.chars().all(|ch| INVISIBLE.contains(&ch));
    find_spans(assignment)
        .into_iter()
        .find(|span| {
            span.start >= value.start
                && span.end <= value.end
                && invisible(&assignment[value.start..span.start])
                && invisible(&assignment[span.end..value.end])
                && is_scrubbed(assignment, span)
        })
        .map(|span| span.rule)
}

/// What the scrub takes out of a plain text, in order and apart.
fn findings(text: &str) -> Vec<Span> {
    let mut spans = find_spans(text);
    spans.retain(|span| is_scrubbed(text, span));
    let mut guessed = supplements::find(text);
    if ENTROPY_ON.load(Ordering::Relaxed) {
        guessed.extend(find_high_entropy(text, ENTROPY_BITS));
    }
    // The guard's own verdict too, on lines it could not read as they stand.
    let behind_prefixes = prefixed_keys::find(text);
    if !behind_prefixes.is_empty() || !guessed.is_empty() {
        spans.extend(behind_prefixes);
        spans = merge(spans, guessed);
    }
    spans
}

/// Whether the scrub takes out what the guard found at `span`.
fn is_scrubbed(text: &str, span: &Span) -> bool {
    (PHONE_ON.load(Ordering::Relaxed) || span.rule != Rule::Phone) && !stays_readable(text, span)
}

/// Put each span's mark where it was.
fn replace(text: &mut String, spans: &[Span], matched: &mut Matched) {
    if spans.is_empty() {
        return;
    }
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for span in spans {
        out.push_str(&text[last..span.start]);
        out.push_str(&mark(span.rule.name()));
        last = span.end;
        matched.add(span.rule);
    }
    out.push_str(&text[last..]);
    *text = out;
}

/// The guard's spans and the guessed ones (the supplements' and the entropy
/// pass's), in order and apart. Where two
/// overlap they become one span that covers both, with the guard's rule, so
/// no part of either stays in the text. Of two of the guard's that begin
/// together (a value on a key's opening line, and the key), the longer names it.
fn merge(found: Vec<Span>, guessed: Vec<Span>) -> Vec<Span> {
    let mut all: Vec<(Span, bool)> = found
        .into_iter()
        .map(|span| (span, true))
        .chain(guessed.into_iter().map(|span| (span, false)))
        .collect();
    all.sort_by_key(|(span, _)| (span.start, Reverse(span.end)));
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
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-' | b'.'))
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
fn host_after(rest: &str) -> Option<&str> {
    let host = rest.strip_prefix('@')?;
    let end = host
        .find(|ch: char| ch.is_whitespace() || matches!(ch, ':' | '/' | '?'))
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
