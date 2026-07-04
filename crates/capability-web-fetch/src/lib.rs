//! `capability-web-fetch` — fetch a URL and return cleaned-up content
//! for the model.
//!
//! Single tool `web_fetch(url)`. The capability handles:
//!
//! - **SSRF protection**: only `http`/`https`; reject loopback/private
//!   IP literals + known local hostnames; resolve DNS and reject if any
//!   answer is private/loopback, then pin the connection to the validated
//!   IPs (anti-rebinding). Redirects are followed manually so every hop is
//!   re-validated through the same gate.
//! - **Body cap**: hard byte ceiling on the download (Content-Length
//!   pre-check + post-read guard) so a hostile endpoint can't exhaust memory.
//! - **Transport**: [`primp`] with a Chrome-fingerprint impersonation
//!   so Cloudflare-protected pages don't 403 us.
//! - **Content-type dispatch**: HTML -> markdown via `htmd`; JSON ->
//!   fenced code block; `text/markdown` and `text/plain` pass through;
//!   anything else (images, binary) returns a typed error rather than
//!   raw bytes — the model can't do anything with them.
//! - **Size cap**: 50 000 chars (matches pydantic-ai's
//!   `web_fetch_tool` default). Truncation suffix appended when hit.
//! - **Timeout**: 30 seconds.
//!
//! Zero shared code with `capability-web-search-ddg` — independently
//! togglable / swappable via the slot system (`Slot("web-fetch")`).

use std::net::IpAddr;
use std::sync::OnceLock;
use std::time::Duration;

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, CapabilityKind, ToolResponse};
use model::Tool;
use regex::Regex;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tool_macro::tool;

/// Typed payload for the `web_fetch` tool. The `content` is the inherent
/// payload (markdown/JSON/text) and stays free text; the truncation signal —
/// previously a prose suffix appended to the body — is now the typed
/// `truncated` flag plus the cap that fired, so the model reads the cut-off
/// state structurally rather than scanning for an English marker.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct WebFetchData {
    /// The fetched, cleaned content (markdown for HTML, fenced JSON, or text).
    pub content: String,
    /// True when the body hit the size cap and `content` is only the head.
    pub truncated: bool,
    /// The char cap that fired — present only when `truncated`, so the model
    /// knows the source is longer than what it received (zero-trust M1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub truncated_at_chars: Option<usize>,
    /// The final URL after redirects, and the content-type we dispatched on —
    /// echoed so the model knows what it actually got.
    pub final_url: String,
    pub content_type: String,
}

/// A successful fetch's results, threaded out of [`fetch`] so the tool handler
/// can build the typed [`WebFetchData`] envelope rather than a bare string.
struct FetchOk {
    content: String,
    truncated: bool,
    final_url: String,
    content_type: String,
}

const DEFAULT_MAX_CHARS: usize = 50_000;
const DEFAULT_TIMEOUT_SECS: u64 = 30;
const CONNECT_TIMEOUT_SECS: u64 = 10;
/// DNS resolution has no bound of its own otherwise — `lookup_host` runs once
/// per redirect hop (up to `MAX_REDIRECTS`), so an unbounded resolver lookup
/// can chew through the overall `DEFAULT_TIMEOUT_SECS` budget on its own.
const DNS_TIMEOUT_SECS: u64 = 10;

/// Hard ceiling on bytes we will download from a single fetch. Caps the
/// memory a hostile or runaway endpoint can make us buffer (H8). Generous
/// enough for real articles/docs; binary blobs are rejected by dispatch
/// anyway.
const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// Max redirect hops we follow manually. We disable the client's automatic
/// redirect handling so every hop is re-validated against the SSRF rules
/// (C3); this bounds the chain.
const MAX_REDIRECTS: usize = 5;

// ── Capability ──────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct WebFetchCapability;

#[async_trait]
impl Capability for WebFetchCapability {
    fn name(&self) -> &'static str {
        "web-fetch-direct"
    }

    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Slot("web-fetch")
    }

    fn description(&self) -> &'static str {
        "URL fetch."
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![self.web_fetch_tool()]
    }
}

