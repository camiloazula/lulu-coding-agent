//! Just enough HTTP/1.1 for the example: one request per connection, a
//! `Content-Length` body, and a server-sent-events response that ends when
//! the host closes the connection. A real host would put a server library
//! here; nothing else in the example depends on how the bytes move.

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// Largest request head (request line and headers) the host reads.
const MAX_HEAD_BYTES: usize = 16 * 1024;

/// Largest request body the host reads. A history grows with the
/// conversation, so this is generous.
pub(crate) const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

pub(crate) struct Request {
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) body: Vec<u8>,
}

/// A response status the host sends instead of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    BadRequest,
    NotFound,
    MethodNotAllowed,
    PayloadTooLarge,
}

impl Status {
    fn line(self) -> &'static str {
        match self {
            Self::BadRequest => "400 Bad Request",
            Self::NotFound => "404 Not Found",
            Self::MethodNotAllowed => "405 Method Not Allowed",
            Self::PayloadTooLarge => "413 Payload Too Large",
        }
    }
}

/// Read one request. The outer error is the connection failing; the inner
/// one is a request the host refuses.
pub(crate) async fn read_request<S: AsyncRead + Unpin>(
    stream: &mut S,
) -> std::io::Result<Result<Request, Status>> {
    let mut buffer = Vec::with_capacity(4096);
    let head_end = loop {
        if let Some(end) = find_head_end(&buffer) {
            break end;
        }
        if buffer.len() > MAX_HEAD_BYTES {
            return Ok(Err(Status::PayloadTooLarge));
        }
        let mut chunk = [0_u8; 4096];
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Ok(Err(Status::BadRequest));
        }
        buffer.extend_from_slice(&chunk[..read]);
    };

    let Ok(head) = std::str::from_utf8(&buffer[..head_end]) else {
        return Ok(Err(Status::BadRequest));
    };
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(path)) = (request_line.next(), request_line.next()) else {
        return Ok(Err(Status::BadRequest));
    };
    let (method, path) = (method.to_string(), path.to_string());
    let mut content_length = 0_usize;
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.trim().eq_ignore_ascii_case("content-length") {
            let Ok(length) = value.trim().parse() else {
                return Ok(Err(Status::BadRequest));
            };
            content_length = length;
        }
    }
    if content_length > MAX_BODY_BYTES {
        return Ok(Err(Status::PayloadTooLarge));
    }

    let mut body = buffer.split_off(head_end + 4);
    if body.len() < content_length {
        let already = body.len();
        body.resize(content_length, 0);
        stream.read_exact(&mut body[already..]).await?;
    }
    body.truncate(content_length);
    Ok(Ok(Request { method, path, body }))
}

fn find_head_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

/// A complete plain-text response with `status`.
pub(crate) async fn write_status<S: AsyncWrite + Unpin>(
    stream: &mut S,
    status: Status,
    detail: &str,
) -> std::io::Result<()> {
    let allow = if status == Status::MethodNotAllowed {
        "allow: POST\r\n"
    } else {
        ""
    };
    let body = format!("{detail}\n");
    let response = format!(
        "HTTP/1.1 {}\r\ncontent-type: text/plain; charset=utf-8\r\ncontent-length: {}\r\n{allow}connection: close\r\n\r\n{body}",
        status.line(),
        body.len(),
    );
    stream.write_all(response.as_bytes()).await?;
    stream.shutdown().await
}

/// The head of an event stream. The body is the frames that follow; it
/// ends when the host closes the connection.
pub(crate) async fn write_stream_head<S: AsyncWrite + Unpin>(
    stream: &mut S,
) -> std::io::Result<()> {
    stream
        .write_all(
            b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncache-control: no-cache\r\nconnection: close\r\n\r\n",
        )
        .await?;
    stream.flush().await
}

/// One server-sent event carrying `json` as its data.
pub(crate) async fn write_event<S: AsyncWrite + Unpin>(
    stream: &mut S,
    json: &str,
) -> std::io::Result<()> {
    stream
        .write_all(format!("data: {json}\n\n").as_bytes())
        .await?;
    stream.flush().await
}
