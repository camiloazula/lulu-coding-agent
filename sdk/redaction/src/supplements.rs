//! Scrub-only supplements: shapes the scrub replaces that the secrets guard
//! does not find.
//!
//! They are wider than the guard on purpose. A scrub can over-redact (the model
//! sees `[redacted:api_key]` where it was not a key, which costs little); the
//! gate that asks before a `write` must not over-ask. So these never feed the
//! gate: `capability-permission` reads the guard alone. Each supplement says
//! which gap of the guard it covers, and is a row of this crate's suite. A gap
//! the guard closes later is removed from here.

use std::sync::OnceLock;

use milo_guards::secrets::{Rule, Span};
use regex::Regex;

/// The spans of every supplement in `text`, in no particular order (the caller
/// merges them with the guard's).
pub(super) fn find(text: &str) -> Vec<Span> {
    let mut spans = Vec::new();
    if text.contains("sk-") {
        spans.extend(sk_dash_keys(text));
    }
    if text.contains(':') {
        spans.extend(colon_assignments(text));
    }
    spans
}

/// Gap: the guard's `OpenAI` row wants `sk-proj-…` of 40 or more, or `sk-` and
/// exactly 48 characters, so it misses the keys of the services that copy the
/// `sk-` prefix (`OpenRouter` `sk-or-v1-<64 hex>`, `DeepSeek` `sk-<32 hex>`), any
/// other `sk-` key of 20 to 47 characters, and a short `sk-proj-`. Any
/// `sk-` followed by 20 or more characters of a key's alphabet is scrubbed,
/// as the scrub always did, when the run holds a digit: a key is random, and
/// a long kebab name (`sk-circle-fade-dot-child-element`, a CSS class) is not.
/// Rule `api_key`.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn sk_dash_keys(text: &str) -> Vec<Span> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| compiled(r"\bsk-[A-Za-z0-9_\-]{20,}"));
    re.find_iter(text)
        .filter(|found| found.as_str().bytes().any(|b| b.is_ascii_digit()))
        .map(|found| Span {
            rule: Rule::ApiKey,
            start: found.start(),
            end: found.end(),
        })
        .collect()
}

/// Gap: the guard reads an unquoted `name: value` as a secret only when the
/// value has a digit or the name is tied to it with `=`, because in source
/// `password: String` is a field and `token = self.token` is code. A compose
/// or env file writes `POSTGRES_PASSWORD: mysecretpassword`, a value of
/// letters alone, and the guard calls it code.
///
/// The scrub reads it as a secret only for a name in `UPPER_SNAKE` (capitals,
/// digits and `_`) that ends in a word that names one, a value that is the rest
/// of the line (an optional `#` comment aside), one token, and no type, no
/// reference and no stand-in. Rule `generic_secret`.
///
/// **A lowercase or camelCase name is left to the guard, on purpose.** Source in
/// Ruby, Swift, Dart, Elixir or `StandardJS` ends a line with a keyword argument
/// or a hash entry and no comma (`password: password`, `token: auth_token`,
/// `apiKey: apiKey`), and so does prose (`the secret: patience`). Telling those
/// from a YAML password by exclusions never ends, and over-scrubbing the code
/// the model must edit is the cost to avoid. The accepted trade-off: a
/// lowercase `name: value` with no digit (`password: correcthorsebattery`) is
/// not scrubbed. Env and compose names are all capitals, and are.
///
/// What keeps even an `UPPER_SNAKE` line readable, each a row of the suite: a value
/// that is a type (`String`, `string`), a call, a chain of names, a reference
/// (`${X}`, `$X`, `<x>`), a value that ends in `,` `;` `{` or `(`, and a line
/// that has more code after the value.
fn colon_assignments(text: &str) -> Vec<Span> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        compiled(concat!(
            r"(?m)(?:^|[\s,{(\[])[A-Z0-9_]*",
            r"(?:PASSWORD|PASSWD|PWD|SECRET|TOKEN|API_?KEY|CLIENT_SECRET|ACCESS_KEY|AUTH_TOKEN)",
            r"[ \t]*:[ \t]+([A-Za-z0-9][^\s]{5,})[ \t]*(?:\#[^\r\n]*)?\r?$",
        ))
    });
    re.captures_iter(text)
        .filter_map(|captures| {
            let value = captures.get(1)?;
            is_secret_value(value.as_str()).then(|| Span {
                rule: Rule::GenericSecret,
                start: value.start(),
                end: value.end(),
            })
        })
        .collect()
}

/// Whether the value after `name: ` is a secret and not code or a stand-in.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_secret_value(value: &str) -> bool {
    const TYPES_AND_LITERALS: [&str; 16] = [
        "string",
        "number",
        "boolean",
        "bigint",
        "symbol",
        "object",
        "unknown",
        "undefined",
        "never",
        "usize",
        "isize",
        "null",
        "nullable",
        "optional",
        "false",
        "true",
    ];
    // One token of a credential's alphabet: no call, no generic, no reference,
    // no path of names, nothing a field declaration or a literal ends in.
    let alphabet = value.bytes().all(|b| {
        b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'_' | b'-' | b'+' | b'=' | b'/' | b'@' | b'!' | b'%' | b'^' | b'~' | b'?' | b'.'
            )
    });
    if !alphabet {
        return false;
    }
    // A chain of names (`self.token`, `config.password`) has no digit.
    if value.contains('.') && !value.bytes().any(|b| b.is_ascii_digit()) {
        return false;
    }
    // A type name in CamelCase (`String`, `SecretString`) is letters alone.
    let camel_case_type = value.starts_with(|c: char| c.is_ascii_uppercase())
        && value.bytes().all(|b| b.is_ascii_alphabetic());
    if camel_case_type || TYPES_AND_LITERALS.contains(&value.to_ascii_lowercase().as_str()) {
        return false;
    }
    !is_stand_in(value)
}

/// A value that says it is yours to fill in, in the shapes the scrub has
/// always left readable: it begins `your-` or `your_`, or holds `replace`.
/// Judged on the whole value, which is one token.
pub(super) fn is_stand_in(value: &str) -> bool {
    let value = value.to_ascii_lowercase();
    value.starts_with("your-") || value.starts_with("your_") || value.contains("replace")
}

fn compiled(pattern: &str) -> Regex {
    #[expect(
        clippy::expect_used,
        reason = "the patterns are constants, and the suite runs each"
    )]
    Regex::new(pattern).expect("a valid supplement pattern")
}
