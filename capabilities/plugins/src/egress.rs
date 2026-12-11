//! Lulu's egress proxy for plugins: one loopback listener that judges every
//! host a plugin's program reaches, with the rules the in-tree browser
//! applies (`milo-guards`' URL rules, through `judge_address`).
//!
//! It speaks the two things an HTTP proxy is asked:
//!
//! - `CONNECT host:port`: the host and port are judged. If they pass, the
//!   answer is `200 Connection Established` and the rest is an opaque
//!   two-way tunnel. There is no TLS library here and nothing is read inside
//!   the tunnel, so what the plugin's program sends is its own.
//! - A request with an absolute-form target (`GET http://host/path`): the
//!   URL is judged, and a pass is forwarded as one request in origin form
//!   with `Connection: close`.
//!
//! A refusal is `403 Forbidden` and the reason is the body, so the program
//! that made the request can show it. Every verdict is logged at debug.
//!
//! The proxy is small on purpose. The request head is capped, every wait has a
//! timeout, and at most [`MAX_CONNECTIONS`] connections run at once. It
//! judges a host by its spelling and then by every address the name resolves
//! to, and connects only to the addresses it judged, so a name cannot pass as
//! public and then connect to a private address, this machine included.
//! Loopback is allowed by its spelling alone (`localhost`, `*.localhost`, a
//! loopback address), is never looked up, and never reaches the proxy itself.
//!
//! It is a filter for a plugin's server, not a sandbox. The model's `bash`
//! gets nothing from it: with the sandbox's network on, a command reaches the
//! network directly; with it off, the kernel refuses every socket, the
//! proxy's loopback port among them.
//!
//! One proxy serves every plugin of a plugins capability (every agent that
//! shares it: the sessions of one folder in the app), and lives as long as the
//! MCP servers that use it: [`EgressHub`] starts it with the first server that
//! asks for the address and stops it in `shutdown`.

use std::fmt::Write as _;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use capabilities_core::guard_paths::{describe_findings, judge_address, workspace_guard_paths};
use capabilities_core::EgressProxyHost;
use milo_guards::Paths;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{oneshot, Semaphore};
use tokio::task::{JoinHandle, JoinSet};

/// The most connections served at once; one more is answered `503`.
pub const MAX_CONNECTIONS: usize = 64;
/// The most a request head (the request line and the headers) may take.
pub const MAX_HEAD_BYTES: usize = 16 * 1024;
/// How long a client has to send its head.
const HEAD_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a connect to the host may take.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// The most one forwarded plain-HTTP exchange may last.
const FORWARD_TIMEOUT: Duration = Duration::from_secs(600);
/// How long a tunnel stays open in one direction once the other has ended:
/// a host that went away without a word must not hold a slot for ever.
const TUNNEL_DRAIN: Duration = Duration::from_secs(60);
/// How long `shutdown` waits for the connections to end.
const STOP_TIMEOUT: Duration = Duration::from_secs(5);

/// The proxy of one plugins capability: started on demand, closed by
/// `shutdown` until the capability is configured again (`reopen`).
#[derive(Default)]
pub struct EgressHub {
    running: tokio::sync::Mutex<Option<Running>>,
    /// The address while it runs, for `/status` (read without waiting).
    address: Mutex<Option<SocketAddr>>,
    closed: AtomicBool,
}

