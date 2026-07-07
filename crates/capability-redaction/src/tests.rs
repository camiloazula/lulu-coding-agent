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
        "DO dop_v1_8a7b6c5d4e3f2a1b0c9d8e7f6a5b4c3d2e1f0a9b8c7d6e5f4a3b2c1d0e9f8a7b".to_string(),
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
