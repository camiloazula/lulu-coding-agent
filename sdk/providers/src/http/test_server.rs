use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[derive(Debug)]
pub(crate) struct RecordedRequest {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) headers: Vec<(String, String)>,
    /// The request body, as text (empty for a `GET`).
    pub(crate) body: String,
}

/// An HTTP server that records each request and answers provider, metadata,
/// engine, and token-count endpoints with small protocol-shaped responses.
pub(crate) async fn serve_recording() -> (
    String,
    tokio::sync::mpsc::UnboundedReceiver<RecordedRequest>,
) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind recording listener");
    let addr = listener.local_addr().expect("listener addr");
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let tx = tx.clone();
            tokio::spawn(async move {
                let mut socket = socket;
                let mut request = Vec::new();
                let mut buffer = [0_u8; 4096];
                let mut expected_body_len = None;
                let header_end = loop {
                    let Ok(read) = socket.read(&mut buffer).await else {
                        return;
                    };
                    if read == 0 {
                        return;
                    }
                    request.extend_from_slice(&buffer[..read]);
                    let Some(header_end) = find_header_end(&request) else {
                        continue;
                    };
                    if expected_body_len.is_none() {
                        expected_body_len = content_length(&request[..header_end]);
                    }
                    if request.len().saturating_sub(header_end + 4)
                        >= expected_body_len.unwrap_or(0)
                    {
                        break header_end;
                    }
                };
                let headers_text = String::from_utf8_lossy(&request[..header_end]);
                let body = String::from_utf8_lossy(
                    &request[header_end + 4
                        ..(header_end + 4 + expected_body_len.unwrap_or(0)).min(request.len())],
                )
                .into_owned();
                let mut lines = headers_text.lines();
                let Some((method, path, _)) = lines.next().and_then(|line| {
                    let mut words = line.split_whitespace();
                    Some((words.next()?, words.next()?, words.next()?))
                }) else {
                    return;
                };
                let recorded = RecordedRequest {
                    method: method.to_string(),
                    path: path.to_string(),
                    headers: lines
                        .filter_map(|line| {
                            let (name, value) = line.split_once(':')?;
                            Some((name.trim().to_ascii_lowercase(), value.trim().to_string()))
                        })
                        .collect(),
                    body,
                };
                let _ = tx.send(recorded);

                let path = path.trim_start_matches('/');
                let (content_type, body) = if path.ends_with("chat/completions") {
                    (
                        "text/event-stream",
                        concat!(
                            "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":null}]}\n\n",
                            "data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\n",
                            "data: [DONE]\n\n",
                        ),
                    )
                } else if path == "v1/messages" {
                    (
                        "text/event-stream",
                        concat!(
                            "data: {\"type\":\"message_start\",\"message\":{\"usage\":{\"input_tokens\":1}}}\n\n",
                            "data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"ok\"}}\n\n",
                            "data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":1}}\n\n",
                            "data: {\"type\":\"message_stop\"}\n\n",
                        ),
                    )
                } else if path == "tokenize" || path == "v1/messages/count_tokens" {
                    ("application/json", r#"{"count":7,"input_tokens":7}"#)
                } else if path.ends_with("models") {
                    ("application/json", r#"{"data":[{"id":"m"}]}"#)
                } else {
                    (
                        "application/json",
                        r#"{"data":[{"id":"m","context_length":32768}],"version":"test"}"#,
                    )
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}"), rx)
}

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

/// An SSE server that answers with its headers at once, stays byte-silent for
/// `gap` (an engine reading a prompt), then sends `body` and closes.
pub(crate) async fn serve_sse_after_silence(
    gap: std::time::Duration,
    body: impl Into<String>,
) -> String {
    let body = body.into();
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind silent SSE listener");
    let addr = listener.local_addr().expect("listener addr");
    tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("accept SSE request");
        let mut buf = [0_u8; 4096];
        let _ = socket.read(&mut buf).await.expect("read SSE request");
        let head =
            "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
        socket.write_all(head.as_bytes()).await.expect("write head");
        socket.flush().await.expect("flush head");
        tokio::time::sleep(gap).await;
        let _ = socket.write_all(body.as_bytes()).await;
    });
    format!("http://{addr}")
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
        // One task per connection, and the whole request head read before the
        // reply: a client may open several connections at once (engine
        // probes), and one that has not sent yet must not hold up the rest.
        while let Ok((mut socket, _)) = listener.accept().await {
            counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let body = body.clone();
            tokio::spawn(async move {
                let mut request = Vec::new();
                let mut buf = [0_u8; 4096];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    match socket.read(&mut buf).await {
                        Ok(0) | Err(_) => return,
                        Ok(read) => request.extend_from_slice(&buf[..read]),
                    }
                }
                let response = format!(
                    "HTTP/1.1 {status} Error\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = socket.write_all(response.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}"), hits)
}

/// A listener that answers its requests in order with `responses` (status,
/// content type, body), the last one again for any request after them, and
/// sends each request's body on the channel — for asserting what a request
/// carried and how it was retried.
pub(crate) async fn serve_scripted(
    responses: Vec<(u16, &'static str, String)>,
) -> (String, tokio::sync::mpsc::UnboundedReceiver<String>) {
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind scripted listener");
    let addr = listener.local_addr().expect("listener addr");
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    tokio::spawn(async move {
        let mut served = 0_usize;
        while let Ok((mut socket, _)) = listener.accept().await {
            let (status, content_type, body) = responses[served.min(responses.len() - 1)].clone();
            served += 1;
            let mut request = Vec::new();
            let mut buf = [0_u8; 4096];
            while let Ok(read) = socket.read(&mut buf).await {
                if read == 0 {
                    break;
                }
                request.extend_from_slice(&buf[..read]);
                let Some(header_end) = find_header_end(&request) else {
                    continue;
                };
                let expected = content_length(&request[..header_end]).unwrap_or(0);
                if request.len().saturating_sub(header_end + 4) >= expected {
                    let sent = String::from_utf8_lossy(
                        &request[header_end + 4..header_end + 4 + expected],
                    )
                    .to_string();
                    let _ = tx.send(sent);
                    break;
                }
            }
            let response = format!(
                "HTTP/1.1 {status} X\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
        }
    });
    (format!("http://{addr}"), rx)
}
