use super::*;
use capabilities_core::ToolResponse;

use crate::content::{cap_and_clean, dispatch, strip_blocks};
use crate::fetch::{FetchError, DEFAULT_MAX_CHARS};
use crate::ssrf::validate_url;

#[test]
fn tool_metadata_is_complete() {
    use capabilities_core::Capability;
    capabilities_core::check_tool_metadata(&DirectWebFetch.tools()).unwrap();
    capabilities_core::check_tool_display(&DirectWebFetch.tools()).unwrap();
}

/// The description says where a page is cut, and the number is the one the
/// fetch cuts at.
#[test]
fn the_description_names_the_cap_the_fetch_cuts_at() {
    use capabilities_core::Capability;
    let tools = DirectWebFetch.tools();
    assert_eq!(
        tools[0].def.description,
        format!(
            "Fetch a web page by URL and return its text. HTML comes back as markdown, JSON in \
             a code block, plain text as it is; any other kind of file (a PDF, an image) is an \
             error. Use it to read documentation or a page the user names. A page over \
             {DEFAULT_MAX_CHARS} characters is cut."
        )
    );
    assert_eq!(DEFAULT_MAX_CHARS, 50_000, "the golden text says 50000");
    assert!(tools[0].def.description.contains("over 50000 characters"));
}

/// The permission gate reads the address `web_fetch` opens through the URL
/// guard, by the tool's identity and the argument `capabilities-core` names.
#[test]
fn the_gate_reads_the_fetch_tool_by_its_url_argument() {
    use capabilities_core::{Capability, ToolIdentity};
    let tools = DirectWebFetch.tools();
    let fetch = tools
        .iter()
        .find(|listed| listed.def.name == "web_fetch")
        .unwrap();
    assert_eq!(
        ToolIdentity::parse(&fetch.def.name),
        Some(ToolIdentity::WebFetch)
    );
    assert!(capabilities_core::fetches_url(&fetch.def.name));
    assert_eq!(fetch.def.guarded, [model::GuardedArg::address("url")]);
    assert!(fetch.read_only, "the guard runs before this shortcut");
    assert!(fetch.def.parameters["properties"]
        .get(capabilities_core::URL_ARG)
        .is_some());
}

#[test]
fn rejects_file_scheme() {
    let parsed = url::Url::parse("file:///etc/passwd").unwrap();
    assert!(matches!(
        validate_url(&parsed),
        Err(FetchError::BadScheme(_))
    ));
}

#[test]
fn rejects_gopher_scheme() {
    let parsed = url::Url::parse("gopher://example.com/").unwrap();
    assert!(matches!(
        validate_url(&parsed),
        Err(FetchError::BadScheme(_))
    ));
}

#[test]
fn rejects_localhost() {
    let parsed = url::Url::parse("http://localhost/x").unwrap();
    assert!(matches!(validate_url(&parsed), Err(FetchError::Blocked(_))));
}

#[test]
fn rejects_127_loopback() {
    let parsed = url::Url::parse("http://127.0.0.1/").unwrap();
    assert!(matches!(
        validate_url(&parsed),
        Err(FetchError::AddressRefused(_))
    ));
}

#[test]
fn rejects_rfc1918_10() {
    let parsed = url::Url::parse("http://10.0.0.5/").unwrap();
    assert!(matches!(
        validate_url(&parsed),
        Err(FetchError::AddressRefused(_))
    ));
}

#[test]
fn rejects_rfc1918_192_168() {
    let parsed = url::Url::parse("http://192.168.1.1/").unwrap();
    assert!(matches!(
        validate_url(&parsed),
        Err(FetchError::AddressRefused(_))
    ));
}

#[test]
fn rejects_link_local() {
    let parsed = url::Url::parse("http://169.254.169.254/").unwrap();
    assert!(matches!(
        validate_url(&parsed),
        Err(FetchError::AddressRefused(_))
    ));
}

#[test]
fn rejects_ipv6_loopback() {
    let parsed = url::Url::parse("http://[::1]/").unwrap();
    assert!(matches!(
        validate_url(&parsed),
        Err(FetchError::AddressRefused(_))
    ));
}

#[test]
fn rejects_ipv4_mapped_link_local() {
    // H3: `::ffff:169.254.169.254` is the cloud-metadata SSRF wrapped
    // as an IPv4-mapped IPv6 literal — must be blocked, not just the
    // bare v4 form.
    let parsed = url::Url::parse("http://[::ffff:169.254.169.254]/").unwrap();
    assert!(matches!(
        validate_url(&parsed),
        Err(FetchError::AddressRefused(_))
    ));
}

