use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use capabilities_core::{workspace_fs, CapabilityContext, ToolResponse};
use serde::{Deserialize, Serialize};
use tool_macro::{tool, ToolArgs, ToolResult};

use super::navigation::NAVIGATION_SETTLE;
use super::{cap_chars, page_text, validate_url, BrowserCapability, BrowserError};

// ── Tools ─────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
pub(super) struct NavigateArgs {
    #[field(
        description = "Absolute http(s) URL to open, e.g. `https://example.com` or\n\
                       `http://localhost:3000`. Local/private addresses (localhost, loopback,\n\
                       LAN IPs) are allowed — this capability is for driving local dev servers."
    )]
    url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
pub(super) struct NavigateData {
    #[field(description = "The page title after load.")]
    title: String,
    #[field(description = "The final URL after any redirects.")]
    url: String,
    #[field(
        description = "The first 2,000 characters of the page's visible text. `browser_snapshot` returns up to 50,000."
    )]
    text_preview: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
pub(super) struct SnapshotArgs {}

/// The envelope of a page snapshot. A page whose text was capped is
/// `truncated`: the call worked, and the payload is only part of the page.
pub(super) fn snapshot(data: SnapshotData) -> ToolResponse<SnapshotData> {
    let summary = format!("{} chars from {}", data.text.chars().count(), data.url);
    if data.truncated {
        ToolResponse::truncated(summary, data)
    } else {
        ToolResponse::ok(summary, data)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
pub(super) struct SnapshotData {
    #[field(description = "The current page title.")]
    title: String,
    #[field(description = "The current URL.")]
    url: String,
    #[field(description = "The page's visible text, up to 50,000 characters.")]
    text: String,
    #[field(
        description = "`true` when `text` was capped and the page is longer. The envelope's `code` is `truncated` then: say the page was cut off, rather than answering as if `text` were all of it."
    )]
    truncated: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
pub(super) struct ClickArgs {
    #[field(
        description = "CSS selector of the element to click, e.g. \"button#submit\" or \"a.more\"."
    )]
    selector: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
pub(super) struct TypeArgs {
    #[field(description = "CSS selector of the input/textarea to type into.")]
    selector: String,
    #[field(description = "Text to type into the focused element.")]
    text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToolArgs)]
pub(super) struct ScreenshotArgs {
    #[field(
        description = "Optional output path for the PNG, inside the workspace and ending in\n\
                       `.png`. Defaults to a fresh file under the workspace's `.lulu/screenshots/`\n\
                       whose path is returned (feed it to `describe_image`)."
    )]
    #[serde(default)]
    path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
pub(super) struct ActionData {
    #[field(description = "The selector that was acted on.")]
    selector: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToolResult)]
pub(super) struct ScreenshotData {
    #[field(description = "Filesystem path of the saved PNG.")]
    path: String,
    #[field(description = "PNG size in bytes.")]
    bytes: usize,
}