struct Running {
    address: SocketAddr,
    /// Tells the accept loop to stop: it closes the listener, then ends every
    /// connection and waits until each is gone.
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl EgressHub {
    /// The address while the proxy runs.
    #[must_use]
    pub fn running_at(&self) -> Option<SocketAddr> {
        *self.address.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stop the proxy and its connections, and let none start again until
    /// `reopen`. When it returns, the port and every tunnel are closed.
    /// Called again, it does nothing.
    pub async fn shutdown(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let mut running = self.running.lock().await;
        if let Some(found) = running.take() {
            let Running { stop, mut task, .. } = found;
            let _ = stop.send(());
            if tokio::time::timeout(STOP_TIMEOUT, &mut task).await.is_err() {
                tracing::warn!("plugins egress proxy did not stop in time");
                task.abort();
            }
        }
        *self.address.lock().unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Let the proxy start again after `shutdown`, when the next server asks:
    /// the plugins capability was configured again.
    pub fn reopen(&self) {
        self.closed.store(false, Ordering::SeqCst);
    }
}

/// A hub dropped without `shutdown` (a bundle torn down some other way) still
/// leaves no listener behind: dropping a task's handle would only detach it.
impl Drop for EgressHub {
    fn drop(&mut self) {
        if let Some(found) = self.running.get_mut().take() {
            found.task.abort();
        }
    }
}

#[async_trait::async_trait]
impl EgressProxyHost for EgressHub {
    async fn address(&self) -> Result<String, String> {
        let mut running = self.running.lock().await;
        if self.closed.load(Ordering::SeqCst) {
            return Err("the plugins capability is shut down".to_owned());
        }
        if let Some(found) = running.as_ref() {
            return Ok(found.address.to_string());
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .map_err(|error| format!("cannot listen on the loopback interface: {error}"))?;
        let address = listener
            .local_addr()
            .map_err(|error| format!("cannot read the proxy's address: {error}"))?;
        let paths = Arc::new(workspace_guard_paths(&[]));
        let (stop, stopped) = oneshot::channel();
        let task = tokio::spawn(serve(listener, address, paths, stopped));
        tracing::debug!(%address, "plugins egress proxy started");
        *running = Some(Running {
            address,
            stop,
            task,
        });
        *self.address.lock().unwrap_or_else(PoisonError::into_inner) = Some(address);
        Ok(address.to_string())
    }
}

/// Accept connections until `stopped` fires (or its sender is dropped), then
/// close the listener and end every connection, waiting for each.
async fn serve(
    listener: TcpListener,
    own: SocketAddr,
    paths: Arc<Paths>,
    mut stopped: oneshot::Receiver<()>,
) {
    let slots = Arc::new(Semaphore::new(MAX_CONNECTIONS));
    let mut connections = JoinSet::new();
    loop {
        let accepted = tokio::select! {
            _ = &mut stopped => break,
            accepted = listener.accept() => accepted,
        };
        let Ok((stream, _)) = accepted else {
            // A failed accept (out of descriptors) is retried after a pause
            // rather than ending the proxy.
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        };
        // Reap the finished ones, so the set does not grow.
        while connections.try_join_next().is_some() {}
        match Arc::clone(&slots).try_acquire_owned() {
            Ok(permit) => {
                let paths = Arc::clone(&paths);
                connections.spawn(async move {
                    let _permit = permit;
                    handle(stream, own, &paths).await;
                });
            }
            Err(_) => {
                connections.spawn(async move {
                    let mut stream = stream;
                    reply(
                        &mut stream,
                        "503 Service Unavailable",
                        "lulu's egress proxy has too many connections open\n",
                    )
                    .await;
                });
            }
        }
    }
    drop(listener);
    connections.shutdown().await;
}

/// One status line and a plain-text body, then the connection closes.
async fn reply(stream: &mut TcpStream, status: &str, body: &str) {
    let text = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(text.as_bytes()).await;
    let _ = stream.shutdown().await;
    // Read what the client is still sending, a little: closing on unread bytes
    // resets the connection, and the client would lose the answer.
    let mut sink = [0_u8; 4096];
    let mut total = 0_usize;
    let _ = tokio::time::timeout(Duration::from_millis(200), async {
        while let Ok(read) = stream.read(&mut sink).await {
            total += read;
            if read == 0 || total > 128 * 1024 {
                break;
            }
        }
    })
    .await;
}

/// A request the proxy answers without forwarding: the status line and the
/// body.
struct Refusal {
    status: &'static str,
    body: String,
}

impl Refusal {
    fn new(status: &'static str, body: impl Into<String>) -> Self {
        Self {
            status,
            body: format!("{}\n", body.into()),
        }
    }

    fn bad(body: impl Into<String>) -> Self {
        Self::new("400 Bad Request", body)
    }

    /// A host the rules refuse: `403`, and why.
    fn blocked(host: &str, port: u16, why: &str) -> Self {
        Self::new(
            "403 Forbidden",
            format!("lulu blocked the connection to {host}:{port}: {why}"),
        )
    }
}

async fn handle(mut client: TcpStream, own: SocketAddr, paths: &Paths) {
    let outcome = match tokio::time::timeout(HEAD_TIMEOUT, read_head(&mut client)).await {
        Ok(Ok(head)) => route(&mut client, head, own, paths).await,
        Ok(Err(refusal)) => Err(refusal),
        Err(_) => Err(Refusal::new(
            "408 Request Timeout",
            "no request arrived in time",
        )),
    };
    if let Err(refusal) = outcome {
        reply(&mut client, refusal.status, &refusal.body).await;
    }
}

/// A request head, read, and the bytes that came after it.
struct Head {
    method: String,
    target: String,
    headers: Vec<(String, String)>,
    /// Read past the blank line: the start of the body, or of a tunnel.
    rest: Vec<u8>,
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn read_head(client: &mut TcpStream) -> Result<Head, Refusal> {
    let mut buffer = Vec::with_capacity(1024);
    let end = loop {
        if let Some(at) = find_blank_line(&buffer) {
            break at;
        }
        if buffer.len() > MAX_HEAD_BYTES {
            return Err(Refusal::new(
                "431 Request Header Fields Too Large",
                format!("the request head is longer than {MAX_HEAD_BYTES} bytes"),
            ));
        }
        let mut chunk = [0_u8; 2048];
        let read = client
            .read(&mut chunk)
            .await
            .map_err(|error| Refusal::bad(format!("the request cannot be read: {error}")))?;
        if read == 0 {
            return Err(Refusal::bad("the connection closed before a request"));
        }
        buffer.extend_from_slice(&chunk[..read]);
    };
    if end > MAX_HEAD_BYTES {
        return Err(Refusal::new(
            "431 Request Header Fields Too Large",
            format!("the request head is longer than {MAX_HEAD_BYTES} bytes"),
        ));
    }
    let text = std::str::from_utf8(&buffer[..end])
        .map_err(|_| Refusal::bad("the request head is not text"))?;
    let mut lines = text.split("\r\n");
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split(' ');
    let (Some(method), Some(target), Some(version), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(Refusal::bad(
            "the request line is not METHOD TARGET VERSION",
        ));
    };
    if !version.starts_with("HTTP/1.") || target.is_empty() {
        return Err(Refusal::bad("only HTTP/1.x requests are served"));
    }
    if !is_token(method) {
        return Err(Refusal::bad("the method is not valid"));
    }
    let mut headers = Vec::new();
    for line in lines {
        let Some((name, value)) = line.split_once(':') else {
            return Err(Refusal::bad("a header has no colon"));
        };
        if !is_token(name) {
            return Err(Refusal::bad("a header name is not valid"));
        }
        // A lone CR or LF is a line break to some servers: forwarded, it
        // would start a header (or a request) nobody judged.
        if value.chars().any(|c| c.is_control() && c != '\t') {
            return Err(Refusal::bad("a header value holds a control character"));
        }
        headers.push((name.to_owned(), value.trim().to_owned()));
    }
    Ok(Head {
        method: method.to_owned(),
        target: target.to_owned(),
        headers,
        rest: buffer[end + 4..].to_vec(),
    })
}

/// Where the first `\r\n\r\n` starts.
fn find_blank_line(buffer: &[u8]) -> Option<usize> {
    buffer.windows(4).position(|window| window == b"\r\n\r\n")
}

/// An HTTP token (RFC 9110 §5.6.2): what a method or a header name is made of.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn is_token(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
}

async fn route(
    client: &mut TcpStream,
    head: Head,
    own: SocketAddr,
    paths: &Paths,
) -> Result<(), Refusal> {
    if head.method.eq_ignore_ascii_case("CONNECT") {
        connect(client, head, own, paths).await
    } else {
        forward(client, head, own, paths).await
    }
}

/// `CONNECT host:port`.
async fn connect(
    client: &mut TcpStream,
    head: Head,
    own: SocketAddr,
    paths: &Paths,
) -> Result<(), Refusal> {
    let (host, port) =
        split_authority(&head.target).ok_or_else(|| Refusal::bad("CONNECT needs host:port"))?;
    let mut upstream = open(&host, port, "https", own, paths, "CONNECT").await?;
    client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await
        .map_err(|error| Refusal::bad(error.to_string()))?;
    if !head.rest.is_empty() {
        let _ = upstream.write_all(&head.rest).await;
    }
    tunnel(client, &mut upstream).await;
    Ok(())
}

/// Copy both ways until both ends are done. Once one direction has ended, the
/// other has [`TUNNEL_DRAIN`] to finish: a peer that vanished without closing
/// would otherwise hold the connection, and its slot, for good.
async fn tunnel(client: &mut TcpStream, upstream: &mut TcpStream) {
    let (mut client_read, mut client_write) = client.split();
    let (mut upstream_read, mut upstream_write) = upstream.split();
    let up = async {
        let _ = tokio::io::copy(&mut client_read, &mut upstream_write).await;
        let _ = upstream_write.shutdown().await;
    };
    let down = async {
        let _ = tokio::io::copy(&mut upstream_read, &mut client_write).await;
        let _ = client_write.shutdown().await;
    };
    tokio::pin!(up, down);
    tokio::select! {
        () = &mut up => { let _ = tokio::time::timeout(TUNNEL_DRAIN, down).await; }
        () = &mut down => { let _ = tokio::time::timeout(TUNNEL_DRAIN, up).await; }
    }
}

/// A plain-HTTP request with an absolute-form target.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
async fn forward(
    client: &mut TcpStream,
    head: Head,
    own: SocketAddr,
    paths: &Paths,
) -> Result<(), Refusal> {
    let url = url::Url::parse(&head.target).map_err(|_| {
        Refusal::bad("this is a proxy: send an absolute http:// address, or CONNECT host:port")
    })?;
    if url.scheme() != "http" {
        return Err(Refusal::bad(
            "only http:// addresses are forwarded; https goes through CONNECT",
        ));
    }
    let (Some(host), Some(port)) = (url.host_str(), url.port_or_known_default()) else {
        return Err(Refusal::bad("the address has no host"));
    };
    let host = host
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_owned();
    let mut length = 0_u64;
    let mut seen_length = false;
    for (name, value) in &head.headers {
        if name.eq_ignore_ascii_case("transfer-encoding") {
            return Err(Refusal::new(
                "501 Not Implemented",
                "lulu's egress proxy does not forward chunked bodies over plain http",
            ));
        }
        if name.eq_ignore_ascii_case("upgrade") {
            return Err(Refusal::new(
                "501 Not Implemented",
                "lulu's egress proxy does not forward upgrades over plain http",
            ));
        }
        if name.eq_ignore_ascii_case("content-length") {
            // Digits only: `+5` parses here and reads otherwise elsewhere.
            let parsed = Some(value)
                .filter(|value| !value.is_empty() && value.bytes().all(|b| b.is_ascii_digit()))
                .and_then(|value| value.parse::<u64>().ok())
                .ok_or_else(|| Refusal::bad("Content-Length is not a number"))?;
            if seen_length && parsed != length {
                return Err(Refusal::bad("Content-Length differs between headers"));
            }
            seen_length = true;
            length = parsed;
        }
    }
    let mut upstream = open(&host, port, "http", own, paths, &head.method).await?;

    // The request again, in origin form, for one exchange.
    let target = &url[url::Position::BeforePath..url::Position::AfterQuery];
    let mut out = format!("{} {} HTTP/1.1\r\n", head.method, target);
    let _ = write!(
        out,
        "Host: {}\r\n",
        &url[url::Position::BeforeHost..url::Position::AfterPort]
    );
    for (name, value) in &head.headers {
        let drop = [
            "host",
            "connection",
            "proxy-connection",
            "proxy-authorization",
            "keep-alive",
        ]
        .iter()
        .any(|dropped| name.eq_ignore_ascii_case(dropped));
        if !drop {
            let _ = write!(out, "{name}: {value}\r\n");
        }
    }
    out.push_str("Connection: close\r\n\r\n");
    upstream
        .write_all(out.as_bytes())
        .await
        .map_err(|error| Refusal::new("502 Bad Gateway", format!("the host closed: {error}")))?;

    // Exactly the body the head announced goes up; anything the client sent
    // after it (a second request) is never forwarded, since it was not judged.
    let already = usize::try_from(length).map_or(head.rest.len(), |l| l.min(head.rest.len()));
    let _ = upstream.write_all(&head.rest[..already]).await;
    let remaining = length - already as u64;
    let (mut client_read, mut client_write) = client.split();
    let (mut upstream_read, mut upstream_write) = upstream.split();
    let up = async {
        if remaining > 0 {
            let mut body = (&mut client_read).take(remaining);
            let _ = tokio::io::copy(&mut body, &mut upstream_write).await;
        }
        // The client's bytes after the body are not read: wait for the answer.
        std::future::pending::<()>().await;
    };
    let down = async {
        let _ = tokio::io::copy(&mut upstream_read, &mut client_write).await;
        let _ = client_write.shutdown().await;
    };
    let _ = tokio::time::timeout(FORWARD_TIMEOUT, async {
        tokio::select! { () = up => {}, () = down => {} }
    })
    .await;
    Ok(())
}

/// Judge `host:port` and connect to it: the refusal if the rules say no, or
/// a connection to an address that passed.
async fn open(
    host: &str,
    port: u16,
    scheme: &str,
    own: SocketAddr,
    paths: &Paths,
    method: &str,
) -> Result<TcpStream, Refusal> {
    let addresses = match judged(host, port, scheme, own, paths).await {
        Ok(addresses) => addresses,
        Err(Denied::Rule(why)) => {
            tracing::debug!(%method, host, port, verdict = "refuse", reason = %why, "plugins egress");
            return Err(Refusal::blocked(host, port, &why));
        }
        Err(Denied::Unresolved(why)) => {
            tracing::debug!(%method, host, port, verdict = "unresolved", reason = %why, "plugins egress");
            return Err(Refusal::new(
                "502 Bad Gateway",
                format!("cannot reach {host}:{port}: {why}"),
            ));
        }
    };
    tracing::debug!(%method, host, port, verdict = "allow", "plugins egress");
    // The addresses that were judged, and no others: nothing is looked up
    // again between the verdict and the connect.
    match tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(&addresses[..])).await {
        Ok(Ok(stream)) => Ok(stream),
        Ok(Err(error)) => Err(Refusal::new(
            "502 Bad Gateway",
            format!("cannot connect to {host}:{port}: {error}"),
        )),
        Err(_) => Err(Refusal::new(
            "504 Gateway Timeout",
            format!("{host}:{port} did not answer in time"),
        )),
    }
}

/// Why a host is not connected to.
#[derive(Debug, PartialEq, Eq)]
enum Denied {
    /// The rules refuse it; the words say why.
    Rule(String),
    /// The name could not be looked up.
    Unresolved(String),
}

/// The addresses to connect to for `host:port`, or why there are none.
async fn judged(
    host: &str,
    port: u16,
    scheme: &str,
    own: SocketAddr,
    paths: &Paths,
) -> Result<Vec<SocketAddr>, Denied> {
    if port == 0 {
        return Err(Denied::Rule("port 0 is not a port".to_owned()));
    }
    // Loopback by spelling is allowed by rule, and is never looked up: a
    // `localhost` the hosts file points elsewhere still means this machine.
    if let Some(candidates) = loopback_candidates(host, port) {
        return unless_self(candidates, own);
    }
    // The spelling first: a name or a literal address the rules refuse is
    // never looked up.
    refuse_findings(scheme, host, port, paths).map_err(Denied::Rule)?;
    let candidates: Vec<SocketAddr> = match host.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, port)],
        Err(_) => tokio::time::timeout(CONNECT_TIMEOUT, tokio::net::lookup_host((host, port)))
            .await
            .map_err(|_| Denied::Unresolved("the name did not resolve in time".to_owned()))?
            .map_err(|error| Denied::Unresolved(format!("the name does not resolve: {error}")))?
            .collect(),
    };
    judge_resolved(scheme, host, port, &candidates, paths)?;
    Ok(candidates)
}

