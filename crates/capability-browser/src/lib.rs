//! `capability-browser` — drive an already-installed Chrome/Chromium via the
//! Chrome `DevTools` Protocol (chromiumoxide, pure Rust).
//!
//! **BYO Chrome.** We never download or embed a browser: the `fetcher` feature
//! is off, so chromiumoxide launches the user's existing Chrome (auto-detected,
//! or `$LULU_CHROME` / `$CHROME`). If none is found, the tools return a clear
//! "install Chrome" error rather than fetching one.
//!
//! Tools (`browser_navigate`/`snapshot`/`click`/`type`/`screenshot`) are all
//! marked `deferred` — they're a niche family loaded on demand via `search_tools`
//! (see `capability-tool-search`), not paid for every turn. The mutating ones go
//! through the permission gate (not `read_only`); `snapshot` is read-only.
//!
//! A single headless Chrome is launched lazily on first use into a process-
//! global cell, with its CDP `Handler` driven by a spawned task (the same shape
//! as `capability-web-search-ddg`'s global worker). It uses an ephemeral profile
//! (chromiumoxide's default temp `user-data-dir`), so it never touches the
//! user's real cookies/sessions.

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, OnceLock, RwLock};

use async_trait::async_trait;
use capabilities_core::{Capability, CapabilityContext, ToolResponse};
use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::error::CdpError;
use chromiumoxide::page::Page;
use futures::StreamExt;
use model::Tool;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tool_macro::tool;

// ── Errors ───────────────────────────────────────────────────────────────

/// Structured browser-tool error. Internal call sites used to flatten every
/// chromiumoxide [`CdpError`] straight to a `String` — losing the
/// distinction between "Chrome is gone" (closed/crashed), "it just took
/// too long" (timeout), and "the page's own JS threw" (a script bug, not a
/// driver problem) before that information ever reached the caller. Each
/// `#[tool]` method still ultimately returns `Result<_, String>` (the
/// `model::Tool::typed` framework requires exactly that), so this is
/// converted to a message only at that final boundary — see
/// `impl From<BrowserError> for String` below.
#[derive(Debug, thiserror::Error)]
enum BrowserError {
    #[error(
        "could not launch Chrome ({0}). Install Google Chrome or Chromium, or set $LULU_CHROME \
         to its path. lulu never downloads a browser."
    )]
    Launch(String),
    #[error("browser failed to launch")]
    LaunchFailed,
    #[error("no page is open — call browser_navigate first")]
    NoPage,
    #[error("no element for selector `{selector}`: {detail}")]
    NoElement { selector: String, detail: String },
    #[error("chrome timed out: {0}")]
    Timeout(String),
    #[error("chrome connection closed or the process crashed: {0}")]
    Closed(String),
    #[error("the page's javascript threw: {0}")]
    JsException(String),
    #[error("not found: {0}")]
    NotFound(String),
    #[error("chrome devtools protocol error: {0}")]
    Cdp(String),
}

impl From<CdpError> for BrowserError {
    fn from(e: CdpError) -> Self {
        match &e {
            CdpError::Timeout | CdpError::LaunchTimeout(_) => BrowserError::Timeout(e.to_string()),
            CdpError::Ws(_) | CdpError::ChannelSendError(_) | CdpError::NoResponse => {
                BrowserError::Closed(e.to_string())
            }
            CdpError::JavascriptException(_) => BrowserError::JsException(e.to_string()),
            CdpError::NotFound | CdpError::FrameNotFound(_) => {
                BrowserError::NotFound(e.to_string())
            }
            _ => BrowserError::Cdp(e.to_string()),
        }
    }
}

/// The single conversion point where a structured error finally collapses to
/// the plain message the `#[tool]` framework requires.
impl From<BrowserError> for String {
    fn from(e: BrowserError) -> String {
        e.to_string()
    }
}

// ── Process-global browser session ────────────────────────────────────────