pub fn register() -> Arc<dyn Capability> {
    Arc::new(WebFetchCapability)
}

// ── Tool ────────────────────────────────────────────────────────────────

/// Arguments for the `web_fetch` tool.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct WebFetchArgs {
    /// Absolute URL to fetch. http or https only.
    url: String,
}

impl WebFetchCapability {
    #[tool(
        name = "web_fetch",
        description = "Fetch a URL and return its content as markdown (HTML), a fenced code block (JSON), or text (plain/markdown source). Use this to read articles, documentation, or any web page the user references. Output is capped at 50000 characters.",
        read_only,
        deferred
    )]
    #[tracing::instrument(name = "tool.web_fetch", skip_all, fields(tool.url = %args.url))]
    async fn web_fetch(&self, args: WebFetchArgs) -> Result<ToolResponse<WebFetchData>, String> {
        // Both arms return the shared envelope: a successful fetch as a typed
        // `WebFetchData`, a failure as `ToolResponse::error`.
        let envelope = match fetch(&args.url).await {
            Ok(ok) => {
                let summary = format!(
                    "{} chars from {}{}",
                    ok.content.chars().count(),
                    ok.final_url,
                    if ok.truncated { " (truncated)" } else { "" }
                );
                let data = WebFetchData {
                    truncated_at_chars: ok.truncated.then_some(DEFAULT_MAX_CHARS),
                    content: ok.content,
                    truncated: ok.truncated,
                    final_url: ok.final_url,
                    content_type: ok.content_type,
                };
                // A truncated body is a successful-but-capped result — use the
                // `Truncated` code so the floor renderer and the model both see
                // the cut-off state.
                if data.truncated {
                    ToolResponse::truncated(summary, data)
                } else {
                    ToolResponse::ok(summary, data)
                }
            }
            Err(e) => ToolResponse::<WebFetchData>::error("web_fetch failed", e.to_string()),
        };
        Ok(envelope)
    }
}

// ── Fetch pipeline ──────────────────────────────────────────────────────

#[derive(Debug, thiserror::Error)]
enum FetchError {
    #[error("invalid url: {0}")]
    InvalidUrl(String),
    #[error("scheme not allowed: only http/https accepted (got `{0}`)")]
    BadScheme(String),
    #[error("blocked: {0}")]
    Blocked(&'static str),
    #[error("http {status}: {body}")]
    Http { status: u16, body: String },
    #[error("transport: {0}")]
    Transport(String),
    #[error("timeout after {0}s")]
    Timeout(u64),
    #[error("unsupported content-type `{0}`; only text/html, text/plain, text/markdown, application/json are returned")]
    UnsupportedContentType(String),
}

async fn fetch(raw_url: &str) -> Result<FetchOk, FetchError> {
    let mut current =
        url::Url::parse(raw_url).map_err(|e| FetchError::InvalidUrl(e.to_string()))?;
    let mut redirects = 0usize;

    loop {
        // Re-run the full SSRF gate on every hop. The literal-host checks
        // catch obvious local names/IPs; resolve_and_validate then resolves
        // DNS and rejects if any answer is a private/loopback address,
        // closing the rebinding gap. We pin the connection to exactly those
        // validated IPs so the socket can't be steered elsewhere between
        // our check and the connect.
        validate_url(&current)?;
        let addrs = resolve_and_validate(&current).await?;
        let host = current
            .host_str()
            .ok_or(FetchError::Blocked("no host"))?
            .to_string();

        let client = primp::Client::builder()
            .impersonate(primp::Impersonate::ChromeV146)
            // Disable automatic redirects so we re-validate each hop.
            .redirect(primp::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(CONNECT_TIMEOUT_SECS))
            .read_timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
            .timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS))
            .resolve_to_addrs(&host, &addrs)
            .build()
            .map_err(|e| FetchError::Transport(e.to_string()))?;

        let send = client.get(current.as_str()).send();
        let resp = match tokio::time::timeout(Duration::from_secs(DEFAULT_TIMEOUT_SECS), send).await
        {
            Ok(Ok(r)) => r,
            Ok(Err(e)) => return Err(FetchError::Transport(e.to_string())),
            Err(_) => return Err(FetchError::Timeout(DEFAULT_TIMEOUT_SECS)),
        };