#[test]
fn rejects_ipv4_mapped_rfc1918() {
    let parsed = url::Url::parse("http://[::ffff:10.0.0.1]/").unwrap();
    assert!(matches!(
        validate_url(&parsed),
        Err(FetchError::AddressRefused(_))
    ));
}

/// Azure's and Oracle's metadata services sit at addresses that look like any
/// public one. The URL guard's verdict on the address knows them, however an
/// IPv6 literal carries them: mapped, or inside a 6to4 address.
#[test]
fn rejects_the_metadata_services_that_are_public_addresses() {
    for address in [
        "http://168.63.129.16/",
        "http://192.0.0.192/",
        "http://[::ffff:168.63.129.16]/",
        "http://[2002:a83f:8110::]/",
    ] {
        let parsed = url::Url::parse(address).unwrap();
        assert!(
            matches!(validate_url(&parsed), Err(FetchError::AddressRefused(_))),
            "{address} must be refused"
        );
    }
}

/// A refused address says why: the guard's reason for a metadata address and
/// for the benchmarking range, and the translator's for NAT64.
#[test]
fn a_refused_address_says_why() {
    let reason = |address: &str| {
        let parsed = url::Url::parse(address).unwrap();
        match validate_url(&parsed) {
            Err(FetchError::AddressRefused(reason)) => reason,
            other => panic!("{address} must be refused: {other:?}"),
        }
    };
    let metadata = reason("http://168.63.129.16/");
    assert!(metadata.contains("metadata"), "{metadata}");
    assert!(metadata.contains("168.63.129.16"), "{metadata}");
    let benchmarking = reason("http://198.18.0.1/");
    assert!(
        benchmarking.contains("not on the public internet"),
        "{benchmarking}"
    );
    assert!(benchmarking.contains("198.18.0.1"), "{benchmarking}");
    assert_ne!(metadata, benchmarking);
    let nat64 = reason("http://[64:ff9b::808:808]/");
    assert!(nat64.contains("NAT64 translator carries it"), "{nat64}");
}

/// An address in a range no public host has (documentation, benchmarking) is
/// refused; a public address, in either family, is not.
#[test]
fn refuses_ranges_no_public_host_has_and_lets_a_public_address_through() {
    for address in [
        "http://192.0.2.1/",
        "http://198.18.0.1/",
        "http://[2001:db8::1]/",
    ] {
        let parsed = url::Url::parse(address).unwrap();
        assert!(
            matches!(validate_url(&parsed), Err(FetchError::AddressRefused(_))),
            "{address} must be refused"
        );
    }
    for address in [
        "http://93.184.216.34/",
        "http://[2606:2800:220:1:248:1893:25c8:1946]/",
    ] {
        let parsed = url::Url::parse(address).unwrap();
        assert!(
            validate_url(&parsed).is_ok(),
            "{address} must be let through"
        );
    }
}

/// The well-known NAT64 prefix stays refused whatever address it carries.
#[test]
fn refuses_the_nat64_prefix_even_around_a_public_address() {
    let parsed = url::Url::parse("http://[64:ff9b::808:808]/").unwrap();
    assert!(matches!(
        validate_url(&parsed),
        Err(FetchError::AddressRefused(_))
    ));
}

#[test]
fn accepts_ipv4_mapped_public() {
    // A mapped *public* v4 stays allowed — the fix re-checks the
    // embedded v4, it doesn't blanket-block every mapped address.
    let parsed = url::Url::parse("http://[::ffff:8.8.8.8]/").unwrap();
    assert!(validate_url(&parsed).is_ok());
}

#[test]
fn rejects_this_network_multicast_and_reserved_v4() {
    // 0.0.0.0/8 connects land on the local host; 224/4 (multicast) and
    // 240/4 (reserved, incl. broadcast) are never a web origin.
    for host in [
        "0.0.0.0",
        "0.1.2.3",
        "224.0.0.1",
        "239.255.255.250",
        "240.0.0.1",
        "255.255.255.255",
    ] {
        let parsed = url::Url::parse(&format!("http://{host}/")).unwrap();
        assert!(
            matches!(validate_url(&parsed), Err(FetchError::AddressRefused(_))),
            "{host} must be blocked"
        );
    }
    // The neighbours just outside those ranges stay public.
    for host in ["1.0.0.1", "223.255.255.254"] {
        let parsed = url::Url::parse(&format!("http://{host}/")).unwrap();
        assert!(validate_url(&parsed).is_ok(), "{host} is public");
    }
}