/// Each address a name spelled as a public host stands for, judged by the
/// same rules. Loopback is no exception here: a public name that points at
/// this machine is the rebinding the rules refuse, not a dev server.
fn judge_resolved(
    scheme: &str,
    host: &str,
    port: u16,
    candidates: &[SocketAddr],
    paths: &Paths,
) -> Result<(), Denied> {
    if candidates.is_empty() {
        return Err(Denied::Unresolved("the name does not resolve".to_owned()));
    }
    for candidate in candidates {
        refuse_findings(scheme, &candidate.ip().to_string(), port, paths).map_err(|why| {
            Denied::Rule(if host.parse::<IpAddr>().is_ok() {
                why
            } else {
                format!("the name resolves to {}: {why}", candidate.ip())
            })
        })?;
    }
    Ok(())
}

/// `candidates`, unless one is the proxy itself: a request to the proxy
/// through the proxy only spends slots.
fn unless_self(candidates: Vec<SocketAddr>, own: SocketAddr) -> Result<Vec<SocketAddr>, Denied> {
    if candidates
        .iter()
        .any(|candidate| candidate.port() == own.port())
    {
        return Err(Denied::Rule("it is lulu's egress proxy itself".to_owned()));
    }
    Ok(candidates)
}

/// Err with the rules' reason when they find something in the address.
fn refuse_findings(scheme: &str, host: &str, port: u16, paths: &Paths) -> Result<(), String> {
    let shown = if host.contains(':') {
        format!("[{host}]")
    } else {
        host.to_owned()
    };
    let findings = judge_address(&format!("{scheme}://{shown}:{port}/"), paths);
    if findings.is_empty() {
        Ok(())
    } else {
        Err(describe_findings(&findings))
    }
}

