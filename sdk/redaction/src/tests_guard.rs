//! The rows that pin how the scrub uses the secrets guard: what it replaces,
//! what it leaves readable, and what the two opt-in passes add. The scrub's
//! older rows are in `tests.rs`.

use super::tests::OPTION_LOCK;
use super::*;

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn scrub(s: &str) -> String {
    let mut t = s.to_string();
    redact(&mut t);
    t
}

/// Holds the options at their defaults for a test that does not change them.
fn defaults() -> std::sync::MutexGuard<'static, ()> {
    let guard = OPTION_LOCK.lock().recover_poisoned();
    set_options(Options::default());
    guard
}

fn with_options(options: Options, run: impl FnOnce()) {
    let _guard = OPTION_LOCK.lock().recover_poisoned();
    set_options(options);
    run();
    set_options(Options::default());
}

fn stripe_live_key() -> String {
    ["sk_live_", "4eC39HqLyjWDarjtT1zdp7dc"].concat()
}

fn github_token() -> String {
    ["ghp_", "0123456789abcdefghijkl", "mnopqrstuvwxyz1"].concat()
}

/// The placeholder carries the guard's own wire name, whatever the key.
#[test]
fn the_placeholder_is_the_guards_wire_name() {
    let _options = defaults();
    assert_eq!(scrub(&github_token()), "[redacted:api_key]");
    assert_eq!(
        scrub("password=fixture-secret-value"),
        "password=[redacted:generic_secret]"
    );
    assert_eq!(
        scrub("mail jane.doe@acme-corp.io now"),
        "mail [redacted:email] now"
    );
}

/// Only what the guard found is replaced: the text around it, multi-byte text
/// included, is left byte for byte.
#[test]
fn the_text_around_a_finding_is_left_as_it_was() {
    let _options = defaults();
    let out = scrub(&format!("é🔑 {} ü\n\tend", github_token()));
    assert_eq!(out, "é🔑 [redacted:api_key] ü\n\tend");
}

/// A scrubbed text scrubs to itself: the placeholder is no secret, so a text
/// that crosses the boundary twice (a tool result, then the request) is not
/// changed by the second pass.
#[test]
fn scrubbing_twice_changes_nothing_more() {
    let _options = defaults();
    let text = format!(
        "key {} and password=fixture-secret-value and jane.doe@acme-corp.io and 123-45-6789",
        github_token()
    );
    let once = scrub(&text);
    assert!(once.contains("[redacted:api_key]"), "{once}");
    assert_eq!(scrub(&once), once);
}

/// The count is the number of rules that matched, not of findings.
#[test]
fn the_hit_count_is_the_number_of_rules_that_matched() {
    let _options = defaults();
    let mut text = format!("{} {}", github_token(), github_token());
    assert_eq!(redact(&mut text), 1);
    let mut text = format!("{} jane.doe@acme-corp.io", github_token());
    assert_eq!(redact(&mut text), 2);
    let mut text = "nothing to hide".to_string();
    assert_eq!(redact(&mut text), 0);
    assert_eq!(text, "nothing to hide");
}

/// A live Stripe key is scrubbed and a test key is not; a password on a real
/// host is scrubbed where one on a reserved host is not, for a connection
/// string and for any other address.
#[test]
fn what_stays_readable_is_exactly_the_three_kinds() {
    let _options = defaults();
    assert_eq!(scrub(&stripe_live_key()), "[redacted:api_key]");
    assert_eq!(
        scrub("sk_test_4eC39HqLyjWDarjtT1zdp7dc"),
        "sk_test_4eC39HqLyjWDarjtT1zdp7dc"
    );
    assert!(scrub("https://user:fixture-pass@api.acme-corp.io/v1")
        .contains("[redacted:url_credentials]"));
    assert!(scrub("redis://user:fixture-pass@db.acme-corp.io:6379/0")
        .contains("[redacted:connection_string]"));
    for kept in [
        "redis://user:fixture-pass@cache.localhost:6379/0",
        "postgres://user:fixture-pass@127.0.0.1/app",
        "postgres://user:fixture-pass@10.1.2.3:5432/app",
        "https://user:fixture-pass@docs.example.org/x",
        "mysql://root:fixture-pass@db.internal.test/app",
    ] {
        assert_eq!(scrub(kept), kept, "{kept}");
    }
    // A public address that only looks like a reserved one is not one.
    assert!(
        scrub("postgres://user:fixture-pass@db.example.com.acme-corp.io/app")
            .contains("[redacted:connection_string]")
    );
    assert!(
        scrub("postgres://user:fixture-pass@8.8.8.8/app").contains("[redacted:connection_string]")
    );
    // A placeholder word does not hide a key the guard reads as a key.
    assert!(scrub(&format!("GITHUB_TOKEN={}", github_token())).contains("[redacted:api_key]"));
    assert!(scrub(&format!("api_key = \"{}\"", stripe_live_key())).contains("[redacted:api_key]"));
}

