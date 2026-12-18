//! The requests the host refuses, and how it answers each.

use super::*;

#[tokio::test]
async fn requests_the_host_refuses_get_a_plain_status() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), Vec::new()).await;

    let cases: [(Vec<u8>, u16); 7] = [
        (request("GET", TURN_PATH, ""), 405),
        (request("POST", "/elsewhere", "{}"), 404),
        (request("POST", TURN_PATH, "not json"), 400),
        (request("POST", TURN_PATH, r#"{"history": []}"#), 400),
        (
            request("POST", TURN_PATH, r#"{"message": "a", "decisions": []}"#),
            400,
        ),
        (
            request("POST", TURN_PATH, r#"{"message": "a", "session": "s-1"}"#),
            400,
        ),
        (
            format!(
                "POST {TURN_PATH} HTTP/1.1\r\nhost: localhost\r\ncontent-length: {}\r\n\r\n",
                http::MAX_BODY_BYTES + 1
            )
            .into_bytes(),
            413,
        ),
    ];
    for (raw, expected) in cases {
        let (status, body) = exchange(host, &raw).await;
        assert_eq!(
            status,
            expected,
            "{}: {body}",
            String::from_utf8_lossy(&raw)
        );
    }
}

/// A body the host refuses is answered with why, as the parse wrote it.
#[tokio::test]
async fn a_refused_body_says_why() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), Vec::new()).await;

    let (status, body) = exchange(host, &request("POST", TURN_PATH, "not json")).await;
    assert_eq!(status, 400);
    assert_eq!(body, "expected ident at line 1 column 2\n");

    let both = r#"{"message": "a", "decisions": []}"#;
    let (status, body) = exchange(host, &request("POST", TURN_PATH, both)).await;
    assert_eq!(status, 400);
    assert_eq!(body, "send either `message` or `decisions`, not both\n");
}

#[tokio::test]
async fn a_malformed_head_is_a_bad_request() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), Vec::new()).await;

    for raw in [
        &b"NONSENSE\r\n\r\n"[..],
        b"POST /turn HTTP/1.1\r\nhost: localhost\r\ncontent-length: many\r\n\r\n",
        b"POST /turn HTTP/1.1\r\nhost: localhost\r\nHost: evil.example\r\n\r\n",
        b"POST /turn HTTP/1.1\r\nhost: localhost\r\ncontent-length: 0\r\ncontent-length: 5\r\n\r\n",
    ] {
        let (status, _) = exchange(host, raw).await;
        assert_eq!(status, 400, "{}", String::from_utf8_lossy(raw));
    }
}

/// A request with `headers` (each ending in `\r\n`) and a small JSON body.
fn request_with_headers(headers: &str) -> Vec<u8> {
    let body = r#"{"message": "hi"}"#;
    format!(
        "POST {TURN_PATH} HTTP/1.1\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// A page in a browser can send a CORS-simple POST to the host, and a
/// rebound DNS name can reach it; neither may start a run.
#[tokio::test]
async fn requests_a_browser_could_send_are_refused() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), Vec::new()).await;
    let json = "content-type: application/json\r\n";

    let cases = [
        (
            format!("host: 127.0.0.1\r\norigin: https://evil.example\r\n{json}"),
            403,
        ),
        (format!("Origin: null\r\nhost: localhost\r\n{json}"), 403),
        (format!("host: evil.example\r\n{json}"), 403),
        (format!("host: evil.example:8787\r\n{json}"), 403),
        (format!("host: 127.0.0.1.evil.example\r\n{json}"), 403),
        (format!("host: localhost.evil.example\r\n{json}"), 403),
        (format!("host: [::1]evil\r\n{json}"), 403),
        (format!("host: 127.0.0.1:port\r\n{json}"), 403),
        (json.to_string(), 403),
        (
            "host: 127.0.0.1\r\ncontent-type: text/plain\r\n".to_string(),
            415,
        ),
        ("host: 127.0.0.1\r\n".to_string(), 415),
        (
            "host: 127.0.0.1\r\ncontent-type: application/jsonx\r\n".to_string(),
            415,
        ),
        (
            "host: 127.0.0.1\r\ntransfer-encoding: chunked\r\ncontent-type: application/json\r\n"
                .to_string(),
            501,
        ),
    ];
    for (headers, expected) in cases {
        let (status, body) = exchange(host, &request_with_headers(&headers)).await;
        assert_eq!(status, expected, "{headers}: {body}");
    }
}