/// The Chrome we drive, launched lazily and RESETTABLE so `/browser`
/// stop/restart can tear it down. `None` until first launch; cleared on stop.
/// A failed launch leaves it `None`, so it retries next time.
static BROWSER: OnceLock<Mutex<Option<Browser>>> = OnceLock::new();

fn browser_cell() -> &'static Mutex<Option<Browser>> {
    BROWSER.get_or_init(|| Mutex::new(None))
}

/// Cheap sync mirror of "a Chrome is running" for the `/browser` status row
/// (the handle itself sits behind an async mutex).
static RUNNING: AtomicBool = AtomicBool::new(false);

/// Bumped on every browser launch AND on `stop()`. The handler-watcher task
/// spawned per launch captures the generation in effect when it starts; if
/// its CDP event stream ends, it only clears the global cell/page-slot when
/// that generation is STILL current. Without this, a stale watcher whose
/// cleanup runs late (e.g. a `/browser restart` racing the old handler's
/// exit) could clear a NEWER browser/page that already replaced it, orphaning
/// the new session instead of just tidying up after its own dead one.
static GENERATION: AtomicU64 = AtomicU64::new(0);

/// The current page/tab, shared across tool calls.
fn page_slot() -> &'static Mutex<Option<Page>> {
    // `OnceCell::const_new` + sync init: the inner Mutex is cheap and infallible.
    static INIT: OnceLock<Mutex<Option<Page>>> = OnceLock::new();
    INIT.get_or_init(|| Mutex::new(None))
}

// ── Live settings (process-global; shown + set via /browser, persisted) ────

/// User-tunable browser settings. Read at launch by [`browser_config`]; changed
/// live via `/browser` and persisted to `capabilities.browser.configurations`.
#[derive(Clone)]
struct Settings {
    /// Run Chrome headless (no visible window). Default true.
    headless: bool,
    /// Window size `(width, height)` when headed. `None` = Chrome's default.
    window: Option<(u32, u32)>,
    /// Pinned Chrome executable. `None` = `$LULU_CHROME`/`$CHROME`, then auto-detect.
    chrome: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            headless: true,
            window: None,
            chrome: None,
        }
    }
}

fn settings() -> &'static RwLock<Settings> {
    static S: OnceLock<RwLock<Settings>> = OnceLock::new();
    S.get_or_init(|| RwLock::new(Settings::default()))
}

