//! The rows of the scrub-only supplements (`supplements.rs`) and of the
//! "whole span" rule of what stays readable (`spans.rs`). Every key is a
//! made-up value of a documented shape.

use super::tests::OPTION_LOCK;
use super::*;
use crate::spans::stripe_test_key;

fn scrub(s: &str) -> String {
    let _options = OPTION_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    set_options(Options::default());
    let mut t = s.to_string();
    redact(&mut t);
    t
}

const GITHUB: &str = "ghp_0123456789abcdefghijklmnopqrstuvwxyz1";
const LIVE: &str = "sk_live_9xR27KpLmQwZtYv3NcB8dF6h";
const TEST: &str = "sk_test_4eC39HqLyjWDarjtT1zdp7dc";

fn assert_gone(text: &str, secret: &str) {
    let out = scrub(text);
    assert!(!out.contains(secret), "{secret} left in: {out}");
    assert!(out.contains("[redacted:"), "nothing scrubbed: {out}");
}

// ── Whole span ─────────────────────────────────────────────────────────────

/// A test key beside a live one is one merged span: it is scrubbed whole.
#[test]
fn a_test_key_beside_a_live_key_is_scrubbed() {
    assert_gone(&format!("STRIPE_SECRET={TEST},{LIVE}"), "9xR27KpLmQwZtYv3");
    assert_gone(&format!("STRIPE_SECRET={LIVE},{TEST}"), "9xR27KpLmQwZtYv3");
    assert_gone(&format!("API_TOKEN=pk_test_x:{GITHUB}"), "0123456789abcdef");
    assert_gone(&format!("API_TOKEN={TEST}:{GITHUB}"), "0123456789abcdef");
}

/// Only a whole `sk_test_` or `rk_test_` key stays; a publishable `pk_test_`
/// key, a shorter or longer run and a key with something glued on do not.
#[test]
fn only_a_whole_stripe_secret_test_key_stays() {
    assert_eq!(scrub(TEST), TEST);
    let restricted = "rk_test_4eC39HqLyjWDarjtT1zdp7dc";
    assert_eq!(scrub(restricted), restricted);
    // A publishable key is no secret: the guard does not find it, and it is
    // not among the exemptions either.
    let publishable = "pk_test_4eC39HqLyjWDarjtT1zdp7dc";
    assert_eq!(scrub(publishable), publishable);
    assert!(!stripe_test_key().is_match(publishable));
    let hundred = format!("sk_test_{}", "aB3dEf6GhIjKlM9nOpQrStUv".repeat(5));
    assert!(
        !stripe_test_key().is_match(&hundred),
        "a run of 100 is no Stripe key"
    );
}

/// A password that holds a key, on a reserved host, is scrubbed.
#[test]
fn a_reserved_host_does_not_keep_a_key_in_the_password_readable() {
    assert_gone(
        &format!("postgres://user:{GITHUB}@localhost/db"),
        "0123456789abcdef",
    );
    assert_gone(
        &format!("https://user:{LIVE}@api.example.com/x"),
        "9xR27KpLmQwZtYv3",
    );
}

/// A stand-in with a real key after it is not a stand-in.
#[test]
fn a_stand_in_does_not_keep_a_key_beside_it_readable() {
    assert_gone(
        &format!("API_KEY=your-key-here,{GITHUB}"),
        "0123456789abcdef",
    );
    assert_gone(&format!("NPM_TOKEN=replace_me:{LIVE}"), "9xR27KpLmQwZtYv3");
    assert_gone("api_key: your-key,hunter22secret", "hunter22secret");
}

// ── `sk-` keys ─────────────────────────────────────────────────────────────