impl BrowserCapability {
    #[tool(
        name = "browser_navigate",
        verb = "Browse",
        target = "{url}",
        guards(address = "url"),
        description = "Open an http(s) URL in the controlled Chrome and return the page title, final URL, and a text preview. Drives a real browser (runs JS, follows redirects), unlike web_fetch. Requires Chrome to be installed.",
        deferred
    )]
    #[tracing::instrument(name = "tool.browser_navigate", skip_all, fields(tool.url = %args.url))]
    pub(super) async fn browser_navigate(
        &self,
        ctx: CapabilityContext,
        args: NavigateArgs,
    ) -> Result<ToolResponse<NavigateData>, String> {
        let session = self.session_page(&ctx);
        session.report_refusals()?;
        validate_url(&args.url)?;
        let page = self.get_page(&ctx, true).await?;
        // The gate judged this address before the tool ran: its own request is
        // not judged again, every document the page asks for after it is.
        session.navigation.expect(&args.url);
        let went = match page.goto(&args.url).await {
            Ok(_) => page.wait_for_navigation().await.map(|_| ()),
            Err(error) => Err(error),
        };
        session.navigation.forget_expected();
        // A refusal is the answer, whatever Chrome said about the request it
        // failed.
        session.report_refusals()?;
        went.map_err(BrowserError::from)?;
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
        verb = "View",
        target = "page",
        description = "Return the current page's title, URL, and visible text. Use after browser_navigate to read what's on screen.",
        read_only,
        deferred
    )]
    #[tracing::instrument(name = "tool.browser_snapshot", skip_all)]
    pub(super) async fn browser_snapshot(
        &self,
        ctx: CapabilityContext,
        args: SnapshotArgs,
    ) -> Result<ToolResponse<SnapshotData>, String> {
        let SnapshotArgs {} = args; // no inputs; consume to satisfy the macro
        self.session_page(&ctx).report_refusals()?;
        let page = self.get_page(&ctx, false).await?;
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
        Ok(snapshot(SnapshotData {
            title,
            url,
            text,
            truncated,
        }))
    }

    #[tool(
        name = "browser_click",
        verb = "Click",
        target = "{selector}",
        description = "Click the first element matching a CSS selector on the current page.",
        deferred
    )]
    #[tracing::instrument(name = "tool.browser_click", skip_all, fields(tool.selector = %args.selector))]
    pub(super) async fn browser_click(
        &self,
        ctx: CapabilityContext,
        args: ClickArgs,
    ) -> Result<ToolResponse<ActionData>, String> {
        let session = self.session_page(&ctx);
        session.report_refusals()?;
        self.focus_element(&ctx, &args.selector).await?;
        // A link that leads somewhere the guard refuses is blocked within
        // milliseconds; the call waits for that, briefly, so it can say so.
        session.navigation.wait_for_refusal(NAVIGATION_SETTLE).await;
        session.report_refusals()?;
        Ok(ToolResponse::ok(
            format!("clicked `{}`", args.selector),
            ActionData {
                selector: args.selector,
            },
        ))
    }

    #[tool(
        name = "browser_type",
        verb = "Type",
        target = "into {selector}",
        guards(text = "text"),
        description = "Focus the element matching a CSS selector and type text into it.",
        deferred
    )]
    #[tracing::instrument(name = "tool.browser_type", skip_all, fields(tool.selector = %args.selector))]
    pub(super) async fn browser_type(
        &self,
        ctx: CapabilityContext,
        args: TypeArgs,
    ) -> Result<ToolResponse<ActionData>, String> {
        self.session_page(&ctx).report_refusals()?;
        let element = self.focus_element(&ctx, &args.selector).await?;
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
        verb = "Capture",
        target = "screenshot[ to {path}]",
        description = "Capture a PNG screenshot of the current page and save it to a file, returning the path (pass it to describe_image to analyze it).",
        deferred
    )]
    #[tracing::instrument(name = "tool.browser_screenshot", skip_all)]
    pub(super) async fn browser_screenshot(
        &self,
        ctx: CapabilityContext,
        args: ScreenshotArgs,
    ) -> Result<ToolResponse<ScreenshotData>, String> {
        use chromiumoxide::page::ScreenshotParams;
        self.session_page(&ctx).report_refusals()?;
        let page = self.get_page(&ctx, false).await?;
        let bytes = page
            .screenshot(ScreenshotParams::builder().build())
            .await
            .map_err(BrowserError::from)?;
        let len = bytes.len();
        let workspace = ctx.workspace_dirs.clone();
        let requested = args.path;
        let path = tokio::task::spawn_blocking(move || {
            save_screenshot(&workspace, requested.as_deref(), &bytes)
        })
        .await
        .map_err(|e| format!("write screenshot: {e}"))??;
        let summary = format!("saved {len}-byte screenshot to {}", path.display());
        Ok(ToolResponse::ok(
            summary,
            ScreenshotData {
                path: path.display().to_string(),
                bytes: len,
            },
        ))
    }
}

/// Where default screenshots land, relative to the primary workspace root.
const SCREENSHOT_DIR: &str = ".lulu/screenshots";

/// Write `png` to the caller's path or a fresh default, returning where it
/// landed. A requested path must end in `.png` and resolve inside a
/// workspace root; the write goes through the no-follow atomic publisher, so
/// a symlink at or above the target is refused rather than followed. The
/// default is a unique name under `.lulu/screenshots/` in the primary root,
/// or — with no workspace at all — an owner-only temp file. Either way the
/// file is left readable by its owner only.
fn save_screenshot(
    workspace: &[PathBuf],
    requested: Option<&str>,
    png: &[u8],
) -> Result<PathBuf, String> {
    let requested = requested.map(str::trim).filter(|s| !s.is_empty());
    if let Some(requested) = requested {
        if !Path::new(requested)
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            return Err(format!("screenshot path `{requested}` must end in .png"));
        }
        if workspace.is_empty() {
            return Err("no workspace root to write the screenshot under".to_string());
        }
        let resolved = workspace_fs::resolve_workspace_candidate(workspace, Path::new(requested))
            .map_err(|e| format!("screenshot path refused: {e}"))?;
        let relative = resolved
            .path
            .strip_prefix(&resolved.root)
            .map_err(|_| "screenshot path has no containing workspace root".to_string())?
            .to_path_buf();
        return write_owner_only(&resolved.root, &relative, png);
    }

    static N: AtomicU64 = AtomicU64::new(0);
    let n = N.fetch_add(1, Ordering::Relaxed);
    let Some(root) = workspace.first() else {
        // No workspace (a detached context): an unpredictable, owner-only
        // (0600) temp file that outlives the handle.
        let file = tempfile::Builder::new()
            .prefix("lulu-browser-")
            .suffix(".png")
            .tempfile()
            .map_err(|e| format!("write screenshot: {e}"))?;
        std::fs::write(file.path(), png).map_err(|e| format!("write screenshot: {e}"))?;
        return file
            .keep()
            .map(|(_, path)| path)
            .map_err(|e| format!("write screenshot: {e}"));
    };
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let relative = Path::new(SCREENSHOT_DIR).join(format!(
        "lulu-browser-{}-{nanos}-{n}.png",
        std::process::id()
    ));
    write_owner_only(root, &relative, png)
}