fn settings_snapshot() -> Settings {
    settings()
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Seed the live settings from config at boot — mirrors how `thinking`/
/// `permission` seed their process-global state. Called from `main.rs`.
pub fn configure_from(cfg: &config::Config) {
    let headless = cfg.capability_config_str("browser", "headless", "true") != "false";
    let window = parse_window(&cfg.capability_config_str("browser", "window", ""));
    let chrome = {
        let c = cfg.capability_config_str("browser", "chrome", "");
        (!c.trim().is_empty()).then(|| c.trim().to_string())
    };
    let mut s = settings()
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    s.headless = headless;
    s.window = window;
    s.chrome = chrome;
}

/// `$LULU_CHROME` / `$CHROME`, if set. The auto-detect fallback (system Chrome)
/// is chromiumoxide's; we NEVER download one.
fn chrome_env() -> Option<String> {
    std::env::var("LULU_CHROME")
        .ok()
        .or_else(|| std::env::var("CHROME").ok())
        .filter(|s| !s.trim().is_empty())
}

fn browser_config() -> Result<BrowserConfig, String> {
    let s = settings_snapshot();
    let mut b = BrowserConfig::builder();
    if let Some(path) = s.chrome.or_else(chrome_env) {
        b = b.chrome_executable(path);
    }
    if !s.headless {
        b = b.with_head();
    }
    if let Some((w, h)) = s.window {
        b = b.window_size(w, h);
    }
    b.build()
}

/// Parse a `"<W>x<H>"` window spec; empty / `default` / malformed → `None`.
fn parse_window(spec: &str) -> Option<(u32, u32)> {
    let spec = spec.trim().to_lowercase();
    let (w, h) = spec.split_once('x')?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

fn launch_err<E: std::fmt::Display>(e: E) -> BrowserError {
    BrowserError::Launch(e.to_string())
}

/// The current page, creating a blank one when `create` is set (navigate) and
/// erroring when it isn't (the model must navigate before reading/clicking).
/// Launches Chrome lazily on first use and spawns its CDP handler task.
async fn get_page(create: bool) -> Result<Page, BrowserError> {
    // Fast path: an open page already exists.
    if let Some(p) = page_slot().lock().await.as_ref() {
        return Ok(p.clone());
    }
    if !create {
        return Err(BrowserError::NoPage);
    }
    // Ensure Chrome is up (launch + spawn handler), then open a page — all under
    // the browser lock, which is released before we touch the page slot.
    let page = {
        let mut guard = browser_cell().lock().await;
        if guard.is_none() {
            let (browser, mut handler) = Browser::launch(browser_config().map_err(launch_err)?)
                .await
                .map_err(launch_err)?;
            let my_gen = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
            tokio::spawn(async move {
                while let Some(ev) = handler.next().await {
                    if ev.is_err() {
                        break;
                    }
                }
                // The handler's event stream ended — a page crash, a closed
                // connection, or a normal `stop()`. Clear every cached handle
                // so the next browser tool call detects a dead session and
                // relaunches, instead of hanging or failing against it
                // forever. Generation-gated: only clear if no newer browser
                // has replaced this one since (see the `GENERATION` doc).
                if GENERATION.load(Ordering::SeqCst) == my_gen {
                    *browser_cell().lock().await = None;
                    *page_slot().lock().await = None;
                    RUNNING.store(false, Ordering::Relaxed);
                }
            });
            RUNNING.store(true, Ordering::Relaxed);
            *guard = Some(browser);
        }
        match guard.as_ref() {
            Some(browser) => match browser.new_page("about:blank").await {
                Ok(page) => page,
                Err(e) => {
                    // Chrome crashed/closed between launch and this call:
                    // clear the cell so the NEXT call relaunches instead of
                    // retrying against the same broken handle forever.
                    *guard = None;
                    return Err(e.into());
                }
            },
            None => return Err(BrowserError::LaunchFailed),
        }
    };
    *page_slot().lock().await = Some(page.clone());
    Ok(page)
}

/// Close the running Chrome (if any) and clear the current page. The next
/// browser tool call — or [`restart`] — launches a fresh one with the current
/// settings. Driven by the `/browser` panel's Stop action.
pub async fn stop() {
    // Bumped BEFORE closing: if the about-to-die browser's handler-watcher
    // task is still running, its eventual cleanup (gated on this generation)
    // will see a mismatch and skip clearing — this explicit stop already
    // handles it, and skips it so a concurrent relaunch (started after we
    // release the lock below, before `close()` finishes) can't be clobbered.
    GENERATION.fetch_add(1, Ordering::SeqCst);
    if let Some(mut browser) = browser_cell().lock().await.take() {
        let _ = browser.close().await;
        let _ = browser.wait().await;
    }
    RUNNING.store(false, Ordering::Relaxed);
    *page_slot().lock().await = None;
}

/// Stop the current Chrome and relaunch it with the current settings (applying a
/// changed headless / window / chrome path immediately, and surfacing a headed
/// window). Driven by the `/browser` panel's Restart action; doubles as Start
/// when nothing is running. Returns a launch error if Chrome can't start.
pub async fn restart() -> Result<(), String> {
    stop().await;
    get_page(true).await.map(|_| ()).map_err(String::from)
}

/// Look up the first element matching `selector` on the current page and click
/// it to focus — the shared preamble of `browser_click` and `browser_type`.
/// Requires an already-open page (`get_page(false)`); a missing element yields a
/// selector-tagged error. Returns the focused element so the caller can act
/// further on it (e.g. type into it).
async fn focus_element(selector: &str) -> Result<chromiumoxide::element::Element, BrowserError> {
    let page = get_page(false).await?;
    let element = page
        .find_element(selector)
        .await
        .map_err(|e| BrowserError::NoElement {
            selector: selector.to_string(),
            detail: e.to_string(),
        })?;
    element.click().await?;
    Ok(element)
}

/// The visible text of a page (`document.body.innerText`), for the model to read.
async fn page_text(page: &Page) -> Result<String, BrowserError> {
    let result = page
        .evaluate("document.body ? document.body.innerText : ''")
        .await?;
    Ok(result.into_value::<String>().unwrap_or_default())
}

fn cap_chars(s: &str, max: usize) -> (String, bool) {
    if s.chars().count() <= max {
        (s.to_string(), false)
    } else {
        (s.chars().take(max).collect(), true)
    }
}

// ── Capability ────────────────────────────────────────────────────────────

#[derive(Clone)]
pub struct BrowserCapability;

#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(BrowserCapability)
}

#[async_trait]
impl Capability for BrowserCapability {
    fn name(&self) -> &'static str {
        "browser"
    }

    fn description(&self) -> &'static str {
        "Browser automation."
    }

    fn configure(&self, cfg: &config::Config) {
        configure_from(cfg);
    }

    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        vec![
            self.browser_navigate_tool(),
            self.browser_snapshot_tool(),
            self.browser_click_tool(),
            self.browser_type_tool(),
            self.browser_screenshot_tool(),
        ]
    }

    fn default_config(&self) -> serde_json::Map<String, serde_json::Value> {
        // Only `headless` has a universal default; `window`/`chrome` are written
        // only once set, so they stay absent until the user picks a value.
        let mut m = serde_json::Map::new();
        m.insert("headless".into(), serde_json::Value::String("true".into()));
        m
    }
}

