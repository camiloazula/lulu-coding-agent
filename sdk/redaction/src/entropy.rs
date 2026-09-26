use std::borrow::Cow;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use super::{leak_placeholder, Kind};

// ── Opt-in Shannon-entropy pass ────────────────────────────────────────────

/// Whether the entropy pass runs. OFF by default — over a coding agent's output
/// it false-positives on hashes/base64/UUIDs/minified code. Seeded from config
/// at boot via [`set_options`](crate::set_options).
pub(super) static ENTROPY_ON: AtomicBool = AtomicBool::new(false);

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

pub(super) fn redact_entropy<'t>(text: &'t str, changed: &Cell<bool>) -> Cow<'t, str> {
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
            out.push_str(leak_placeholder(Kind::HighEntropy));
        } else {
            out.push_str(tok);
        }
    }
    Cow::Owned(out)
}