        let status = resp.status();

        // Manual redirect: re-resolve the Location against the current URL
        // and loop so the next hop goes through the same SSRF gate.
        if status.is_redirection() {
            let location = resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or(FetchError::Blocked("redirect without location"))?;
            let next = current
                .join(location)
                .map_err(|e| FetchError::InvalidUrl(e.to_string()))?;
            redirects += 1;
            if redirects > MAX_REDIRECTS {
                return Err(FetchError::Blocked("too many redirects"));
            }
            current = next;
            continue;
        }

        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_lowercase();

        // Reject before download if the server advertises an oversized body.
        if resp.content_length().is_some_and(|len| len > MAX_BYTES) {
            return Err(FetchError::Blocked("response too large"));
        }

        let body_bytes = resp
            .bytes()
            .await
            .map_err(|e| FetchError::Transport(e.to_string()))?;

        // Guard again post-read: Content-Length can be absent or lie.
        if body_bytes.len() as u64 > MAX_BYTES {
            return Err(FetchError::Blocked("response too large"));
        }

        if !status.is_success() {
            let body_preview = String::from_utf8_lossy(&body_bytes);
            let snip: String = body_preview.chars().take(400).collect();
            return Err(FetchError::Http {
                status: status.as_u16(),
                body: snip,
            });
        }

        let (content, truncated) = dispatch(&content_type, &body_bytes)?;
        return Ok(FetchOk {
            content,
            truncated,
            final_url: current.to_string(),
            content_type,
        });
    }
}

/// Resolve a URL's host to concrete socket addresses and reject the fetch
/// if any resolved address points at a private/loopback target. Returns the
/// validated addresses so the caller can pin the connection to them (so a
/// second, racing DNS answer can't redirect the socket). Works uniformly
/// for domain and IP-literal hosts.
async fn resolve_and_validate(u: &url::Url) -> Result<Vec<std::net::SocketAddr>, FetchError> {
    let host = u.host_str().ok_or(FetchError::Blocked("no host"))?;
    let port = u
        .port_or_known_default()
        .ok_or(FetchError::Blocked("no port"))?;

    let addrs: Vec<std::net::SocketAddr> = match tokio::time::timeout(
        Duration::from_secs(DNS_TIMEOUT_SECS),
        tokio::net::lookup_host((host, port)),
    )
    .await
    {
        Ok(Ok(addrs)) => addrs.collect(),
        Ok(Err(e)) => return Err(FetchError::Transport(format!("dns: {e}"))),
        Err(_) => return Err(FetchError::Timeout(DNS_TIMEOUT_SECS)),
    };

    if addrs.is_empty() {
        return Err(FetchError::Blocked("dns returned no addresses"));
    }
    for addr in &addrs {
        if is_private_or_loopback(&addr.ip()) {
            return Err(FetchError::Blocked("resolves to private/loopback ip"));
        }
    }
    Ok(addrs)
}

/// Dispatch on content-type, format the body, and cap it. Returns the
/// formatted content and a `truncated` flag (true when the cap fired). The flag
/// is what the typed envelope surfaces — the body itself is no longer suffixed
/// with a prose truncation marker.
fn dispatch(content_type: &str, bytes: &[u8]) -> Result<(String, bool), FetchError> {
    let raw_text = match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => {
            return Err(FetchError::UnsupportedContentType(format!(
                "{content_type} (non-utf8 body)"
            )))
        }
    };

    let formatted = if content_type.contains("html") {
        html_to_markdown(&raw_text)
    } else if content_type.contains("json") {
        format!("```json\n{}\n```", raw_text.trim())
    } else if content_type.contains("markdown") || content_type.starts_with("text/") {
        raw_text
    } else {
        return Err(FetchError::UnsupportedContentType(content_type.to_string()));
    };

    Ok(cap_and_clean(&formatted))
}

