use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use capabilities_core::ToolResponse;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tool_macro::tool;

use super::{
    cap_chars, focus_element, get_page, page_text, validate_url, BrowserCapability, BrowserError,
};

// ── Tools ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub(super) struct NavigateArgs {
    /// Absolute http(s) URL to open, e.g. `https://example.com` or
    /// `http://localhost:3000`. Local/private addresses (localhost, loopback,
    /// LAN IPs) are allowed — this capability is for driving local dev servers.
    url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub(super) struct NavigateData {
    /// The page title after load.
    title: String,
    /// The final URL after any redirects.
    url: String,
    /// A capped preview of the page's visible text.
    text_preview: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub(super) struct SnapshotArgs {}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub(super) struct SnapshotData {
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
pub(super) struct ClickArgs {
    /// CSS selector of the element to click, e.g. "button#submit" or "a.more".
    selector: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub(super) struct TypeArgs {
    /// CSS selector of the input/textarea to type into.
    selector: String,
    /// Text to type into the focused element.
    text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub(super) struct ScreenshotArgs {
    /// Optional output path for the PNG. Defaults to a temp file whose path is
    /// returned (feed it to `describe_image`).
    #[serde(default)]
    path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub(super) struct ActionData {
    /// The selector that was acted on.
    selector: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub(super) struct ScreenshotData {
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
    pub(super) async fn browser_navigate(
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
    pub(super) async fn browser_snapshot(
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
    pub(super) async fn browser_click(
        &self,
        args: ClickArgs,
    ) -> Result<ToolResponse<ActionData>, String> {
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
    pub(super) async fn browser_type(
        &self,
        args: TypeArgs,
    ) -> Result<ToolResponse<ActionData>, String> {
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
    pub(super) async fn browser_screenshot(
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