/// Every loopback spelling of the host reaches the route; a request that
/// gets past the checks answers 404 on the wrong path.
#[tokio::test]
async fn loopback_hosts_are_accepted() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), Vec::new()).await;

    for name in [
        "localhost",
        "LocalHost:8787",
        "127.0.0.1",
        "127.0.0.1:8787",
        "[::1]",
        "[::1]:8787",
    ] {
        let raw = format!("POST /elsewhere HTTP/1.1\r\nhost: {name}\r\ncontent-length: 0\r\n\r\n");
        let (status, body) = exchange(host, raw.as_bytes()).await;
        assert_eq!(status, 404, "{name}: {body}");
    }
    let json = "host: [::1]:8787\r\ncontent-type: Application/JSON; charset=utf-8\r\n";
    let raw = format!("POST {TURN_PATH} HTTP/1.1\r\n{json}content-length: 8\r\n\r\nnot json");
    let (status, body) = exchange(host, raw.as_bytes()).await;
    assert_eq!(status, 400, "{body}");
}

#[tokio::test]
async fn a_body_shorter_than_its_length_is_a_bad_request() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let host = start_host(workspace.path(), Vec::new()).await;

    let mut socket = tokio::net::TcpStream::connect(host)
        .await
        .expect("connect to the host");
    let head = format!(
        "POST {TURN_PATH} HTTP/1.1\r\nhost: 127.0.0.1\r\ncontent-type: application/json\r\ncontent-length: 100\r\n\r\n0123456789"
    );
    socket
        .write_all(head.as_bytes())
        .await
        .expect("send the request");
    socket.shutdown().await.expect("close the write half");

    let (status, body) = response(&mut socket).await;
    assert_eq!(status, 400, "{body}");
    assert!(body.contains("Content-Length"), "{body}");
}

#[tokio::test]
async fn a_head_that_never_ends_times_out() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let limits = Limits {
        head_timeout: Duration::from_millis(100),
        ..Limits::default()
    };
    let host = start_host_with(workspace.path(), Vec::new(), limits).await;

    let (status, body) = exchange(host, b"POST /turn HTTP/1.1\r\nhost: 127.0.0.1\r\n").await;
    assert_eq!(status, 408, "{body}");
}

#[tokio::test]
async fn a_body_that_never_ends_times_out() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let limits = Limits {
        body_timeout: Duration::from_millis(100),
        ..Limits::default()
    };
    let host = start_host_with(workspace.path(), Vec::new(), limits).await;

    let head = format!(
        "POST {TURN_PATH} HTTP/1.1\r\nhost: 127.0.0.1\r\ncontent-type: application/json\r\ncontent-length: 100\r\n\r\n{{"
    );
    let (status, body) = exchange(host, head.as_bytes()).await;
    assert_eq!(status, 408, "{body}");
}

#[tokio::test]
async fn connections_past_the_bound_are_turned_away() {
    let workspace = tempfile::tempdir().expect("temp workspace");
    let limits = Limits {
        max_connections: 1,
        ..Limits::default()
    };
    let host = start_host_with(workspace.path(), Vec::new(), limits).await;

    let mut held = tokio::net::TcpStream::connect(host)
        .await
        .expect("connect to the host");
    held.write_all(b"POST /turn HTTP/1.1\r\n")
        .await
        .expect("send part of a head");
    let (status, body) = exchange(host, &request("POST", TURN_PATH, "{}")).await;
    assert_eq!(status, 503, "{body}");

    // Closing the held connection frees its slot.
    drop(held);
    let mut status = 503;
    for _ in 0..50 {
        (status, _) = exchange(host, &request("POST", "/elsewhere", "{}")).await;
        if status != 503 {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert_eq!(status, 404);
}
