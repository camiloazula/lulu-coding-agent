#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use super::*;

/// The options are process-wide: a test that scrubs holds this, here and in
/// `tests_guard`.
pub(super) static OPTION_LOCK: Mutex<()> = Mutex::new(());

fn reset_options() {
    set_options(Options::default());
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
    fixture(&["AKIA", "FAKE2KEY3ID4", "TEST"])
}

fn fake_github_token() -> String {
    fixture(&["ghp_", "0123456789abcdefghijkl", "mnopqrstuvwxyz1"])
}

fn fake_anthropic_key() -> String {
    fixture(&[
        "sk-ant-api03-",
        "aB3dEf6GhIjKlM9nOpQrStUvWxYz",
        "12cD3456eF7gH8",
    ])
}

fn fake_openai_key() -> String {
    fixture(&[
        "sk-",
        "abcdefghijklmnopqrstuvwxyz",
        "0123456789ABCDEFGHIJKL",
    ])
}

fn fake_npm_token() -> String {
    fixture(&["npm_", "aB3dEf6GhIjKlM9nOpQr", "StUvWxYz12cD3456"])
}

fn fake_pypi_token() -> String {
    fixture(&[
        "pypi-",
        "AgEIcHlwaS5vcmcC",
        "JDk2YzZmZWQ4LTk1MjA",
        "5Y2UtNGQ3Mi04ZDJiLTNhOWY1YzFlN2I4AAIqeyJwZXJt",
    ])
}

fn fake_password_assignment() -> String {
    "password=fixture-secret-value".to_string()
}

#[test]
fn opt_in_passes_are_off_by_default() {
    assert_eq!(
        Options::default(),
        Options {
            entropy: false,
            phone: false
        }
    );
}

#[test]
fn set_options_turns_the_phone_pass_on_and_off() {
    let _guard = OPTION_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let phone = "Call +12025550199 anytime";
    set_options(Options {
        entropy: false,
        phone: true,
    });
    assert_eq!(
        options(),
        Options {
            entropy: false,
            phone: true
        }
    );
    assert!(scrub(phone).contains("[redacted:phone]"));

    reset_options();
    assert_eq!(options(), Options::default());
    assert_eq!(scrub(phone), phone);
}

#[test]
fn redacts_structured_secrets() {
    assert!(scrub(&format!("key={} x", fake_aws_key())).contains("[redacted:cloud_key]"));
    assert!(scrub(&fake_github_token()).contains("[redacted:api_key]"));
    assert!(scrub(&fake_anthropic_key()).contains("[redacted:api_key]"));
    assert!(scrub(&fake_openai_key()).contains("[redacted:api_key]"));
    assert!(scrub("Authorization: Bearer abcdef0123456789abcdef0123")
        .contains("[redacted:bearer_token]"));
    // Real (non-reserved) host → redacted.
    assert!(scrub("postgres://user:fixture-pass@db.acme-corp.io/app")
        .contains("[redacted:connection_string]"));
    assert!(scrub(&fake_password_assignment()).contains("[redacted:generic_secret]"));
    assert!(scrub("ping me at jane.doe@acme-corp.io ok").contains("[redacted:email]"));
    assert!(scrub("ssn 123-45-6789 here").contains("[redacted:government_id]"));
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
        "aws_secret = wJalrXUtnFEMI/K7MDENG/bPxRfiCYQ9T4ZK2M7L".to_string(),
        "DD_API_KEY=8f7e6d5c4b3a29180716253443526170aabbccdd".to_string(),
        fixture(&[
            "AccountKey=",
            "Zm9vYmFyYmF6cXV4Y29ycmVjdGhvcnNlYmF0dGVyeTEy",
            "QjNkRWY2R2hJakxtTm9QcVJzVHVWd1h5WjEyMzQ1Ng",
            "==",
        ]),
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
    let pem = "before\n-----BEGIN OPENSSH PRIVATE KEY-----\nb3BlbnNzaC1rZXktdjEAAAAABG5vbmUAAAAEbm9uZQAAAAAAAAABAAAAMwAAAAtzc2gtZW\nQyNTUxOQAAACAK7mQ2Lr0Xb1uVg3Zt9xJp4YhR8dNfCw5SeAqTz6WvLoU\n-----END OPENSSH PRIVATE KEY-----\nafter";
    let out = scrub(pem);
    assert!(out.contains("[redacted:private_key]"));
    assert!(out.contains("before") && out.contains("after"));
}

#[test]
fn credit_card_only_when_luhn_valid() {
    // 4111 1111 1111 1111 is a valid Visa test number.
    assert!(scrub("card 4111 1111 1111 1111 ok").contains("[redacted:credit_card]"));
    // A random 16-digit run that fails Luhn is left alone.
    assert!(!scrub("id 1234567812345678 ok").contains("[redacted:credit_card]"));
}