/// Atomically publish `workspace/relative` through the no-follow writer and
/// restrict it to the owner (the screenshot may show whatever was on the page).
fn write_owner_only(workspace: &Path, relative: &Path, png: &[u8]) -> Result<PathBuf, String> {
    workspace_fs::write_workspace_file_atomic_nofollow(workspace, relative, png, "browser")
        .map_err(|e| format!("write screenshot: {e}"))?;
    let path = workspace.join(relative);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("write screenshot: {e}"))?;
    }
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use capabilities_core::ToolCode;

    #[test]
    fn a_capped_page_snapshot_is_truncated_and_a_whole_one_is_ok() {
        let page = |truncated: bool| SnapshotData {
            title: "t".to_string(),
            url: "https://example.com/".to_string(),
            text: "body".to_string(),
            truncated,
        };
        assert_eq!(snapshot(page(true)).code, ToolCode::Truncated);
        assert_eq!(snapshot(page(false)).code, ToolCode::Ok);
    }

    fn workspace() -> (tempfile::TempDir, Vec<PathBuf>) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        (dir, vec![root])
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn a_default_screenshot_lands_under_the_workspace_lulu_dir_owner_only() {
        let (_dir, roots) = workspace();
        let first = save_screenshot(&roots, None, b"png1").unwrap();
        let second = save_screenshot(&roots, Some("  "), b"png2").unwrap();
        assert!(
            first.starts_with(roots[0].join(SCREENSHOT_DIR)),
            "{first:?}"
        );
        assert_ne!(first, second, "each default screenshot gets its own file");
        assert_eq!(std::fs::read(&first).unwrap(), b"png1");
        #[cfg(unix)]
        assert_eq!(mode(&first), 0o600);
        // The .lulu dir was created with its gitignore, like every other
        // workspace-local artifact.
        assert!(roots[0].join(".lulu/.gitignore").is_file());
    }

    #[test]
    fn a_requested_path_is_confined_to_the_workspace_and_must_be_png() {
        let (_dir, roots) = workspace();
        let inside = save_screenshot(&roots, Some("shots/page.PNG"), b"x").unwrap();
        assert_eq!(inside, roots[0].join("shots/page.PNG"));
        assert_eq!(std::fs::read(&inside).unwrap(), b"x");
        #[cfg(unix)]
        assert_eq!(mode(&inside), 0o600);
        let absolute = roots[0].join("abs.png");
        assert_eq!(
            save_screenshot(&roots, Some(absolute.to_str().unwrap()), b"y").unwrap(),
            absolute
        );

        let (other, _) = workspace();
        let outside = other.path().join("escape.png");
        let error = save_screenshot(&roots, Some(outside.to_str().unwrap()), b"z").unwrap_err();
        assert!(error.contains("refused"), "{error}");
        assert!(!outside.exists());
        let error = save_screenshot(&roots, Some("../up.png"), b"z").unwrap_err();
        assert!(error.contains("refused"), "{error}");
        let error = save_screenshot(&roots, Some("notes.txt"), b"z").unwrap_err();
        assert!(error.contains(".png"), "{error}");
        assert!(!roots[0].join("notes.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_target_or_parent_is_not_followed() {
        let (_dir, roots) = workspace();
        let (other, _) = workspace();
        let victim = other.path().join("victim.png");
        std::fs::write(&victim, b"original").unwrap();
        std::os::unix::fs::symlink(&victim, roots[0].join("link.png")).unwrap();
        std::os::unix::fs::symlink(other.path(), roots[0].join("dir")).unwrap();
        assert!(save_screenshot(&roots, Some("link.png"), b"pwned").is_err());
        assert!(save_screenshot(&roots, Some("dir/new.png"), b"pwned").is_err());
        assert_eq!(std::fs::read(&victim).unwrap(), b"original");
        assert!(!other.path().join("new.png").exists());
    }

    #[test]
    fn without_a_workspace_the_default_is_an_owner_only_temp_png() {
        let path = save_screenshot(&[], None, b"tmp").unwrap();
        assert!(path.extension().is_some_and(|e| e == "png"));
        assert!(path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("lulu-browser-")));
        assert_eq!(std::fs::read(&path).unwrap(), b"tmp");
        #[cfg(unix)]
        assert_eq!(mode(&path), 0o600);
        std::fs::remove_file(&path).unwrap();
        // An explicit path needs a workspace to be confined to.
        assert!(save_screenshot(&[], Some("x.png"), b"tmp").is_err());
    }
}
