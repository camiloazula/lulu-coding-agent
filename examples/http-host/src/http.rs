//! Just enough HTTP/1.1 for the example: one request per connection, a
//! `Content-Length` body, and a server-sent-events response that ends when
//! the host closes the connection. A real host would put a server library
//! here; nothing else in the example depends on how the bytes move.

use std::net::{Ipv4Addr, Ipv6Addr};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::Limits;

/// Largest request head (request line and headers) the host reads.
const MAX_HEAD_BYTES: usize = 16 * 1024;

/// Largest request body the host reads. A history grows with the
/// conversation, so this is generous.
pub(crate) const MAX_BODY_BYTES: usize = 8 * 1024 * 1024;

pub(crate) struct Request {
    pub(crate) method: String,
    pub(crate) path: String,
    /// The `Content-Type` header, if the request sent one.
    pub(crate) content_type: Option<String>,
    pub(crate) body: Vec<u8>,
}

/// A request the host refuses: the status and a line saying why.
pub(crate) type Refusal = (Status, &'static str);

/// A response status the host sends instead of a stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    BadRequest,
    Forbidden,
    NotFound,
    MethodNotAllowed,
    RequestTimeout,
    PayloadTooLarge,
    UnsupportedMediaType,
    NotImplemented,
    ServiceUnavailable,
}

impl Status {
    fn line(self) -> &'static str {
        match self {
            Self::BadRequest => "400 Bad Request",
            Self::Forbidden => "403 Forbidden",
            Self::NotFound => "404 Not Found",
            Self::MethodNotAllowed => "405 Method Not Allowed",
            Self::RequestTimeout => "408 Request Timeout",
            Self::PayloadTooLarge => "413 Payload Too Large",
            Self::UnsupportedMediaType => "415 Unsupported Media Type",
            Self::NotImplemented => "501 Not Implemented",
            Self::ServiceUnavailable => "503 Service Unavailable",
        }
    }
}

/// The headers the host reads; it ignores the rest.
#[derive(Default)]
struct Headers<'a> {
    content_length: Option<&'a str>,
    content_type: Option<&'a str>,
    host: Option<&'a str>,
    origin: bool,
    transfer_encoding: bool,
}

impl<'a> Headers<'a> {
    fn parse(lines: impl Iterator<Item = &'a str>) -> Result<Self, Refusal> {
        let mut headers = Self::default();
        for line in lines {
            let Some((name, value)) = line.split_once(':') else {
                continue;
            };
            let (name, value) = (name.trim(), value.trim());
            let slot = if name.eq_ignore_ascii_case("content-length") {
                &mut headers.content_length
            } else if name.eq_ignore_ascii_case("content-type") {
                &mut headers.content_type
            } else if name.eq_ignore_ascii_case("host") {
                &mut headers.host
            } else {
                headers.origin |= name.eq_ignore_ascii_case("origin");
                headers.transfer_encoding |= name.eq_ignore_ascii_case("transfer-encoding");
                continue;
            };
            // Two copies of a header that frames or routes the request are
            // how requests get smuggled past a proxy; refuse rather than pick.
            if slot.replace(value).is_some() {
                return Err((Status::BadRequest, "a header appears twice"));
            }
        }
        Ok(headers)
    }
}

/// Read one request, the head within `limits.head_timeout` and the body
/// within `limits.body_timeout`. The outer error is the connection failing;
/// the inner one is a request the host refuses.
pub(crate) async fn read_request<S: AsyncRead + Unpin>(
    stream: &mut S,
    limits: &Limits,
) -> std::io::Result<Result<Request, Refusal>> {
    let Ok(read) = tokio::time::timeout(limits.head_timeout, read_head(stream)).await else {
        return Ok(Err((
            Status::RequestTimeout,
            "the request head did not arrive in time",
        )));
    };
    let (mut buffer, head_end) = match read? {
        Ok(head) => head,
        Err(refusal) => return Ok(Err(refusal)),
    };

    let Ok(head) = std::str::from_utf8(&buffer[..head_end]) else {
        return Ok(Err((Status::BadRequest, "the request head is not UTF-8")));
    };
    let mut lines = head.split("\r\n");
    let mut request_line = lines.next().unwrap_or_default().split(' ');
    let (Some(method), Some(path)) = (request_line.next(), request_line.next()) else {
        return Ok(Err((Status::BadRequest, "malformed request line")));
    };
    let (method, path) = (method.to_string(), path.to_string());
    let headers = match Headers::parse(lines) {
        Ok(headers) => headers,
        Err(refusal) => return Ok(Err(refusal)),
    };
    // Checks on who is asking come before anything about the body, so a
    // refused caller learns nothing more.
    if let Err(refusal) = check_caller(&headers) {
        return Ok(Err(refusal));
    }
    if headers.transfer_encoding {
        return Ok(Err((
            Status::NotImplemented,
            "Transfer-Encoding is not supported; send Content-Length",
        )));
    }
    let content_length = match headers.content_length.map(str::parse::<usize>) {
        None => 0,
        Some(Ok(length)) => length,
        Some(Err(_)) => return Ok(Err((Status::BadRequest, "Content-Length is not a number"))),
    };
    if content_length > MAX_BODY_BYTES {
        return Ok(Err((Status::PayloadTooLarge, "the body is too large")));
    }
    let content_type = headers.content_type.map(str::to_string);

    let mut body = buffer.split_off(head_end + 4);
    if body.len() < content_length {
        // Read what is left as it arrives rather than allocating the
        // declared length up front: a client can claim a length it never
        // sends.
        let remaining = content_length - body.len();
        let mut rest = (&mut *stream).take(remaining as u64);
        let read = rest.read_to_end(&mut body);
        let Ok(read) = tokio::time::timeout(limits.body_timeout, read).await else {
            return Ok(Err((
                Status::RequestTimeout,
                "the request body did not arrive in time",
            )));
        };
        read?;
        if body.len() < content_length {
            return Ok(Err((
                Status::BadRequest,
                "the body ended before Content-Length bytes",
            )));
        }
    }
    body.truncate(content_length);
    Ok(Ok(Request {
        method,
        path,
        content_type,
        body,
    }))
}