// ── Browser run-state (for the `/browser` panel) ───────────────────────────

/// True when a Chrome process is currently running. Read by the CLI's `/browser`
/// panel to show launch status and pick the Start vs Restart label.
#[must_use]
pub fn is_running() -> bool {
    RUNNING.load(Ordering::Relaxed)
}

// ── Tools ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct NavigateArgs {
    /// Absolute http(s) URL to open, e.g. `https://example.com`. Local/private
    /// addresses are blocked.
    url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct NavigateData {
    /// The page title after load.
    title: String,
    /// The final URL after any redirects.
    url: String,
    /// A capped preview of the page's visible text.
    text_preview: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct SnapshotArgs {}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct SnapshotData {
    /// The current page title.
    title: String,
    /// The current URL.
    url: String,
    /// The page's visible text (capped).
    text: String,
    /// True when `text` was capped and the page is longer.
    truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct ClickArgs {
    /// CSS selector of the element to click, e.g. "button#submit" or "a.more".
    selector: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct TypeArgs {
    /// CSS selector of the input/textarea to type into.
    selector: String,
    /// Text to type into the focused element.
    text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct ScreenshotArgs {
    /// Optional output path for the PNG. Defaults to a temp file whose path is
    /// returned (feed it to `describe_image`).
    #[serde(default)]
    path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct ActionData {
    /// The selector that was acted on.
    selector: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
struct ScreenshotData {
    /// Filesystem path of the saved PNG.
    path: String,
    /// PNG size in bytes.
    bytes: usize,
}

impl BrowserCapability {
    #[tool(
        name = "browser_navigate",
        description = "Open an http(s) URL in the controlled Chrome and return the page title, final URL, and a text preview. Drives a real browser (runs JS, follows redirects), unlike web_fetch. Requires Chrome to be installed.",
        deferred
    )]
    #[tracing::instrument(name = "tool.browser_navigate", skip_all, fields(tool.url = %args.url))]
    async fn browser_navigate(
        &self,
        args: NavigateArgs,
    ) -> Result<ToolResponse<NavigateData>, String> {
        validate_url(&args.url)?;
        let page = get_page(true).await?;
        page.goto(&args.url).await.map_err(BrowserError::from)?;
        page.wait_for_navigation()
            .await
            .map_err(BrowserError::from)?;
        let title = page
            .get_title()
            .await
            .map_err(BrowserError::from)?
            .unwrap_or_default();
        let url = page
            .url()
            .await
            .map_err(BrowserError::from)?
            .unwrap_or_else(|| args.url.clone());
        let (text_preview, _) = cap_chars(&page_text(&page).await.unwrap_or_default(), 2_000);
        let summary = format!("opened {url}");
        Ok(ToolResponse::ok(
            summary,
            NavigateData {
                title,
                url,
                text_preview,
            },
        ))
    }

    #[tool(
        name = "browser_snapshot",
        description = "Return the current page's title, URL, and visible text. Use after browser_navigate to read what's on screen.",
        read_only,
        deferred
    )]
    #[tracing::instrument(name = "tool.browser_snapshot", skip_all)]
    async fn browser_snapshot(
        &self,
        args: SnapshotArgs,
    ) -> Result<ToolResponse<SnapshotData>, String> {
        let SnapshotArgs {} = args; // no inputs; consume to satisfy the macro
        let page = get_page(false).await?;
        let title = page
            .get_title()
            .await
            .map_err(BrowserError::from)?
            .unwrap_or_default();
        let url = page
            .url()
            .await
            .map_err(BrowserError::from)?
            .unwrap_or_default();
        let (text, truncated) = cap_chars(&page_text(&page).await?, 50_000);
        let summary = format!("{} chars from {url}", text.chars().count());
        let data = SnapshotData {
            title,
            url,
            text,
            truncated,
        };
        if truncated {
            Ok(ToolResponse::truncated(summary, data))
        } else {
            Ok(ToolResponse::ok(summary, data))
        }
    }

    #[tool(
        name = "browser_click",
        description = "Click the first element matching a CSS selector on the current page.",
        deferred
    )]
    #[tracing::instrument(name = "tool.browser_click", skip_all, fields(tool.selector = %args.selector))]
    async fn browser_click(&self, args: ClickArgs) -> Result<ToolResponse<ActionData>, String> {
        focus_element(&args.selector).await?;
        Ok(ToolResponse::ok(
            format!("clicked `{}`", args.selector),
            ActionData {
                selector: args.selector,
            },
        ))
    }

    #[tool(
        name = "browser_type",
        description = "Focus the element matching a CSS selector and type text into it.",
        deferred
    )]
    #[tracing::instrument(name = "tool.browser_type", skip_all, fields(tool.selector = %args.selector))]
    async fn browser_type(&self, args: TypeArgs) -> Result<ToolResponse<ActionData>, String> {
        let element = focus_element(&args.selector).await?;
        element
            .type_str(&args.text)
            .await
            .map_err(BrowserError::from)?;
        Ok(ToolResponse::ok(
            format!("typed into `{}`", args.selector),
            ActionData {
                selector: args.selector,
            },
        ))
    }

    #[tool(
        name = "browser_screenshot",
        description = "Capture a PNG screenshot of the current page and save it to a file, returning the path (pass it to describe_image to analyze it).",
        deferred
    )]
    #[tracing::instrument(name = "tool.browser_screenshot", skip_all)]
    async fn browser_screenshot(
        &self,
        args: ScreenshotArgs,
    ) -> Result<ToolResponse<ScreenshotData>, String> {
        use chromiumoxide::page::ScreenshotParams;
        let page = get_page(false).await?;
        let bytes = page
            .screenshot(ScreenshotParams::builder().build())
            .await
            .map_err(BrowserError::from)?;
        let path = screenshot_path(args.path);
        std::fs::write(&path, &bytes).map_err(|e| format!("write screenshot: {e}"))?;
        let summary = format!(
            "saved {}-byte screenshot to {}",
            bytes.len(),
            path.display()
        );
        Ok(ToolResponse::ok(
            summary,
            ScreenshotData {
                path: path.display().to_string(),
                bytes: bytes.len(),
            },
        ))
    }
}