fn html_to_markdown(html: &str) -> String {
    // htmd handles the HTML-to-markdown conversion; we layer a pre-pass
    // to drop <script>/<style> blocks because their contents are model noise.
    let cleaned = strip_blocks(html);
    htmd::convert(&cleaned).unwrap_or(cleaned)
}

/// Drop `<script>`/`<style>` blocks before markdown conversion. Both regexes
/// are compiled once per process (`OnceLock`) rather than rebuilt on every
/// fetch — greedy `(?is)<tag …>…</tag>` matches across newlines. Conservative:
/// won't handle nested same-tag, but those don't exist in real HTML for
/// script/style.
fn strip_blocks(html: &str) -> String {
    static SCRIPT: OnceLock<Regex> = OnceLock::new();
    static STYLE: OnceLock<Regex> = OnceLock::new();
    #[allow(clippy::unwrap_used, reason = "regex is a constant literal")]
    let script = SCRIPT.get_or_init(|| Regex::new(r"(?is)<script[^>]*>.*?</script>").unwrap());
    #[allow(clippy::unwrap_used, reason = "regex is a constant literal")]
    let style = STYLE.get_or_init(|| Regex::new(r"(?is)<style[^>]*>.*?</style>").unwrap());
    let out = script.replace_all(html, "");
    style.replace_all(&out, "").into_owned()
}

/// Collapse excess newlines and cap the content at [`DEFAULT_MAX_CHARS`].
/// Returns `(content, truncated)` — truncation is now reported via the typed
/// flag in the envelope, so the body carries no prose suffix.
fn cap_and_clean(text: &str) -> (String, bool) {
    // Collapse runs of 3+ newlines down to 2 (markdown paragraph break).
    static WS: OnceLock<Regex> = OnceLock::new();
    let re = WS.get_or_init(|| {
        #[allow(clippy::unwrap_used, reason = "regex is a constant literal")]
        Regex::new(r"\n{3,}").unwrap()
    });
    let collapsed = re.replace_all(text, "\n\n").into_owned();

    if collapsed.chars().count() <= DEFAULT_MAX_CHARS {
        return (collapsed, false);
    }
    let head: String = collapsed.chars().take(DEFAULT_MAX_CHARS).collect();
    (head, true)
}

// ── SSRF: URL validation ────────────────────────────────────────────────

fn validate_url(u: &url::Url) -> Result<(), FetchError> {
    let scheme = u.scheme();
    if scheme != "http" && scheme != "https" {
        return Err(FetchError::BadScheme(scheme.to_string()));
    }

    match u.host() {
        None => Err(FetchError::Blocked("no host")),
        Some(url::Host::Domain(d)) => {
            // Block obvious local hostnames. No DNS resolution — DNS
            // hijacking that routes a public name to a private IP is
            // possible but defending against it costs more than it's
            // worth here.
            let h = d.to_ascii_lowercase();
            // `h` is already lowercased; these are hostname suffixes, not file extensions.
            #[allow(clippy::case_sensitive_file_extension_comparisons)]
            if h == "localhost"
                || h.ends_with(".local")
                || h.ends_with(".internal")
                || h.ends_with(".localhost")
            {
                Err(FetchError::Blocked("local hostname"))
            } else {
                Ok(())
            }
        }
        Some(url::Host::Ipv4(v4)) => {
            if is_private_or_loopback(&IpAddr::V4(v4)) {
                Err(FetchError::Blocked("private/loopback ip"))
            } else {
                Ok(())
            }
        }
        Some(url::Host::Ipv6(v6)) => {
            if is_private_or_loopback(&IpAddr::V6(v6)) {
                Err(FetchError::Blocked("private/loopback ip"))
            } else {
                Ok(())
            }
        }
    }
}