/// Read until the end of the head. Returns the bytes read so far (the head
/// and any body that came with it) and where the head ends.
async fn read_head<S: AsyncRead + Unpin>(
    stream: &mut S,
) -> std::io::Result<Result<(Vec<u8>, usize), Refusal>> {
    let mut buffer = Vec::with_capacity(4096);
    loop {
        if let Some(end) = find_head_end(&buffer) {
            return Ok(Ok((buffer, end)));
        }
        if buffer.len() > MAX_HEAD_BYTES {
            return Ok(Err((
                Status::PayloadTooLarge,
                "the request head is too large",
            )));
        }
        let mut chunk = [0_u8; 4096];
        let read = stream.read(&mut chunk).await?;
        if read == 0 {
            return Ok(Err((Status::BadRequest, "the request head is incomplete")));
        }
        buffer.extend_from_slice(&chunk[..read]);
    }
}

fn find_head_end(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

/// Refuse a request a web page could have sent. A browser adds `Origin` to
/// every cross-site POST, including the "simple" ones it sends without
/// asking the server first. A page that rebinds its own DNS name to
/// 127.0.0.1 reaches the host as same-origin, but its requests still name
/// that DNS name in `Host`.
fn check_caller(headers: &Headers<'_>) -> Result<(), Refusal> {
    if headers.origin {
        return Err((
            Status::Forbidden,
            "requests from web pages are refused (Origin header present)",
        ));
    }
    if !headers.host.is_some_and(is_loopback_host) {
        return Err((
            Status::Forbidden,
            "Host must be localhost, 127.0.0.1, or [::1]",
        ));
    }
    Ok(())
}

/// Whether a `Host` value names this machine: `localhost` or a loopback IP
/// literal (IPv6 in brackets), each with an optional port.
fn is_loopback_host(host: &str) -> bool {
    if let Some(rest) = host.strip_prefix('[') {
        let Some((address, after)) = rest.split_once(']') else {
            return false;
        };
        let port_ok = after.is_empty() || after.strip_prefix(':').is_some_and(is_port);
        return port_ok && address.parse::<Ipv6Addr>().is_ok_and(|ip| ip.is_loopback());
    }
    let (name, port_ok) = match host.split_once(':') {
        Some((name, port)) => (name, is_port(port)),
        None => (host, true),
    };
    port_ok
        && (name.eq_ignore_ascii_case("localhost")
            || name.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_loopback()))
}

fn is_port(port: &str) -> bool {
    !port.is_empty()
        && port.bytes().all(|byte| byte.is_ascii_digit())
        && port.parse::<u16>().is_ok()
}

/// Whether `content_type` is `application/json`, parameters aside.
pub(crate) fn is_json(content_type: Option<&str>) -> bool {
    content_type
        .and_then(|value| value.split(';').next())
        .is_some_and(|media| media.trim().eq_ignore_ascii_case("application/json"))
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

/// Read and drop whatever the client still sends, until it closes. Closing
/// a socket with unread bytes resets the connection, and the client can
/// lose the response it has not read yet.
pub(crate) async fn discard<S: AsyncRead + Unpin>(stream: &mut S) -> std::io::Result<()> {
    let mut chunk = [0_u8; 4096];
    while stream.read(&mut chunk).await? > 0 {}
    Ok(())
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