/// Resolve the screenshot output path: the caller's choice, or a fresh temp file.
fn screenshot_path(requested: Option<String>) -> PathBuf {
    if let Some(p) = requested.filter(|s| !s.trim().is_empty()) {
        return PathBuf::from(p);
    }
    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    std::env::temp_dir().join(format!("lulu-browser-{n}.png"))
}

// ── SSRF guard (literal-host, mirrors capability-web-fetch) ────────────────

/// Reject non-http(s) schemes and obvious local/private targets before handing
/// a URL to the browser. Best-effort literal check (the browser does its own
/// DNS), consistent with `capability-web-fetch`'s gate.
fn validate_url(raw: &str) -> Result<(), String> {
    let u = url::Url::parse(raw).map_err(|e| format!("invalid url: {e}"))?;
    match u.scheme() {
        "http" | "https" => {}
        other => return Err(format!("scheme `{other}` not allowed (http/https only)")),
    }
    match u.host() {
        None => Err("url has no host".to_string()),
        Some(url::Host::Domain(d)) => {
            let h = d.to_ascii_lowercase();
            #[allow(clippy::case_sensitive_file_extension_comparisons)]
            if h == "localhost"
                || h.ends_with(".local")
                || h.ends_with(".internal")
                || h.ends_with(".localhost")
            {
                Err("blocked: local hostname".to_string())
            } else {
                Ok(())
            }
        }
        Some(url::Host::Ipv4(v4)) => {
            if is_private_or_loopback_v4(v4) {
                Err("blocked: private/loopback ip".to_string())
            } else {
                Ok(())
            }
        }
        Some(url::Host::Ipv6(v6)) => {
            if v6.is_loopback() || v6.is_unspecified() {
                Err("blocked: loopback ip".to_string())
            } else {
                Ok(())
            }
        }
    }
}