/// Where `host` is spelled as a place on this machine, the loopback addresses
/// to connect to: `localhost` (one trailing dot allowed, as the rules allow
/// it) and a name under `.localhost` are both loopback addresses (RFC 6761); a
/// loopback address literal is itself. Allowed by rule, so a dev server on
/// `localhost:3000` needs no asking. `None` for every other host.
fn loopback_candidates(host: &str, port: u16) -> Option<Vec<SocketAddr>> {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return is_loopback(ip).then(|| vec![SocketAddr::new(ip, port)]);
    }
    let name = host.to_ascii_lowercase();
    let name = name.strip_suffix('.').unwrap_or(&name);
    (name == "localhost" || name.ends_with(".localhost")).then(|| {
        vec![
            SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port),
            SocketAddr::new(IpAddr::V6(Ipv6Addr::LOCALHOST), port),
        ]
    })
}

fn is_loopback(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback())
        }
    }
}

/// `host:port` or `[v6]:port`, as a `CONNECT` names it. The host is a name
/// of letters, digits, `-`, `_` and `.`, or a bracketed IPv6 address, so the
/// host the rules read is the host that is looked up: no `?`, `#`, `@`, `%`
/// or anything else a URL parser would cut the host at.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn split_authority(target: &str) -> Option<(String, u16)> {
    let (host, port) = if let Some(rest) = target.strip_prefix('[') {
        let (inside, after) = rest.split_once(']')?;
        inside.parse::<Ipv6Addr>().ok()?;
        (inside, after.strip_prefix(':')?)
    } else {
        let (host, port) = target.rsplit_once(':')?;
        let name = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.');
        if host.is_empty() || !host.bytes().all(name) {
            return None;
        }
        (host, port)
    };
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((host.to_owned(), port.parse().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn paths() -> Paths {
        workspace_guard_paths(&[])
    }

    fn at(text: &str) -> SocketAddr {
        text.parse().unwrap()
    }

    #[test]
    fn a_connect_target_is_a_plain_host_and_a_port() {
        assert_eq!(
            split_authority("example.com:443"),
            Some(("example.com".to_owned(), 443))
        );
        assert_eq!(
            split_authority("[::1]:8080"),
            Some(("::1".to_owned(), 8080))
        );
        assert_eq!(
            split_authority("2852039166:443"),
            Some(("2852039166".to_owned(), 443))
        );
        for bad in [
            "example.com",
            "example.com:",
            "example.com:+443",
            "example.com:99999",
            ":443",
            "::1:443",
            "[::1]",
            "[::1]443",
            "[nope]:443",
            "[fe80::1%en0]:443",
            "example.com?x:443",
            "example.com#x:443",
            "user@example.com:443",
            "example.com/x:443",
            "exa mple.com:443",
            "ex%61mple.com:443",
        ] {
            assert_eq!(split_authority(bad), None, "{bad}");
        }
    }

    #[test]
    fn loopback_is_known_by_its_spelling_and_never_looked_up() {
        let both = Some(vec![at("127.0.0.1:3000"), at("[::1]:3000")]);
        for name in ["localhost", "LOCALHOST", "localhost.", "app.localhost"] {
            assert_eq!(loopback_candidates(name, 3000), both, "{name}");
        }
        assert_eq!(
            loopback_candidates("127.0.0.1", 3000),
            Some(vec![at("127.0.0.1:3000")])
        );
        assert_eq!(
            loopback_candidates("::ffff:127.0.0.1", 3000),
            Some(vec![at("[::ffff:127.0.0.1]:3000")])
        );
        for other in [
            "localhost..",
            "localhostx",
            "notlocalhost",
            "localhost.example.com",
            "169.254.169.254",
            "::ffff:169.254.169.254",
            "0.0.0.0",
            "::",
            "2130706433",
        ] {
            assert_eq!(loopback_candidates(other, 3000), None, "{other}");
        }
    }

    #[tokio::test]
    async fn every_spelling_of_a_refused_address_is_refused_without_a_lookup() {
        let own = at("127.0.0.1:1");
        for host in [
            // The metadata service, as decimal, hex, octal and short forms.
            "2852039166",
            "0xa9fea9fe",
            "0251.0376.0251.0376",
            "169.254.43518",
            "::ffff:169.254.169.254",
            "::ffff:a9fe:a9fe",
            "fd00:ec2::254",
            // This machine spelled in ways only some clients read as it.
            "0x7f000001",
            "2130706433",
            "0177.0.0.1",
            "0.0.0.0",
            "::",
            "localhost..",
            // Private and link-local, and local names.
            "10.1.2.3",
            "fe80::1",
            "printer.local",
            "metadata.google.internal",
            "metadata.google.internal.",
            "intranet",
        ] {
            let verdict = judged(host, 80, "http", own, &paths()).await;
            assert!(
                matches!(verdict, Err(Denied::Rule(_))),
                "{host}: {verdict:?}"
            );
        }
    }

    #[test]
    fn a_public_name_that_resolves_to_this_machine_is_refused() {
        let refused = judge_resolved(
            "https",
            "rebind.example.com",
            443,
            &[at("93.184.216.34:443"), at("127.0.0.1:443")],
            &paths(),
        );
        let Err(Denied::Rule(why)) = refused else {
            panic!("{refused:?}");
        };
        assert!(why.starts_with("the name resolves to 127.0.0.1: "), "{why}");
        for private in ["169.254.169.254:443", "[::ffff:10.0.0.1]:443", "[::1]:443"] {
            assert!(
                judge_resolved("https", "x.example.com", 443, &[at(private)], &paths()).is_err(),
                "{private}"
            );
        }
        assert_eq!(
            judge_resolved("https", "x.example.com", 443, &[], &paths()),
            Err(Denied::Unresolved("the name does not resolve".to_owned()))
        );
        assert_eq!(
            judge_resolved(
                "https",
                "x.example.com",
                443,
                &[at("93.184.216.34:443"), at("[2606:2800:220:1::1]:443")],
                &paths()
            ),
            Ok(())
        );
    }

    #[tokio::test]
    async fn the_proxy_will_not_tunnel_to_itself() {
        let own = at("127.0.0.1:4555");
        for host in ["127.0.0.1", "localhost", "::1", "::ffff:127.0.0.1"] {
            let verdict = judged(host, 4555, "https", own, &paths()).await;
            assert!(
                matches!(&verdict, Err(Denied::Rule(why)) if why.contains("egress proxy itself")),
                "{host}: {verdict:?}"
            );
        }
        assert!(judged("localhost", 4556, "https", own, &paths())
            .await
            .is_ok());
    }

    #[test]
    fn tokens_are_what_methods_and_header_names_are_made_of() {
        for good in ["GET", "M-SEARCH", "X-Thing_1", "a!#$%&'*+-.^_`|~"] {
            assert!(is_token(good), "{good}");
        }
        for bad in ["", "GE T", "GET\n", "X:Y", "Ä", "(x)"] {
            assert!(!is_token(bad), "{bad}");
        }
    }
}
