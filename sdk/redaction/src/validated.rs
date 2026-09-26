use std::borrow::Cow;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock, PoisonError};

use regex::Regex;

use super::entropy::redact_entropy;
use super::kind::{leak_placeholder, Kind};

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
/// Seeded by [`set_options`](crate::set_options).
pub(super) static PHONE_ON: AtomicBool = AtomicBool::new(false);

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

/// Bare `<NAME>_TOKEN=<value>` / `<NAME>_API_KEY=<value>` assignments (env
/// files, CI logs, shell exports) whose keyword is not one of the generic
/// suffixes above — `GITHUB_TOKEN=…`, `NPM_TOKEN=…`. Deliberately narrower
/// than [`redact_generic`] because `_token` is a common identifier suffix in
/// ordinary code: the value must be 16+ credential-shaped characters (no
/// spaces, brackets or call syntax) and contain a digit, so
/// `session_token = generate_session_token()` and `CSRF_TOKEN=on` stay
/// readable while `GITHUB_TOKEN=a1b2…` is scrubbed.
fn redact_token_assignment<'t>(text: &'t str, changed: &Cell<bool>) -> Cow<'t, str> {
    replace_validated(
        candidate(
            r#"(?i)\b[A-Za-z][A-Za-z0-9_]*_(?:token|api[_-]?key)\s*=\s*["']?([A-Za-z0-9_\-./+=]{16,})["']?"#,
        ),
        text,
        changed,
        |c| {
            let value = c.get(1).map_or("", |m| m.as_str());
            let credential_shaped = value.bytes().any(|b| b.is_ascii_digit());
            (credential_shaped && !is_placeholder_value(value))
                .then(|| leak_placeholder(Kind::GenericSecret))
        },
    )
}

/// Apply one validated matcher and overwrite `text` only when it made a real
/// substitution. Matchers set `changed` themselves so rejected candidates do not
/// force a full-string comparison.
fn apply(text: &mut String, f: impl for<'a> Fn(&'a str, &Cell<bool>) -> Cow<'a, str>) -> bool {
    let changed = Cell::new(false);
    let new = f(text, &changed);
    if changed.get() {
        *text = new.into_owned();
    }
    changed.get()
}

pub(super) fn redact_validated(text: &mut String) -> u32 {
    let mut hits = 0;
    for f in [
        redact_generic,
        redact_token_assignment,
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
