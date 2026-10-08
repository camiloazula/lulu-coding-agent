//! A search backend's key never leaves the host it was sent to (#310): the
//! servers here are loopback listeners, the keys are fakes.

use super::{post_json, Auth};
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// A fake credential; never a real key.
const FAKE_KEY: &str = "fake-key-for-the-redirect-test";

/// The head of each request a server saw, lower-cased.
type Seen = Arc<Mutex<Vec<String>>>;

/// A loopback server answering each request with `reply(request head)`.
/// Returns its port and what it saw.
async fn serve(reply: impl Fn(&str) -> String + Send + 'static) -> (u16, Seen) {
    let listener = TcpListener::bind(("127.0.0.1", 0)).await.expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let seen: Seen = Arc::default();
    let record = Arc::clone(&seen);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            let mut buffer = [0_u8; 4096];
            let read = socket.read(&mut buffer).await.unwrap_or(0);
            let head = String::from_utf8_lossy(&buffer[..read]).to_lowercase();
            let answer = reply(&head);
            record.lock().expect("seen").push(head);
            let _ = socket.write_all(answer.as_bytes()).await;
            let _ = socket.shutdown().await;
        }
    });
    (port, seen)
}

fn redirect_to(location: &str) -> String {
    format!("HTTP/1.1 307 Temporary Redirect\r\nlocation: {location}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
}

fn json_ok() -> String {
    let body = r#"{"ok":true}"#;
    format!(
        "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// Both ways a backend sends its key, by the header that carries it.
const HEADERS: [&str; 2] = ["x-api-key", "authorization"];

fn auth(header: &str) -> Auth<'static> {
    if header == "x-api-key" {
        Auth::XApiKey(FAKE_KEY)
    } else {
        Auth::Bearer(FAKE_KEY)
    }
}

async fn ask(url: &str, header: &str) -> Result<serde_json::Value, String> {
    post_json(
        "Test",
        url,
        auth(header),
        &serde_json::json!({"query": "q"}),
    )
    .await
}

#[tokio::test]
async fn a_redirect_to_another_host_is_refused_and_no_key_follows_it() {
    for header in HEADERS {
        // The server asked lives on `127.0.0.1` and names `localhost`: another
        // host, where a second server waits for a key.
        let (other_port, other) = serve(|_| json_ok()).await;
        let (port, asked) =
            serve(move |_| redirect_to(&format!("http://localhost:{other_port}/search"))).await;
        let error = ask(&format!("http://127.0.0.1:{port}/search"), header)
            .await
            .expect_err("a redirect to another host is not followed");
        assert!(error.contains("not followed"), "{header}: {error}");
        assert!(
            !error.contains(FAKE_KEY),
            "the error leaks the key: {error}"
        );
        // The key went to the host it was given for, and only there.
        assert!(asked.lock().expect("seen")[0].contains(header));
        assert!(
            other.lock().expect("seen").is_empty(),
            "{header}: the other host was reached"
        );
    }
}

#[tokio::test]
async fn a_redirect_to_another_port_of_the_same_host_is_refused() {
    let (other_port, other) = serve(|_| json_ok()).await;
    let (port, _) =
        serve(move |_| redirect_to(&format!("http://127.0.0.1:{other_port}/search"))).await;
    let error = ask(&format!("http://127.0.0.1:{port}/search"), "x-api-key")
        .await
        .expect_err("another port is another service");
    assert!(error.contains("not followed"), "{error}");
    assert!(other.lock().expect("seen").is_empty());
}

/// The rule is not "no redirects": the host asked may move its own path.
#[tokio::test]
async fn a_redirect_within_the_host_is_followed_with_the_key() {
    let (port, seen) = serve(|head| {
        if head.starts_with("post /search") {
            redirect_to("/moved")
        } else {
            json_ok()
        }
    })
    .await;
    let answer = ask(&format!("http://127.0.0.1:{port}/search"), "x-api-key")
        .await
        .expect("a redirect within the host is followed");
    assert_eq!(answer["ok"], true);
    let seen = seen.lock().expect("seen");
    assert_eq!(seen.len(), 2);
    assert!(seen[1].starts_with("post /moved") && seen[1].contains("x-api-key"));
}