fn is_private_or_loopback_v4(v4: Ipv4Addr) -> bool {
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64)
}

// ── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_metadata_is_complete() {
        capabilities_core::check_tool_metadata(&BrowserCapability.tools()).unwrap();
    }

    #[test]
    fn five_deferred_tools_registered() {
        let tools = BrowserCapability.tools();
        assert_eq!(tools.len(), 5);
        assert!(
            tools.iter().all(|t| t.def.deferred),
            "all browser tools are deferred"
        );
        assert!(tools
            .iter()
            .any(|t| t.def.name == "browser_snapshot" && t.read_only));
        assert!(tools
            .iter()
            .any(|t| t.def.name == "browser_navigate" && !t.read_only));
    }

    #[test]
    fn ssrf_blocks_local_and_bad_schemes() {
        assert!(validate_url("https://example.com").is_ok());
        assert!(validate_url("http://localhost/x").is_err());
        assert!(validate_url("http://127.0.0.1/").is_err());
        assert!(validate_url("http://10.0.0.1/").is_err());
        assert!(validate_url("http://169.254.169.254/").is_err());
        assert!(validate_url("file:///etc/passwd").is_err());
        assert!(validate_url("ftp://example.com").is_err());
    }

    #[test]
    fn parse_window_accepts_wxh_and_rejects_junk() {
        assert_eq!(parse_window("1280x800"), Some((1280, 800)));
        assert_eq!(parse_window(" 1024 X 768 "), Some((1024, 768)));
        assert_eq!(parse_window("default"), None);
        assert_eq!(parse_window("1280"), None);
        assert_eq!(parse_window("axb"), None);
    }

    /// Live smoke test: launches the user's real Chrome, renders an in-memory
    /// `data:` page (no network), and reads its text back through the same code
    /// path the tools use. Ignored by default (needs Chrome + isn't CI-safe); run
    /// with `cargo test -p capability-browser -- --ignored --nocapture`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "launches real Chrome; run manually with --ignored"]
    async fn smoke_launch_navigate_read() {
        let page = get_page(true).await.expect("launch + page");
        page.goto("data:text/html,<h1>hello lulu</h1>")
            .await
            .expect("goto data url");
        page.wait_for_navigation().await.ok();
        let text = page_text(&page).await.expect("read innerText");
        assert!(
            text.contains("hello lulu"),
            "unexpected page text: {text:?}"
        );
    }
}