#[test]
fn ip_skips_private_keeps_public() {
    let out = scrub("local 127.0.0.1 and 192.168.1.5 and public 8.8.8.8");
    assert!(out.contains("127.0.0.1"), "loopback kept: {out}");
    assert!(out.contains("192.168.1.5"), "rfc1918 kept: {out}");
    assert!(
        out.contains("[redacted:public_ip]") && !out.contains("8.8.8.8"),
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
    set_options(Options {
        entropy: true,
        phone: false,
    });
    let out = scrub("token Xk9Qm2Lp7Rt4Wv1Zb8Nc3Yd6 done");
    reset_options();
    assert!(out.contains("[redacted:generic_secret]"), "got: {out}");
}

#[test]
fn redact_part_scrubs_text_not_thinking() {
    let mut t = Part::Text {
        content: format!("key {}", fake_anthropic_key()).into(),
    };
    redact_part(&mut t);
    if let Part::Text { content } = &t {
        assert!(content.contains("[redacted:api_key]"));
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
    let mut cache = RedactionCache::default();
    let history = vec![
        Message::user(format!("api_key={}", fake_anthropic_key())),
        Message::assistant_text("ok, got it"),
    ];

    // Call 1: a fresh clone of `history`, exactly like the real run loop
    // builds the per-iteration working copy.
    let mut messages = history.clone();
    scrub_messages_cached(&mut messages, &mut cache);
    assert!(messages[0].text_content().contains("[redacted"));
    assert_eq!(cache.messages.len(), 2);

    // Call 2: ANOTHER fresh clone of the unchanged `history` prefix (new
    // `Arc` allocations only at the `Vec`/`Message` shell — `Arc<str>`
    // clone preserves the original content pointer), plus one brand-new
    // message carrying a second secret.
    let mut messages = history;
    messages.push(Message::user(fake_password_assignment()));
    scrub_messages_cached(&mut messages, &mut cache);
    assert!(
        messages[0].text_content().contains("[redacted"),
        "cache-hit message must still be redacted, not the raw secret"
    );
    assert!(
        messages[2].text_content().contains("[redacted"),
        "newly appended message must be redacted"
    );
    assert_eq!(cache.messages.len(), 3);

    // A shrinking history (e.g. `/clear`) must not panic and must not
    // leave stale cache entries pointing past the new end.
    let mut messages = vec![Message::user("hello")];
    scrub_messages_cached(&mut messages, &mut cache);
    assert_eq!(cache.messages.len(), 1);
}

#[test]
fn tool_call_arguments_are_scrubbed_recursively() {
    let key = fake_anthropic_key();
    let mut part = Part::ToolCall {
        id: "call_1".into(),
        name: "bash".into(),
        args: serde_json::json!({
            "command": format!("export ANTHROPIC_API_KEY={key}"),
            "env": { "nested": [ { "value": key } ] },
            "timeout": 30,
            "background": false,
        }),
    };
    assert!(
        redact_part(&mut part) > 0,
        "a key inside tool args must hit"
    );
    let Part::ToolCall { args, name, .. } = &part else {
        panic!("part kind must be preserved");
    };
    let serialized = args.to_string();
    assert!(
        !serialized.contains("sk-ant-"),
        "raw key leaked: {serialized}"
    );
    assert!(
        serialized.contains("[redacted:api_key]"),
        "placeholder missing: {serialized}"
    );
    assert_eq!(args["env"]["nested"][0]["value"], "[redacted:api_key]");
    assert_eq!(args["timeout"], 30, "non-string leaves are untouched");
    assert_eq!(args["background"], false);
    assert_eq!(name, "bash", "tool name and keys are not rewritten");
    assert!(args.get("command").is_some(), "object keys are preserved");
}

#[test]
fn scrub_text_matches_the_message_boundary_pass() {
    let mut text = format!("key {}", fake_anthropic_key());
    assert!(scrub_text(&mut text) > 0);
    assert_eq!(text, "key [redacted:api_key]");
}

// Two assistant messages made only of tool calls have no `Text` content to
// key the cache on. Before `ToolCall` parts carried their own key, the
// cache compared them positionally ("both pass-through") and would splice
// the FIRST call's parts over a DIFFERENT call at the same index — a stale
// call id the provider then rejects against the following tool result.
#[test]
fn cache_keys_tool_calls_by_id_not_position() {
    let mut cache = RedactionCache::default();
    let call = |id: &str, target: &str| {
        Message::new(
            model::Role::Assistant,
            vec![Part::ToolCall {
                id: id.into(),
                name: "read".into(),
                args: serde_json::json!({ "path": target }),
            }],
        )
    };

    let mut messages = vec![call("call_a", "a.txt")];
    scrub_messages_cached(&mut messages, &mut cache);

    let mut messages = vec![call("call_b", "b.txt")];
    scrub_messages_cached(&mut messages, &mut cache);
    let Part::ToolCall { id, args, .. } = &messages[0].parts[0] else {
        panic!("tool call expected");
    };
    assert_eq!(
        id, "call_b",
        "a different call at the same index is not a hit"
    );
    assert_eq!(args["path"], "b.txt");
}

#[test]
fn bare_token_assignments_are_redacted() {
    for leak in [
        "GITHUB_TOKEN=a1b2c3d4e5f6g7h8i9j0k1l2".to_string(),
        r#"export NPM_TOKEN="0123456789abcdef0123""#.to_string(),
        "SOME_SERVICE_API_KEY = zz9yy8xx7ww6vv5uu4tt3".to_string(),
        "my_token=1234567890ABCDEFGHIJ".to_string(),
    ] {
        let out = scrub(&leak);
        assert!(
            out.contains("[redacted:generic_secret]"),
            "leaked: {leak} -> {out}"
        );
    }
}

#[test]
fn ordinary_token_identifiers_are_not_over_redacted() {
    for keep in [
        // Call syntax and no digit: an assignment in source, not a credential.
        "let session_token = generate_session_token();",
        "csrf_token = request.form.csrf_token",
        // Short / enum-like values.
        "CSRF_TOKEN=on",
        "MAX_TOKEN=4096",
        // Env references and placeholders.
        "GITHUB_TOKEN=${{ secrets.GITHUB_TOKEN }}",
        "GITHUB_TOKEN=<your-token-here>",
        "NPM_TOKEN=your-npm-token-here-0",
        // Prose mentioning a token with spaces after `=`.
        "the access token = 32 characters long",
        // Quoted JSON keys never form a bare assignment.
        r#"{"next_token": "AAAAAAAAAAAAAAAA1111"}"#,
    ] {
        assert!(!scrub(keep).contains("[redacted"), "over-redacted: {keep}");
    }
}

#[test]
fn session_caches_do_not_share_history() {
    let first = capabilities_core::SessionState::new();
    let second = capabilities_core::SessionState::new();
    let mut first_messages = vec![Message::user(fake_password_assignment())];
    let mut second_messages = vec![Message::user("safe")];

    scrub_messages_for_session(&mut first_messages, &first);
    scrub_messages_for_session(&mut second_messages, &second);

    let first_cache = first
        .get::<Mutex<RedactionCache>>(SESSION_STATE_OWNER, SESSION_CACHE_KEY)
        .expect("first session cache");
    let second_cache = second
        .get::<Mutex<RedactionCache>>(SESSION_STATE_OWNER, SESSION_CACHE_KEY)
        .expect("second session cache");
    assert_eq!(
        first_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .messages
            .len(),
        1
    );
    assert_eq!(
        second_cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .messages
            .len(),
        1
    );
    assert!(!Arc::ptr_eq(&first_cache, &second_cache));
}

/// A value lulu handed a server is scrubbed by the value itself, though it
/// has no shape the guard knows, in a tool result and at the request
/// boundary, including a message the session's cache scrubbed before the
/// value was learned. A value too short to be a vendor's key is not learned.
#[test]
fn a_learned_secret_is_scrubbed_wherever_it_appears() {
    let _lock = OPTION_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    reset_options();
    let value = fixture(&["tvly-", "learned", "Q7zR2"]);
    let quoted = format!("the server said: invalid key {value} (401)");
    let mut cache = RedactionCache::default();
    let mut before = vec![Message::user(quoted.clone())];
    scrub_messages_cached(&mut before, &mut cache);
    assert!(
        before[0].text_content().contains(&value),
        "not a shape the guard knows"
    );

    assert!(learn_secret(&value));
    assert!(learn_secret(&format!("  {value}\n")), "learned once");
    assert_eq!(
        scrub(&quoted),
        "the server said: invalid key [redacted:stored_secret] (401)"
    );
    // The same message the cache already holds (one `Arc`, a cache hit
    // but for the learned value): only the invalidation scrubs it again.
    let mut after = before.clone();
    assert!(scrub_messages_cached(&mut after, &mut cache) > 0);
    assert!(
        !after[0].text_content().contains(&value),
        "{:?}",
        after[0].text_content()
    );

    assert!(!learn_secret("short"));
    assert_eq!(scrub("a short word"), "a short word");
}
