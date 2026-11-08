//! Lulu's egress proxy for plugins, spoken to as a client speaks to it: raw
//! bytes on a loopback socket. Every address here is on the loopback
//! interface or is refused by spelling alone, so no test needs the network.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "tests: a failed step should fail the test loudly"
)]

use std::time::Duration;

use capabilities_core::EgressProxyHost as _;
use capability_plugins::egress::{EgressHub, MAX_CONNECTIONS, MAX_HEAD_BYTES};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};

/// A started proxy and its address.
async fn started() -> (EgressHub, String) {
    let hub = EgressHub::default();
    let address = hub.address().await.unwrap();
    (hub, address)
}

/// Send `bytes` to the proxy and read until it closes.
async fn ask(proxy: &str, bytes: &[u8]) -> String {
    let mut stream = TcpStream::connect(proxy).await.unwrap();
    stream.write_all(bytes).await.unwrap();
    let mut answer = Vec::new();
    tokio::time::timeout(Duration::from_secs(10), stream.read_to_end(&mut answer))
        .await
        .expect("the proxy answered")
        .unwrap();
    String::from_utf8_lossy(&answer).into_owned()
}

/// A server that answers each connection with the request it read, as the
/// body of a `200`, and closes. Returns its `127.0.0.1:<port>`.
async fn echo_origin() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            tokio::spawn(async move {
                let mut seen = Vec::new();
                let mut chunk = [0_u8; 1024];
                // The head, and the body its Content-Length announces.
                loop {
                    let read = stream.read(&mut chunk).await.unwrap_or(0);
                    if read == 0 {
                        break;
                    }
                    seen.extend_from_slice(&chunk[..read]);
                    let text = String::from_utf8_lossy(&seen).into_owned();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let wanted = head
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length:")
                                    .and_then(|n| n.trim().parse::<usize>().ok())
                            })
                            .unwrap_or(0);
                        if body.len() >= wanted {
                            break;
                        }
                    }
                }
                let body = String::from_utf8_lossy(&seen).into_owned();
                let _ = stream
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .as_bytes(),
                    )
                    .await;
                let _ = stream.shutdown().await;
            });
        }
    });
    address
}

