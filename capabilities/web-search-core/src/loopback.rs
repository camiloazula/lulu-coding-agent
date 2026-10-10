//! Loopback HTTP servers for the `post_json` tests: the keys are fakes and
//! nothing leaves the machine.

use std::sync::{Arc, Mutex};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// The head of each request a server saw, lower-cased.
pub(crate) type Seen = Arc<Mutex<Vec<String>>>;

/// A loopback server answering each request with `reply(request head)`.
/// Returns its port and what it saw.
pub(crate) async fn serve(reply: impl Fn(&str) -> String + Send + 'static) -> (u16, Seen) {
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

/// An answer with `status` (like `"503 Service Unavailable"`) and a JSON body.
pub(crate) fn answer(status: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
        body.len()
    )
}

pub(crate) fn json_ok() -> String {
    answer("200 OK", r#"{"ok":true}"#)
}