/// The phone pass is `redaction`'s own switch: the guard finds a number
/// always, the scrub only when it is on; every other rule is unaffected.
#[test]
fn the_phone_switch_leaves_other_rules_alone() {
    let text = "Call +12025550199 or jane.doe@acme-corp.io";
    with_options(Options::default(), || {
        assert_eq!(scrub(text), "Call +12025550199 or [redacted:email]");
    });
    with_options(
        Options {
            entropy: false,
            phone: true,
        },
        || {
            assert_eq!(scrub(text), "Call [redacted:phone] or [redacted:email]");
        },
    );
}

/// The entropy pass: a short random run is scrubbed (the threshold is the one
/// the pass has always had, 4.0 bits, which a 20-character run can reach and
/// the guard's 4.5 never lets it), and what the guard knows is not random is
/// left: hashes, UUIDs, integrity hashes, a word, a path.
#[test]
fn the_entropy_pass_scrubs_random_runs_and_leaves_hashes() {
    with_options(
        Options {
            entropy: true,
            phone: false,
        },
        || {
            assert_eq!(
                scrub("token Xk9Qm2Lp7Rt4Wv1Zb8Nc done"),
                "token [redacted:generic_secret] done"
            );
            for kept in [
                "commit a1b2c3d4e5f6a7b8c9d0e1f2a3b4c5d6e7f8a9b0",
                "sha256 e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
                "id 123e4567-e89b-12d3-a456-426614174000",
                "integrity sha512-Xk9Qm2Lp7Rt4Wv1Zb8Nc3Yd6Xk9Qm2Lp7Rt4Wv1Zb8Nc3Yd6==",
                "let name = some_long_identifier_without_digits_in_it;",
                "see src/capabilities/permission/src/policy.rs now",
            ] {
                assert_eq!(scrub(kept), kept, "{kept}");
            }
        },
    );
}

/// A run the entropy pass guesses inside a value the guard found is one span
/// with the guard's rule: no part of it is left, and it is replaced once.
#[test]
fn the_entropy_pass_and_the_guard_share_one_span() {
    with_options(
        Options {
            entropy: true,
            phone: false,
        },
        || {
            let out = scrub("password=Xk9Qm2Lp7Rt4Wv1Zb8Nc3Yd6");
            assert_eq!(out, "password=[redacted:generic_secret]");
            let out = scrub(&format!("{} Xk9Qm2Lp7Rt4Wv1Zb8Nc3Yd6", github_token()));
            assert_eq!(out, "[redacted:api_key] [redacted:generic_secret]");
        },
    );
}

/// With the entropy pass off, the random run stays: it is a guess, and a
/// guess garbles a coding agent's base64 fixtures.
#[test]
fn the_entropy_pass_is_off_unless_asked() {
    with_options(Options::default(), || {
        let text = "token Xk9Qm2Lp7Rt4Wv1Zb8Nc3Yd6 done";
        assert_eq!(scrub(text), text);
    });
}

/// Text the guard calls safe on purpose is not scrubbed: a page of source with
/// hashes, a lockfile, an example key.
#[test]
fn an_ordinary_page_of_source_is_not_scrubbed() {
    let _options = defaults();
    let page = "\
use capabilities_core::RecoverPoisonedLock;
use sha2::Sha256;
// pinned at 8fed41118bd405ca1caf6d7b4427d25fbae15f5e
const REV: &str = \"8fed41118bd405ca1caf6d7b4427d25fbae15f5e\";
struct Login { password: String, token: Option<String> }
fn token(&self) -> &str { &self.token }
let max_tokens = 100000;
checksum = \"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\"
integrity sha512-Xk9Qm2Lp7Rt4Wv1Zb8Nc3Yd6Xk9Qm2Lp7Rt4Wv1Zb8Nc3Yd6==
";
    assert_eq!(scrub(page), page);
}