#[test]
fn rejects_ipv6_multicast_and_nat64() {
    for host in [
        "[ff02::1]",
        "[ff0e::1]",
        // NAT64 64:ff9b::/96 carrying 10.0.0.1 and a public address alike:
        // the translator, not the embedded address, decides where it lands.
        "[64:ff9b::a00:1]",
        "[64:ff9b::808:808]",
    ] {
        let parsed = url::Url::parse(&format!("http://{host}/")).unwrap();
        assert!(
            matches!(validate_url(&parsed), Err(FetchError::AddressRefused(_))),
            "{host} must be blocked"
        );
    }
    // A public global-unicast v6 literal stays allowed.
    let parsed = url::Url::parse("http://[2606:4700::1111]/").unwrap();
    assert!(validate_url(&parsed).is_ok());
}

#[test]
fn rejects_dot_local_hostname() {
    let parsed = url::Url::parse("http://printer.local/x").unwrap();
    assert!(matches!(validate_url(&parsed), Err(FetchError::Blocked(_))));
}

#[test]
fn accepts_public_https() {
    let parsed = url::Url::parse("https://example.com/x").unwrap();
    assert!(validate_url(&parsed).is_ok());
}

#[test]
fn accepts_public_ip() {
    let parsed = url::Url::parse("https://8.8.8.8/").unwrap();
    assert!(validate_url(&parsed).is_ok());
}

#[test]
fn cap_truncates_long_text_and_flags_typed_truncated() {
    // Zero-trust: an over-cap body is capped to the head AND the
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
    let env = ToolResponse::truncated("capped", data, "fetch a sub-page");
    let json = env.to_json();
    let back: ToolResponse<WebFetchData> = serde_json::from_str(&json).unwrap();
    let carried = back.data.expect("truncated envelope carries data");
    assert!(carried.truncated);
    assert_eq!(carried.truncated_at_chars, Some(DEFAULT_MAX_CHARS));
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

/// A one-shot HTTP server on the loopback interface: answers the first
/// request with `response` (status line, headers and body as given) and
/// returns the request line it received.
mod fixture {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    pub(super) async fn serve_once(response: String) -> (String, tokio::task::JoinHandle<String>) {
        let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
            .await
            .unwrap();
        let addr = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 8192];
            let n = socket.read(&mut buf).await.unwrap();
            let request = String::from_utf8_lossy(&buf[..n])
                .lines()
                .next()
                .unwrap_or_default()
                .to_string();
            socket.write_all(response.as_bytes()).await.unwrap();
            socket.shutdown().await.ok();
            request
        });
        (format!("http://{addr}"), task)
    }

    pub(super) fn text_response(status: &str, content_type: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    /// A `Transfer-Encoding: chunked` text response with no Content-Length:
    /// `body` is sent as `chunk_len`-byte chunks followed by the terminator.
    pub(super) fn chunked_response(content_type: &str, body: &str, chunk_len: usize) -> String {
        let mut out = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n"
        );
        for chunk in body.as_bytes().chunks(chunk_len) {
            use std::fmt::Write as _;
            let _ = write!(out, "{:x}\r\n", chunk.len());
            out.push_str(std::str::from_utf8(chunk).unwrap());
            out.push_str("\r\n");
        }
        out.push_str("0\r\n\r\n");
        out
    }
}

fn allow_loopback() {
    ssrf::ALLOW_LOOPBACK_FOR_TESTS.with(|allow| allow.set(true));
}

#[tokio::test]
async fn the_gate_refuses_before_any_request_goes_out() {
    assert!(matches!(
        fetch::fetch("not a url", &[]).await,
        Err(FetchError::InvalidUrl(_))
    ));
    assert!(matches!(
        fetch::fetch("ftp://example.com/x", &[]).await,
        Err(FetchError::BadScheme(_))
    ));
    assert!(matches!(
        fetch::fetch("http://localhost/x", &[]).await,
        Err(FetchError::Blocked("local hostname"))
    ));
    assert!(matches!(
        fetch::fetch("http://10.0.0.1/x", &[]).await,
        Err(FetchError::AddressRefused(_))
    ));
    assert!(matches!(
        fetch::fetch("http://169.254.169.254/latest/meta-data", &[]).await,
        Err(FetchError::AddressRefused(_))
    ));
}

#[tokio::test]
async fn a_text_page_is_fetched_and_typed() {
    allow_loopback();
    let (base, server) = fixture::serve_once(fixture::text_response(
        "200 OK",
        "text/plain; charset=utf-8",
        "hello from the fixture",
    ))
    .await;
    let ok = fetch::fetch(&format!("{base}/page.txt"), &[])
        .await
        .expect("fetch succeeds");
    assert_eq!(ok.content.trim(), "hello from the fixture");
    assert!(!ok.truncated);
    assert!(ok.content_type.starts_with("text/plain"));
    assert_eq!(ok.final_url, format!("{base}/page.txt"));
    let request_line = server.await.unwrap();
    assert!(request_line.starts_with("GET /page.txt "), "{request_line}");
}