fn is_private_or_loopback(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                // CGNAT 100.64.0.0/10
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64)
        }
        IpAddr::V6(v6) => {
            // An IPv4-mapped (`::ffff:a.b.c.d`) or IPv4-compatible
            // (`::a.b.c.d`) v6 address embeds a v4 address. Without
            // decoding it, `::ffff:169.254.169.254` / `::ffff:10.0.0.1`
            // sail past the v6-only ranges below and reach the metadata
            // endpoint or an internal host (SSRF). Re-check the embedded v4
            // against the v4 rules. (`to_ipv4()` also maps `::1`→`0.0.0.1`,
            // which the v4 rules don't flag — harmless, since `is_loopback`
            // below still catches `::1`.)
            v6.to_ipv4_mapped()
                .or_else(|| v6.to_ipv4())
                .is_some_and(|v4| is_private_or_loopback(&IpAddr::V4(v4)))
                || v6.is_loopback()
                || v6.is_unspecified()
                // unique-local fc00::/7
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                // link-local fe80::/10
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

// ── Tests ───────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_metadata_is_complete() {
        use capabilities_core::Capability;
        capabilities_core::check_tool_metadata(&WebFetchCapability.tools()).unwrap();
    }

    #[test]
    fn rejects_file_scheme() {
        let u = url::Url::parse("file:///etc/passwd").unwrap();
        assert!(matches!(validate_url(&u), Err(FetchError::BadScheme(_))));
    }

    #[test]
    fn rejects_gopher_scheme() {
        let u = url::Url::parse("gopher://example.com/").unwrap();
        assert!(matches!(validate_url(&u), Err(FetchError::BadScheme(_))));
    }

    #[test]
    fn rejects_localhost() {
        let u = url::Url::parse("http://localhost/x").unwrap();
        assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
    }

    #[test]
    fn rejects_127_loopback() {
        let u = url::Url::parse("http://127.0.0.1/").unwrap();
        assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
    }

    #[test]
    fn rejects_rfc1918_10() {
        let u = url::Url::parse("http://10.0.0.5/").unwrap();
        assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
    }

    #[test]
    fn rejects_rfc1918_192_168() {
        let u = url::Url::parse("http://192.168.1.1/").unwrap();
        assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
    }

    #[test]
    fn rejects_link_local() {
        let u = url::Url::parse("http://169.254.169.254/").unwrap();
        assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
    }

    #[test]
    fn rejects_ipv6_loopback() {
        let u = url::Url::parse("http://[::1]/").unwrap();
        assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
    }

    #[test]
    fn rejects_ipv4_mapped_link_local() {
        // H3: `::ffff:169.254.169.254` is the cloud-metadata SSRF wrapped
        // as an IPv4-mapped IPv6 literal — must be blocked, not just the
        // bare v4 form.
        let u = url::Url::parse("http://[::ffff:169.254.169.254]/").unwrap();
        assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
    }

    #[test]
    fn rejects_ipv4_mapped_rfc1918() {
        let u = url::Url::parse("http://[::ffff:10.0.0.1]/").unwrap();
        assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
    }

    #[test]
    fn accepts_ipv4_mapped_public() {
        // A mapped *public* v4 stays allowed — the fix re-checks the
        // embedded v4, it doesn't blanket-block every mapped address.
        let u = url::Url::parse("http://[::ffff:8.8.8.8]/").unwrap();
        assert!(validate_url(&u).is_ok());
    }

    #[test]
    fn rejects_dot_local_hostname() {
        let u = url::Url::parse("http://printer.local/x").unwrap();
        assert!(matches!(validate_url(&u), Err(FetchError::Blocked(_))));
    }

    #[test]
    fn accepts_public_https() {
        let u = url::Url::parse("https://example.com/x").unwrap();
        assert!(validate_url(&u).is_ok());
    }

    #[test]
    fn accepts_public_ip() {
        let u = url::Url::parse("https://8.8.8.8/").unwrap();
        assert!(validate_url(&u).is_ok());
    }

    #[test]
    fn cap_truncates_long_text_and_flags_typed_truncated() {
        // Zero-trust (M1): an over-cap body is capped to the head AND the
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
        let env = ToolResponse::truncated("capped", data);
        let json = env.to_json();
        let back: ToolResponse<WebFetchData> = serde_json::from_str(&json).unwrap();
        let d = back.data.expect("truncated envelope carries data");
        assert!(d.truncated);
        assert_eq!(d.truncated_at_chars, Some(DEFAULT_MAX_CHARS));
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
}
