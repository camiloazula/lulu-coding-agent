use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub(crate) async fn serve_sse_once(body: impl Into<String>) -> String {
    let body = body.into();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind test SSE listener");
    let addr = listener.local_addr().expect("listener addr");
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept SSE request");
        let mut buf = [0_u8; 4096];
        let _ = socket.read(&mut buf).await.expect("read SSE request");
        write_sse_response(&mut socket, &body).await;
    });
    format!("http://{addr}")
}

pub(crate) async fn serve_sse_once_capturing_request(
    body: impl Into<String>,
) -> (String, tokio::sync::oneshot::Receiver<String>) {
    let body = body.into();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind test SSE listener");
    let addr = listener.local_addr().expect("listener addr");
    let (tx, rx) = tokio::sync::oneshot::channel();
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept SSE request");
        let mut request = Vec::new();
        let mut buf = [0_u8; 4096];
        let mut body_len = None;
        loop {
            let n = socket.read(&mut buf).await.expect("read SSE request");
            if n == 0 {
                break;
            }
            request.extend_from_slice(&buf[..n]);
            let Some(header_end) = find_header_end(&request) else {
                continue;
            };
            if body_len.is_none() {
                body_len = content_length(&request[..header_end]);
            }
            let expected = body_len.unwrap_or(0);
            if request.len().saturating_sub(header_end + 4) >= expected {
                let request_body =
                    String::from_utf8_lossy(&request[header_end + 4..header_end + 4 + expected])
                        .to_string();
                let _ = tx.send(request_body);
                break;
            }
        }
        write_sse_response(&mut socket, &body).await;
    });
    (format!("http://{addr}"), rx)
}

async fn write_sse_response(socket: &mut tokio::net::TcpStream, body: &str) {
    let response = format!(
        "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    socket
        .write_all(response.as_bytes())
        .await
        .expect("write SSE response");
}

fn find_header_end(request: &[u8]) -> Option<usize> {
    request.windows(4).position(|w| w == b"\r\n\r\n")
}

fn content_length(headers: &[u8]) -> Option<usize> {
    let headers = String::from_utf8_lossy(headers);
    headers.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("content-length") {
            value.trim().parse().ok()
        } else {
            None
        }
    })
}

/// A listener that ACCEPTS connections and then never replies. Drives the
/// read-timeout path: the request reaches a server that goes quiet, which is the
/// case `send_with_retry` must NOT retry.
pub(crate) async fn serve_accept_then_stall() -> String {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind stalling listener");
    let addr = listener.local_addr().expect("listener addr");
    tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = listener.accept().await {
            // Hold the socket open without writing anything.
            held.push(socket);
        }
    });
    format!("http://{addr}")
}

/// An address with nothing listening, for the connect-refused path.
pub(crate) async fn unbound_addr() -> String {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind to claim a port");
    let addr = listener.local_addr().expect("listener addr");
    drop(listener);
    format!("http://{addr}")
}

/// A listener that answers every request with `status` and `body`, counting
/// the requests it got — for asserting how often `send_with_retry` sends.
pub(crate) async fn serve_status_counting(
    status: u16,
    body: impl Into<String>,
) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let body = body.into();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind counting listener");
    let addr = listener.local_addr().expect("listener addr");
    let hits = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = std::sync::Arc::clone(&hits);
    tokio::spawn(async move {
        while let Ok((mut socket, _)) = listener.accept().await {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let mut buf = [0_u8; 4096];
            let _ = socket.read(&mut buf).await;
            let response = format!(
                "HTTP/1.1 {status} Error\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    (format!("http://{addr}"), hits)
}