#[tokio::test]
async fn a_redirect_is_followed_through_the_gate_and_reported_as_the_final_url() {
    allow_loopback();
    let (target, target_server) = fixture::serve_once(fixture::text_response(
        "200 OK",
        "text/markdown",
        "# landed",
    ))
    .await;
    let (start, start_server) = fixture::serve_once(format!(
        "HTTP/1.1 302 Found\r\nLocation: {target}/landing.md\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )).await;
    let ok = fetch::fetch(&format!("{start}/go"), &[])
        .await
        .expect("redirect is followed");
    assert_eq!(ok.final_url, format!("{target}/landing.md"));
    assert!(ok.content.contains("landed"));
    start_server.await.unwrap();
    target_server.await.unwrap();
}

/// What a redirect to `target` does: the fixture server (on the loopback
/// interface, which the test allowance lets through) answers with it, and the
/// fetch is run.
async fn fetch_redirected_to(target: &str) -> Result<fetch::FetchOk, FetchError> {
    allow_loopback();
    let (start, server) = fixture::serve_once(format!(
        "HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    ))
    .await;
    let result = fetch::fetch(&format!("{start}/go"), &[]).await;
    server.await.unwrap();
    result
}

/// A redirect to an address the URL guard finds something in is refused at the
/// hop, before any lookup or connection, and the error names the address
/// (without its password) and the guard's reason. The guard refuses Oracle's
/// `192.0.0.192` and Azure's `168.63.129.16` here before any lookup, as the
/// address rules would; a local engine's `localhost:9090`, an address that
/// carries a password and a scheme that is not the web are ones the address
/// rules never see.
#[tokio::test]
async fn a_redirect_to_an_address_the_guard_finds_something_in_is_refused_at_the_hop() {
    // `/etc` is no system folder of a Windows machine.
    let system_file = if cfg!(windows) {
        "file:///C:/Windows/win.ini"
    } else {
        "file:///etc/passwd"
    };
    for (target, shown, reason) in [
        (
            "http://169.254.169.254/latest/meta-data",
            "http://169.254.169.254/latest/meta-data",
            "metadata",
        ),
        (
            "http://192.0.0.192/",
            "http://192.0.0.192/",
            "(192.0.0.192)",
        ),
        (
            "http://168.63.129.16/machine?comp=goalstate",
            "http://168.63.129.16/machine",
            "(168.63.129.16)",
        ),
        (
            "http://localhost:9090/admin",
            "http://localhost:9090/admin",
            "your own machine",
        ),
        (
            "http://[::ffff:192.0.0.192]/",
            "http://[::ffff:c000:c0]/",
            "Oracle",
        ),
        (
            "http://me:hunter2@example.com/private?token=s3cret",
            "http://example.com/private",
            "password",
        ),
        (system_file, system_file, "system folder"),
        ("ftp://example.com/x", "ftp://example.com/x", "ftp"),
    ] {
        let Err(error) = fetch_redirected_to(target).await else {
            panic!("a redirect to {target} must be refused");
        };
        let FetchError::RedirectRefused {
            address,
            reason: said,
        } = &error
        else {
            panic!("{target}: the guard refuses it at the hop, got {error:?}");
        };
        assert_eq!(address, shown, "{target}");
        assert!(said.contains(reason), "{target}: {said}");
        let line = error.to_string();
        assert!(
            !line.contains("hunter2") && !line.contains("s3cret"),
            "{target}: the refusal never echoes a secret: {line}"
        );
    }
}

/// A hop is refused in the middle of a chain too, not only at the first
/// redirect, and the address the model asked for is not judged again: the
/// fixture that starts the chain is on the loopback interface.
#[tokio::test]
async fn a_later_hop_is_judged_like_the_first() {
    allow_loopback();
    let (second, second_server) = fixture::serve_once(
        "HTTP/1.1 301 Moved Permanently\r\nLocation: http://192.0.0.192/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string(),
    )
    .await;
    let (start, start_server) = fixture::serve_once(format!(
        "HTTP/1.1 302 Found\r\nLocation: {second}/next\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    ))
    .await;
    let result = fetch::fetch(&format!("{start}/go"), &[]).await;
    assert!(
        matches!(&result, Err(FetchError::RedirectRefused { address, .. }) if address == "http://192.0.0.192/"),
        "{:?}",
        result.err()
    );
    start_server.await.unwrap();
    second_server.await.unwrap();
}

/// The test allowance lifts the `127.0.0.1` finding and nothing else, on the
/// thread that asks for it: with it off, a loopback hop is refused, and with it
/// on, every other local address still is.
#[test]
fn the_loopback_allowance_of_the_tests_lifts_one_finding_only() {
    let paths = capabilities_core::guard_paths::workspace_guard_paths(&[]);
    assert!(
        !fetch::judge_hop("http://127.0.0.1:8080/", &paths).is_empty(),
        "refused unless a test allows it"
    );
    allow_loopback();
    assert!(fetch::judge_hop("http://127.0.0.1:8080/", &paths).is_empty());
    for address in [
        "http://localhost:9090/",
        "http://192.0.0.192/",
        "http://168.63.129.16/",
        "http://169.254.169.254/",
        "http://10.0.0.1/",
        "http://127.0.0.1:8080/",
    ] {
        let found = fetch::judge_hop(address, &paths);
        if address.contains("127.0.0.1") {
            assert!(found.is_empty(), "{address}");
        } else {
            assert!(!found.is_empty(), "{address} is still refused");
        }
    }
}

#[tokio::test]
async fn an_error_status_carries_a_body_preview_and_a_binary_type_is_refused() {
    allow_loopback();
    let (base, server) = fixture::serve_once(fixture::text_response(
        "503 Service Unavailable",
        "text/plain",
        "try later",
    ))
    .await;
    match fetch::fetch(&format!("{base}/x"), &[]).await {
        Err(FetchError::Http { status, body }) => {
            assert_eq!(status, 503);
            assert_eq!(body, "try later");
        }
        Ok(_) => panic!("expected an http error, got a page"),
        Err(other) => panic!("expected an http error, got {other}"),
    }
    server.await.unwrap();
    let (base, server) = fixture::serve_once(fixture::text_response(
        "200 OK",
        "application/octet-stream",
        "\u{0}binary",
    ))
    .await;
    assert!(matches!(
        fetch::fetch(&format!("{base}/blob"), &[]).await,
        Err(FetchError::UnsupportedContentType(_))
    ));
    server.await.unwrap();
}

/// With no Content-Length to pre-check, the body is streamed against a
/// running total and cut off at the cap; a chunked body under the cap is
/// decoded whole.
#[tokio::test]
async fn a_chunked_body_is_streamed_and_cut_off_at_the_cap() {
    allow_loopback();
    let (base, server) = fixture::serve_once(fixture::chunked_response(
        "text/plain",
        "chunked but small",
        5,
    ))
    .await;
    let ok = fetch::fetch(&format!("{base}/small"), &[])
        .await
        .expect("a chunked body under the cap is fine");
    assert_eq!(ok.content.trim(), "chunked but small");
    server.await.unwrap();

    let oversized = "y".repeat(9 * 1024 * 1024);
    let (base, server) = fixture::serve_once(fixture::chunked_response(
        "text/plain",
        &oversized,
        64 * 1024,
    ))
    .await;
    assert!(matches!(
        fetch::fetch(&format!("{base}/big"), &[]).await,
        Err(FetchError::Blocked("response too large"))
    ));
    // The fixture may still be mid-write when the client hangs up.
    server.abort();
}

#[tokio::test]
async fn an_oversized_body_is_refused_before_download() {
    allow_loopback();
    let (base, server) = fixture::serve_once(format!(
        "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        9 * 1024 * 1024
    )).await;
    assert!(matches!(
        fetch::fetch(&format!("{base}/big"), &[]).await,
        Err(FetchError::Blocked("response too large"))
    ));
    server.abort();
}

#[test]
fn a_capped_fetch_is_truncated_and_a_whole_one_is_ok() {
    // The tool's own envelope choice: a body cut at its cap is `truncated`.
    let fetch_of = |truncated: bool| fetch::FetchOk {
        content: "head".to_string(),
        truncated,
        final_url: "https://example.com/".to_string(),
        content_type: "text/html".to_string(),
    };
    let capped = capability::fetched(fetch_of(true));
    assert_eq!(capped.code, capabilities_core::ToolCode::Truncated);
    // The tool has no second page to ask for, and its remedy says so.
    let next = capped
        .next
        .clone()
        .expect("a capped fetch says what to do next");
    assert!(next.contains("cannot fetch the rest"), "{next}");
    assert!(next.contains("sub-page"), "{next}");
    assert_eq!(
        capped.data.expect("data").truncated_at_chars,
        Some(DEFAULT_MAX_CHARS)
    );
    let whole = capability::fetched(fetch_of(false));
    assert_eq!(whole.code, capabilities_core::ToolCode::Ok);
}