/// The metadata service is refused by `CONNECT`, with the reason as the body.
#[tokio::test]
async fn connect_to_the_metadata_address_is_forbidden() {
    let (hub, proxy) = started().await;
    let answer = ask(
        &proxy,
        b"CONNECT 169.254.169.254:443 HTTP/1.1\r\nHost: 169.254.169.254:443\r\n\r\n",
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 403 Forbidden"), "{answer}");
    assert!(
        answer.contains("lulu blocked the connection to 169.254.169.254:443"),
        "{answer}"
    );
    hub.shutdown().await;
}

/// Hosts the rules refuse by spelling are refused without a lookup; a
/// public name is judged too, but not refused (it would only be looked up).
#[tokio::test]
async fn every_kind_of_refused_host_is_forbidden_and_says_why() {
    let (hub, proxy) = started().await;
    for host in [
        "169.254.169.254:80",
        "metadata.google.internal:443",
        "[fd00:ec2::254]:80",
        "192.168.1.10:8080",
        "10.0.0.5:443",
        "0.0.0.0:80",
    ] {
        let answer = ask(
            &proxy,
            format!("CONNECT {host} HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes(),
        )
        .await;
        assert!(
            answer.starts_with("HTTP/1.1 403 Forbidden"),
            "{host}: {answer}"
        );
        let body = answer.split_once("\r\n\r\n").unwrap().1;
        assert!(body.contains("lulu blocked"), "{host}: {answer}");
        assert!(body.len() > "lulu blocked the connection to :0: \n".len() + host.len());
    }
    hub.shutdown().await;
}

/// A `CONNECT` to a loopback server is a tunnel: bytes go both ways.
#[tokio::test]
async fn connect_to_a_local_listener_tunnels_both_ways() {
    let (hub, proxy) = started().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = listener.local_addr().unwrap();
    tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut hello = [0_u8; 5];
        stream.read_exact(&mut hello).await.unwrap();
        assert_eq!(&hello, b"hello");
        stream.write_all(b"world").await.unwrap();
        // Then echo, until the client goes.
        let mut chunk = [0_u8; 64];
        loop {
            let read = stream.read(&mut chunk).await.unwrap_or(0);
            if read == 0 {
                return;
            }
            stream.write_all(&chunk[..read]).await.unwrap();
        }
    });

    let mut stream = TcpStream::connect(&proxy).await.unwrap();
    stream
        .write_all(format!("CONNECT {origin} HTTP/1.1\r\nHost: {origin}\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        head.push(stream.read_u8().await.unwrap());
    }
    assert_eq!(
        String::from_utf8(head).unwrap(),
        "HTTP/1.1 200 Connection Established\r\n\r\n"
    );
    stream.write_all(b"hello").await.unwrap();
    let mut world = [0_u8; 5];
    stream.read_exact(&mut world).await.unwrap();
    assert_eq!(&world, b"world");
    stream.write_all(b"again").await.unwrap();
    let mut echoed = [0_u8; 5];
    stream.read_exact(&mut echoed).await.unwrap();
    assert_eq!(&echoed, b"again");
    hub.shutdown().await;
}

/// A plain `GET` with an absolute target is forwarded in origin form, for one
/// exchange, and the proxy's own headers do not reach the host.
#[tokio::test]
async fn a_plain_get_is_forwarded_in_origin_form() {
    let (hub, proxy) = started().await;
    let origin = echo_origin().await;
    let answer = ask(
        &proxy,
        format!(
            "GET http://{origin}/page?q=1 HTTP/1.1\r\nHost: {origin}\r\nProxy-Connection: keep-alive\r\nProxy-Authorization: Basic eDp5\r\nAccept: text/html\r\n\r\n"
        )
        .as_bytes(),
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    let body = answer.split_once("\r\n\r\n").unwrap().1;
    assert!(body.starts_with("GET /page?q=1 HTTP/1.1\r\n"), "{body}");
    assert!(body.contains(&format!("Host: {origin}\r\n")), "{body}");
    assert!(body.contains("Accept: text/html\r\n"), "{body}");
    assert!(body.contains("Connection: close\r\n"), "{body}");
    assert!(!body.to_lowercase().contains("proxy-"), "{body}");
    hub.shutdown().await;
}

/// The host connected to is the one in the address, and it is the `Host` the
/// origin sees: a `Host` header naming another host is dropped, not obeyed.
#[tokio::test]
async fn the_host_header_is_the_judged_address_never_the_clients() {
    let (hub, proxy) = started().await;
    let origin = echo_origin().await;
    let answer = ask(
        &proxy,
        format!("GET http://{origin}/ HTTP/1.1\r\nHost: 169.254.169.254\r\n\r\n").as_bytes(),
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    let body = answer.split_once("\r\n\r\n").unwrap().1;
    assert!(body.contains(&format!("Host: {origin}\r\n")), "{body}");
    assert!(!body.contains("169.254.169.254"), "{body}");
    hub.shutdown().await;
}

/// A head a server could read as more than the proxy read is refused: a lone
/// line break in a value, a `Content-Length` that is not plain digits or that
/// two headers disagree on, a method that is not a token.
#[tokio::test]
async fn a_head_that_could_smuggle_a_second_request_is_refused() {
    let (hub, proxy) = started().await;
    let origin = echo_origin().await;
    for head in [
        format!("GET http://{origin}/ HTTP/1.1\r\nX: a\nContent-Length: 5\r\n\r\n"),
        format!("GET http://{origin}/ HTTP/1.1\r\nX: a\rb\r\n\r\n"),
        format!("POST http://{origin}/ HTTP/1.1\r\nContent-Length: +5\r\n\r\nhello"),
        format!("POST http://{origin}/ HTTP/1.1\r\nContent-Length: 5\r\nContent-Length: 6\r\n\r\nhello!"),
        format!("POST http://{origin}/ HTTP/1.1\r\nContent-Length: 5, 5\r\n\r\nhello"),
        format!("G\x0bT http://{origin}/ HTTP/1.1\r\n\r\n"),
    ] {
        let answer = ask(&proxy, head.as_bytes()).await;
        assert!(answer.starts_with("HTTP/1.1 400"), "{head:?}: {answer}");
    }
    hub.shutdown().await;
}

/// The proxy is no host of its own: a `CONNECT` back to its port, however
/// loopback is spelled, is refused rather than looped.
#[tokio::test]
async fn a_connect_to_the_proxy_itself_is_refused() {
    let (hub, proxy) = started().await;
    let port = proxy.rsplit_once(':').unwrap().1;
    for target in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("[::1]:{port}"),
        format!("[::ffff:127.0.0.1]:{port}"),
    ] {
        let answer = ask(
            &proxy,
            format!("CONNECT {target} HTTP/1.1\r\n\r\n").as_bytes(),
        )
        .await;
        assert!(
            answer.starts_with("HTTP/1.1 403 Forbidden"),
            "{target}: {answer}"
        );
        assert!(answer.contains("egress proxy itself"), "{target}: {answer}");
    }
    hub.shutdown().await;
}

/// A host spelled in a form only some parsers read as an address is judged
/// as the address it is, and a `CONNECT` target a URL parser would cut short
/// is not read at all.
#[tokio::test]
async fn odd_spellings_of_a_host_are_refused() {
    let (hub, proxy) = started().await;
    for target in [
        "2852039166:443",
        "0xa9fea9fe:443",
        "0251.0376.0251.0376:443",
        "[::ffff:169.254.169.254]:443",
        "0177.0.0.1:443",
    ] {
        let answer = ask(
            &proxy,
            format!("CONNECT {target} HTTP/1.1\r\n\r\n").as_bytes(),
        )
        .await;
        assert!(
            answer.starts_with("HTTP/1.1 403 Forbidden"),
            "{target}: {answer}"
        );
    }
    for target in ["example.com?@169.254.169.254:443", "example.com#x:443"] {
        let answer = ask(
            &proxy,
            format!("CONNECT {target} HTTP/1.1\r\n\r\n").as_bytes(),
        )
        .await;
        assert!(answer.starts_with("HTTP/1.1 400"), "{target}: {answer}");
    }
    let plain = ask(&proxy, b"GET http://2852039166/latest/ HTTP/1.1\r\n\r\n").await;
    assert!(plain.starts_with("HTTP/1.1 403 Forbidden"), "{plain}");
    assert!(plain.contains("169.254.169.254:80"), "{plain}");
    hub.shutdown().await;
}

/// A body goes up with its `Content-Length`, and nothing the client sent
/// after it (a second request nobody judged) is forwarded.
#[tokio::test]
async fn a_post_body_is_forwarded_and_a_pipelined_request_is_not() {
    let (hub, proxy) = started().await;
    let origin = echo_origin().await;
    let answer = ask(
        &proxy,
        format!(
            "POST http://{origin}/form HTTP/1.1\r\nHost: {origin}\r\nContent-Length: 5\r\n\r\nhelloGET http://169.254.169.254/ HTTP/1.1\r\n\r\n"
        )
        .as_bytes(),
    )
    .await;
    assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
    let body = answer.split_once("\r\n\r\n").unwrap().1;
    assert!(body.starts_with("POST /form HTTP/1.1\r\n"), "{body}");
    assert!(body.ends_with("\r\n\r\nhello"), "{body}");
    hub.shutdown().await;
}

/// A plain request to a refused host, a scheme the proxy does not forward, a
/// target in origin form, a chunked body and a head over the cap are each
/// answered without a connection.
#[tokio::test]
async fn requests_the_proxy_will_not_forward_are_answered_at_once() {
    let (hub, proxy) = started().await;

    let blocked = ask(
        &proxy,
        b"GET http://169.254.169.254/latest/meta-data/ HTTP/1.1\r\nHost: 169.254.169.254\r\n\r\n",
    )
    .await;
    assert!(blocked.starts_with("HTTP/1.1 403 Forbidden"), "{blocked}");
    assert!(blocked.contains("lulu blocked the connection to 169.254.169.254:80"));

    let secure = ask(&proxy, b"GET https://127.0.0.1/ HTTP/1.1\r\n\r\n").await;
    assert!(secure.starts_with("HTTP/1.1 400"), "{secure}");
    assert!(secure.contains("CONNECT"), "{secure}");

    let origin_form = ask(&proxy, b"GET / HTTP/1.1\r\nHost: example.com\r\n\r\n").await;
    assert!(origin_form.starts_with("HTTP/1.1 400"), "{origin_form}");

    let chunked = ask(
        &proxy,
        b"POST http://127.0.0.1:9/ HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
    )
    .await;
    assert!(chunked.starts_with("HTTP/1.1 501"), "{chunked}");

    let upgrade = ask(
        &proxy,
        b"GET http://127.0.0.1:9/ HTTP/1.1\r\nUpgrade: websocket\r\n\r\n",
    )
    .await;
    assert!(upgrade.starts_with("HTTP/1.1 501"), "{upgrade}");

    let mut huge = b"GET http://127.0.0.1:9/ HTTP/1.1\r\nX: ".to_vec();
    huge.extend(std::iter::repeat_n(b'a', MAX_HEAD_BYTES * 2));
    huge.extend_from_slice(b"\r\n\r\n");
    let too_long = ask(&proxy, &huge).await;
    assert!(too_long.starts_with("HTTP/1.1 431"), "{too_long}");

    let nonsense = ask(&proxy, b"hello\r\n\r\n").await;
    assert!(nonsense.starts_with("HTTP/1.1 400"), "{nonsense}");
    hub.shutdown().await;
}

/// Past the cap a connection is told `503` and closed.
#[tokio::test]
async fn connections_past_the_cap_are_turned_away() {
    let (hub, proxy) = started().await;
    // Idle connections hold their slots while they wait for a request.
    let mut held = Vec::new();
    for _ in 0..MAX_CONNECTIONS {
        held.push(TcpStream::connect(&proxy).await.unwrap());
    }
    // Let the proxy accept them all.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let answer = ask(&proxy, b"").await;
    assert!(answer.starts_with("HTTP/1.1 503"), "{answer}");
    drop(held);
    hub.shutdown().await;
}

/// The proxy starts once however many servers ask, and `shutdown` closes the
/// port and its connections, and stops it from starting again until `reopen`.
#[tokio::test]
async fn one_proxy_serves_every_asker_and_shutdown_closes_it() {
    let hub = EgressHub::default();
    assert!(hub.running_at().is_none(), "nothing runs until it is asked");
    let first = hub.address().await.unwrap();
    let second = hub.address().await.unwrap();
    assert_eq!(first, second);
    assert_eq!(hub.running_at().unwrap().to_string(), first);
    assert!(first.starts_with("127.0.0.1:"), "{first}");

    // A tunnel open when it shuts down is closed with it.
    let origin = echo_origin_listener().await;
    let mut tunnel = TcpStream::connect(&first).await.unwrap();
    tunnel
        .write_all(format!("CONNECT {origin} HTTP/1.1\r\n\r\n").as_bytes())
        .await
        .unwrap();
    let mut head = vec![0_u8; "HTTP/1.1 200 Connection Established\r\n\r\n".len()];
    tunnel.read_exact(&mut head).await.unwrap();

    hub.shutdown().await;
    assert!(hub.running_at().is_none());
    // Closed by the time `shutdown` returned, not some time after.
    let mut rest = Vec::new();
    let closed =
        tokio::time::timeout(Duration::from_millis(500), tunnel.read_to_end(&mut rest)).await;
    assert!(closed.is_ok(), "the tunnel outlived the proxy");
    assert!(
        TcpStream::connect(&first).await.is_err(),
        "the port is still open"
    );
    let again = hub.address().await.unwrap_err();
    assert!(again.contains("shut down"), "{again}");
    // Called again, it does nothing.
    hub.shutdown().await;
    // Opened again (the capability configured again), it starts on demand.
    hub.reopen();
    assert!(hub.running_at().is_none());
    let back = hub.address().await.unwrap();
    assert_eq!(hub.running_at().unwrap().to_string(), back);
    hub.shutdown().await;
}

/// A listener that accepts and holds every connection open.
async fn echo_origin_listener() -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((stream, _)) = listener.accept().await {
            held.push(stream);
        }
    });
    address
}