#[test]
fn every_sk_dash_key_of_twenty_or_more_is_scrubbed() {
    let openrouter = format!(
        "sk-or-v1-{}",
        "0f1e2d3c4b5a69788796a5b4c3d2e1f00f1e2d3c4b5a69788796a5b4c3d2e1f0"
    );
    let deepseek = "sk-0f1e2d3c4b5a69788796a5b4c3d2e1f0";
    // The old 30-character OpenAI fixture.
    let old_openai = "sk-abcdefghijklmnopqrstuvwxyz0123";
    let short_proj = "sk-proj-abcdefghijklmnop";
    let alnum_30 = "sk-aB3dEf6GhIjKlM9nOpQrStUvWxYz";
    for key in [
        openrouter.as_str(),
        deepseek,
        old_openai,
        short_proj,
        alnum_30,
    ] {
        assert_eq!(scrub(key), "[redacted:api_key]", "{key}");
        assert_eq!(
            scrub(&format!("OPENAI_BASE=x key={key} end")),
            "OPENAI_BASE=x key=[redacted:api_key] end",
            "{key}"
        );
    }
}

#[test]
fn what_only_looks_like_an_sk_key_stays() {
    for kept in [
        "sk-short",
        "sk-nineteen-chars-ab",
        "task-abcdefghijklmnopqrstuvwxyz0123",
        "disk-usage-report-for-the-whole-system",
        "ask-me-anything-about-the-topic-now",
        "risk-assessment-and-mitigation-plan",
    ] {
        assert_eq!(scrub(kept), kept, "{kept}");
    }
}

// ── `name: value` ──────────────────────────────────────────────────────────

#[test]
fn a_yaml_value_under_a_secret_name_is_scrubbed() {
    for (text, name, secret) in [
        (
            "POSTGRES_PASSWORD: mysecretpassword",
            "POSTGRES_PASSWORD: ",
            "mysecretpassword",
        ),
        (
            "password: correcthorsebattery",
            "password: ",
            "correcthorsebattery",
        ),
        ("client_secret: abcdefghij", "client_secret: ", "abcdefghij"),
        ("api_token: abcdefgh", "api_token: ", "abcdefgh"),
        (
            "  MYSQL_ROOT_PASSWORD: rootpass123  # local",
            "MYSQL_ROOT_PASSWORD: ",
            "rootpass123",
        ),
        (
            "services:\n  db:\n    environment:\n      DB_PASSWORD: hunter22secret\n    image: x\n",
            "DB_PASSWORD: ",
            "hunter22secret",
        ),
        (
            "auth_token: Zm9vYmFy\r\nnext: 1",
            "auth_token: ",
            "Zm9vYmFy",
        ),
        ("apikey: abcdefgh", "apikey: ", "abcdefgh"),
        ("access_key: abcdefgh", "access_key: ", "abcdefgh"),
    ] {
        let out = scrub(text);
        assert!(!out.contains(secret), "{secret} left in: {out}");
        assert!(
            out.contains(&format!("{name}[redacted:generic_secret]")),
            "{out}"
        );
    }
}

/// Field declarations, types, calls and references in source stay readable:
/// over-scrubbing the code the model must edit is the cost to avoid.
#[test]
fn a_field_declaration_or_a_reference_stays_readable() {
    for kept in [
        "pub password: String,",
        "    password: String,",
        "token: Option<String>,",
        "    secret: &str,",
        "secret: &'static str,",
        "api_key: Option<&'static str>,",
        "password: string;",
        "password: string",
        "  token: number",
        "secret: SecretString",
        "pub token: usize,",
        "password: Password",
        "    token: self.token,",
        "    token: self.token",
        "password: String::new(),",
        "secret: generate_secret()",
        "let c = Config { password: hunterhunter };",
        "fn login(password: hunterhunter, user: u) {}",
        "max_tokens: 100000",
        "password_hash: abcdefghij",
        "author: Camilo Azula",
        "password: ${DB_PASSWORD}",
        "password: $DB_PASSWORD",
        "password: <your password>",
        "token: process.env.TOKEN",
        "secret: config.secret",
        "password: your-password-here",
        "client_secret: REPLACE_WITH_SECRET",
        "password: null",
        "password: abc",
        "token:abcdefgh",
        "secret: &str, // the secret",
    ] {
        assert_eq!(scrub(kept), kept, "over-scrubbed: {kept}");
    }
}
