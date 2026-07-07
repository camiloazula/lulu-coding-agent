use super::*;

#[test]
fn tool_metadata_is_complete() {
    use capabilities_core::Capability;
    capabilities_core::check_tool_metadata(&WebFetchCapability.tools()).unwrap();
}

#[test]
fn rejects_file_scheme() {
    let u = url::Url::parse("file:///etc/passwd").unwrap();
    assert!(matches!(validate_url(&u), Err(FetchError::BadScheme(_))));
}

#[test]
fn rejects_gopher_scheme() {
    let u = url::Url::parse("gopher://example.com/").unwrap();
    assert!(matches!(validate_url(&u), Err(FetchError::BadScheme(_))));
}

#[test]
fn rejects_localhost() {
    let u = url::Url::parse("http://localhost/x").unwrap();
    assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
}

#[test]
fn rejects_127_loopback() {
    let u = url::Url::parse("http://127.0.0.1/").unwrap();
    assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
}

#[test]
fn rejects_rfc1918_10() {
    let u = url::Url::parse("http://10.0.0.5/").unwrap();
    assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
}

#[test]
fn rejects_rfc1918_192_168() {
    let u = url::Url::parse("http://192.168.1.1/").unwrap();
    assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
}

#[test]
fn rejects_link_local() {
    let u = url::Url::parse("http://169.254.169.254/").unwrap();
    assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
}

#[test]
fn rejects_ipv6_loopback() {
    let u = url::Url::parse("http://[::1]/").unwrap();
    assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
}

#[test]
fn rejects_ipv4_mapped_link_local() {
    // H3: `::ffff:169.254.169.254` is the cloud-metadata SSRF wrapped
    // as an IPv4-mapped IPv6 literal — must be blocked, not just the
    // bare v4 form.
    let u = url::Url::parse("http://[::ffff:169.254.169.254]/").unwrap();
    assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
}

#[test]
fn rejects_ipv4_mapped_rfc1918() {
    let u = url::Url::parse("http://[::ffff:10.0.0.1]/").unwrap();
    assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
}

#[test]
fn accepts_ipv4_mapped_public() {
    // A mapped *public* v4 stays allowed — the fix re-checks the
    // embedded v4, it doesn't blanket-block every mapped address.
    let u = url::Url::parse("http://[::ffff:8.8.8.8]/").unwrap();
    assert!(validate_url(&u).is_ok());
}

#[test]
fn rejects_dot_local_hostname() {
    let u = url::Url::parse("http://printer.local/x").unwrap();
    assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
}

#[test]
fn accepts_public_https() {
    let u = url::Url::parse("https://example.com/x").unwrap();
    assert!(validate_url(&u).is_ok());
}

#[test]
fn accepts_public_ip() {
    let u = url::Url::parse("https://8.8.8.8/").unwrap();
    assert!(validate_url(&u).is_ok());
}

#[test]
fn cap_truncates_long_text_and_flags_typed_truncated() {
    // Zero-trust (M1): an over-cap body is capped to the head AND the
    // truncation is reported as the TYPED flag (no prose suffix), so the
    // model can't read the cut-off tail as absent from the source.
    let long = "a".repeat(DEFAULT_MAX_CHARS + 100);
    let (content, truncated) = cap_and_clean(&long);
    assert!(truncated, "over-cap body must flag truncated");
    assert_eq!(
        content.chars().count(),
        DEFAULT_MAX_CHARS,
        "capped to the head"
    );
}

#[test]
fn cap_under_limit_is_not_truncated() {
    let (content, truncated) = cap_and_clean("short");
    assert!(!truncated);
    assert_eq!(content, "short");
}

#[test]
fn truncated_data_carries_typed_cap() {
    // The envelope a truncated fetch produces must carry the typed cap so
    // the model knows the source is longer than what it received.
    let data = WebFetchData {
        content: "head".to_string(),
        truncated: true,
        truncated_at_chars: Some(DEFAULT_MAX_CHARS),
        final_url: "https://example.com/".to_string(),
        content_type: "text/html".to_string(),
    };
    let env = ToolResponse::truncated("capped", data);
    let json = env.to_json();
    let back: ToolResponse<WebFetchData> = serde_json::from_str(&json).unwrap();
    let d = back.data.expect("truncated envelope carries data");
    assert!(d.truncated);
    assert_eq!(d.truncated_at_chars, Some(DEFAULT_MAX_CHARS));
}

#[test]
fn cap_collapses_excessive_newlines() {
    let (content, truncated) = cap_and_clean("a\n\n\n\n\nb");
    assert_eq!(content, "a\n\nb");
    assert!(!truncated);
}

#[test]
fn strip_removes_script_blocks() {
    let html = "<p>hi</p><script>alert(1)</script><style>.x{}</style><p>bye</p>";
    let out = strip_blocks(html);
    assert!(!out.contains("alert"));
    assert!(!out.contains(".x{}"));
    assert!(out.contains("hi"));
    assert!(out.contains("bye"));
}

#[test]
fn dispatch_json() {
    let (out, truncated) = dispatch("application/json", br#"{"k":1}"#).unwrap();
    assert!(out.contains("```json"));
    assert!(out.contains(r#"{"k":1}"#));
    assert!(!truncated);
}

#[test]
fn dispatch_plain_text() {
    let (out, _truncated) = dispatch("text/plain; charset=utf-8", b"hello world").unwrap();
    assert_eq!(out.trim(), "hello world");
}

#[test]
fn dispatch_rejects_binary() {
    let err = dispatch("image/png", &[0x89, 0x50, 0x4e, 0x47]).unwrap_err();
    assert!(matches!(err, FetchError::UnsupportedContentType(_)));
}
