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
//! **Every navigation is judged, not only the first.** The permission gate
//! judges the address `browser_navigate` is asked to open. The page's own
//! navigations (HTTP redirects, a script's `location`, a meta refresh, a
//! click's link, a same-site frame) are requests for a document, paused through the
//! `DevTools` `Fetch` domain and judged by the URL guard before they are sent:
//! the `navigation` module. A finding blocks the request and the tool result
//! says which address and why. Subresources are not judged.
//!
//! Each capability instance owns one lazily launched Chrome and its CDP
//! `Handler` task. It uses an ephemeral profile (chromiumoxide's default temp
//! `user-data-dir`), so it never touches the user's real cookies/sessions.
//!
//! **Sessions share the process, not the page.** Several agents (the desktop
//! app runs one per session) may share one instance. The process is the
//! capability's; the page a session browses is that session's, kept in its
//! `SessionState` ([`SessionPage`]). A session's boundary drops its state, and
//! with it the page: [`Capability::reset_session`] then closes the pages
//! released and stops Chrome only when no session holds one any more, so one
//! session starting or resetting never interrupts another's call. The last
//! session to let go also schedules that release itself, so Chrome does not
//! outlive its last user when no boundary follows (an agent stopped where it
//! stands).

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, PoisonError, RwLock};

use async_trait::async_trait;
use capabilities_core::{AsyncCleanupTracker, Capability, CapabilityContext};
use chromiumoxide::browser::{Browser, BrowserConfig};
use chromiumoxide::error::CdpError;
use chromiumoxide::page::Page;
use futures::StreamExt;
use model::Tool;
use tokio::sync::Mutex;

const BROWSER_SHUTDOWN_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(3);
const BROWSER_HANDLER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(2);
const BROWSER_IO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);

mod navigation;
mod tools;

#[cfg(test)]
mod golden_schemas;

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
    #[error("browser capability is shutting down")]
    ShuttingDown,
    #[error("browser operation was superseded by a lifecycle change")]
    LifecycleChanged,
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
    /// The page tried to open an address the URL guard finds something in, and
    /// the request was blocked (`navigation`). Carries each address and why.
    #[error("{0}")]
    Refused(String),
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

// ── Bundle-owned browser session + live settings ──────────────────────────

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
    /// The credential variables Chrome must not inherit beyond
    /// [`config::SECRET_ENV_VARS`]: the ones the providers' `api_key_env` name
    /// (`Config::secret_env_vars`).
    secret_env: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            headless: true,
            window: None,
            chrome: None,
            secret_env: Vec::new(),
        }
    }
}

struct BrowserState {
    lifecycle: Mutex<()>,
    browser: Mutex<Option<Browser>>,
    handler: Mutex<Option<tokio::task::JoinHandle<()>>>,
    /// How many sessions hold Chrome (asked for a page and have not let go):
    /// while any does, Chrome stays.
    sessions: AtomicUsize,
    /// Pages of sessions whose state was dropped, closed by the next
    /// [`Capability::reset_session`] (a drop cannot await).
    released: std::sync::Mutex<Vec<Page>>,
    running: AtomicBool,
    shutdown_requested: AtomicBool,
    /// Monotonic lifecycle token. Odd values admit work; even values are a
    /// closed transition boundary. Keeping generation and admission in one
    /// atomic prevents an older stop/restart from reopening a newer boundary.
    lifecycle_epoch: AtomicU64,
    generation: AtomicU64,
    settings: RwLock<Settings>,
}

impl Default for BrowserState {
    fn default() -> Self {
        Self {
            lifecycle: Mutex::new(()),
            browser: Mutex::new(None),
            handler: Mutex::new(None),
            sessions: AtomicUsize::new(0),
            released: std::sync::Mutex::new(Vec::new()),
            running: AtomicBool::new(false),
            shutdown_requested: AtomicBool::new(true),
            lifecycle_epoch: AtomicU64::new(0),
            generation: AtomicU64::new(0),
            settings: RwLock::new(Settings::default()),
        }
    }
}

/// Where a session keeps its page, in its `SessionState`: the page and the
/// generation of the Chrome it belongs to (a stop, a restart or a crash makes
/// it stale). Dropping it, which is what a session's boundary does, releases the
/// page to the next release and lets go of the process.
struct SessionPage {
    state: Arc<BrowserState>,
    /// Where the release the last session to let go schedules is tracked, so
    /// the agent waits for it before it tears the capability down.
    cleanup: AsyncCleanupTracker,
    /// Whether this session counts in [`BrowserState::sessions`]: it has asked
    /// for a page (a call that only reads, and finds none, holds nothing).
    held: AtomicBool,
    slot: Mutex<Option<(u64, Page)>>,
    /// What this session's page is allowed to reach, shared with the task that
    /// judges each document the page asks for (`navigation`). It outlives a
    /// page: a Chrome restart opens the next page under the same trust.
    navigation: Arc<navigation::NavigationGuard>,
}

impl SessionPage {
    fn new(
        state: Arc<BrowserState>,
        cleanup: AsyncCleanupTracker,
        workspace: Arc<[std::path::PathBuf]>,
    ) -> Self {
        Self {
            state,
            cleanup,
            held: AtomicBool::new(false),
            slot: Mutex::new(None),
            navigation: Arc::new(navigation::NavigationGuard::new(workspace)),
        }
    }

    /// Report what the page's navigations were refused since the last call, once
    /// (`navigation`): an error that names each address and why. No refusal, no
    /// error. Every browser call looks at the start, and a call that may have
    /// started a navigation looks again at its end.
    fn report_refusals(&self) -> Result<(), BrowserError> {
        let refusals = self.navigation.take_refusals();
        match navigation::NavigationGuard::refusal_message(&refusals) {
            Some(message) => Err(BrowserError::Refused(message)),
            None => Ok(()),
        }
    }

    /// The session takes hold of Chrome, once. Done before it waits for the
    /// browser mutex a launch holds, so a release that follows sees it.
    fn hold(&self) {
        if !self.held.swap(true, Ordering::SeqCst) {
            self.state.sessions.fetch_add(1, Ordering::SeqCst);
        }
    }
}

impl Drop for SessionPage {
    fn drop(&mut self) {
        if let Some((_, page)) = self.slot.get_mut().take() {
            self.state
                .released
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(page);
        }
        let last = *self.held.get_mut() && self.state.sessions.fetch_sub(1, Ordering::SeqCst) == 1;
        // The last to let go frees Chrome and the pages released, with no
        // boundary to wait for. A drop cannot await: the release is spawned,
        // tracked (outside a runtime there is nothing to free it on).
        if last && tokio::runtime::Handle::try_current().is_ok() {
            let capability = BrowserCapability {
                state: self.state.clone(),
            };
            self.cleanup
                .spawn(async move { capability.release_sessions().await });
        }
    }
}

#[derive(Clone, Default)]
pub struct BrowserCapability {
    state: Arc<BrowserState>,
}

impl std::fmt::Debug for BrowserCapability {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("BrowserCapability")
            .field("running", &self.is_running())
            .finish_non_exhaustive()
    }
}

impl BrowserCapability {
    /// Apply persisted settings without changing this controller's lifecycle.
    ///
    /// The TUI uses this while editing settings for the next launch. Lifecycle
    /// admission is owned by [`Capability::configure`], so a settings edit
    /// cannot accidentally re-open a controller that is stopping or shut down.
    pub fn configure_from(&self, cfg: &config::Config) {
        let headless = cfg.capability_config_str("browser", "headless", "true") != "false";
        let window = parse_window(&cfg.capability_config_str("browser", "window", ""));
        let chrome = {
            let value = cfg.capability_config_str("browser", "chrome", "");
            (!value.trim().is_empty()).then(|| value.trim().to_string())
        };
        let mut settings = self
            .state
            .settings
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        settings.headless = headless;
        settings.window = window;
        settings.chrome = chrome;
        settings.secret_env = cfg.secret_env_vars();
    }

    /// Apply settings and admit work for a newly adopted bundle lifecycle.
    fn configure_lifecycle(&self, cfg: &config::Config) {
        self.configure_from(cfg);
        // Publish re-admission only after the complete settings snapshot is
        // visible, so a waiting tool cannot launch the new lifecycle with old
        // configuration.
        // Only a prior permanent shutdown is a re-adoption transition. A
        // routine config rebuild can overlap a UI stop/restart, whose even
        // epoch is a temporary boundary that configure must not pierce.
        if self.state.shutdown_requested.swap(false, Ordering::SeqCst) {
            let closed_epoch = self.state.lifecycle_epoch.load(Ordering::SeqCst);
            if closed_epoch & 1 == 0 {
                let _ = self.state.lifecycle_epoch.compare_exchange(
                    closed_epoch,
                    closed_epoch.wrapping_add(1),
                    Ordering::SeqCst,
                    Ordering::SeqCst,
                );
            }
        }
    }

    fn settings_snapshot(&self) -> Settings {
        self.state
            .settings
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn current_epoch(&self) -> Result<u64, BrowserError> {
        if !self.is_accepting_work() {
            return Err(BrowserError::ShuttingDown);
        }
        let epoch = self.state.lifecycle_epoch.load(Ordering::SeqCst);
        if epoch & 1 == 0 {
            return Err(BrowserError::ShuttingDown);
        }
        self.ensure_epoch(epoch)?;
        Ok(epoch)
    }

    fn ensure_epoch(&self, epoch: u64) -> Result<(), BrowserError> {
        if self.state.shutdown_requested.load(Ordering::SeqCst) {
            return Err(BrowserError::ShuttingDown);
        }
        let current = self.state.lifecycle_epoch.load(Ordering::SeqCst);
        if current & 1 == 0 {
            return Err(BrowserError::ShuttingDown);
        }
        if current != epoch {
            return Err(BrowserError::LifecycleChanged);
        }
        Ok(())
    }

    /// Publish a unique closed lifecycle boundary before waiting on the async
    /// lifecycle mutex. This immediately rejects work queued ahead of the
    /// caller instead of allowing each queued restart to launch Chrome first.
    fn close_admission(&self) -> u64 {
        let mut current = self.state.lifecycle_epoch.load(Ordering::SeqCst);
        loop {
            let increment = if current & 1 == 0 { 2 } else { 1 };
            let closed_epoch = current.wrapping_add(increment);
            match self.state.lifecycle_epoch.compare_exchange(
                current,
                closed_epoch,
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return closed_epoch,
                Err(observed) => current = observed,
            }
        }
    }

    /// Reopen only if no newer lifecycle request superseded `closed_epoch`.
    fn reopen_admission(&self, closed_epoch: u64) -> Option<u64> {
        if self.state.shutdown_requested.load(Ordering::SeqCst) {
            return None;
        }
        let open_epoch = closed_epoch.wrapping_add(1);
        self.state
            .lifecycle_epoch
            .compare_exchange(closed_epoch, open_epoch, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| open_epoch)
    }

    /// Whether the capability admits work: it has been adopted by a bundle and
    /// no permanent shutdown has closed it. A host that stops one agent of
    /// several checks that the browser they share was left alone.
    #[must_use]
    pub fn is_accepting_work(&self) -> bool {
        !self.state.shutdown_requested.load(Ordering::SeqCst)
            && self.state.lifecycle_epoch.load(Ordering::SeqCst) & 1 == 1
    }
}

/// `$LULU_CHROME` / `$CHROME`, if set. The auto-detect fallback (system Chrome)
/// is chromiumoxide's; we NEVER download one.
fn chrome_env() -> Option<String> {
    std::env::var("LULU_CHROME")
        .ok()
        .or_else(|| std::env::var("CHROME").ok())
        .filter(|s| !s.trim().is_empty())
}

/// The executable to launch: the pinned one, else `$LULU_CHROME` / `$CHROME`,
/// else `None` (chromiumoxide detects an installed Chrome).
fn chrome_path(pinned: Option<String>) -> Option<String> {
    pinned.or_else(chrome_env)
}

fn browser_config(settings: Settings) -> Result<BrowserConfig, String> {
    let s = settings;
    let mut b = BrowserConfig::builder()
        .launch_timeout(BROWSER_IO_TIMEOUT)
        .request_timeout(BROWSER_IO_TIMEOUT);
    if let Some(path) = chrome_path(s.chrome) {
        b = b.chrome_executable(path);
    }
    // Chrome is a child of this process and inherits its environment, and
    // chromiumoxide can add variables but not remove one: set every credential
    // variable to an empty value, so no key reaches the browser process (whatever
    // program that is).
    for variable in config::SECRET_ENV_VARS
        .iter()
        .copied()
        .chain(s.secret_env.iter().map(String::as_str))
    {
        b = b.env(variable, "");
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

/// The session's page, creating a blank one when `create` is set (navigate) and
/// erroring when it isn't (the model must navigate before reading/clicking).
/// Launches Chrome lazily on first use and spawns its CDP handler task.
impl BrowserCapability {
    /// The page this session keeps in its state.
    fn session_page(&self, ctx: &CapabilityContext) -> Arc<SessionPage> {
        ctx.session_state.get_or_insert_with("browser", "page", || {
            SessionPage::new(
                self.state.clone(),
                ctx.cleanup_tracker(),
                ctx.workspace_dirs.clone(),
            )
        })
    }

    async fn get_page(&self, ctx: &CapabilityContext, create: bool) -> Result<Page, BrowserError> {
        let epoch = self.current_epoch()?;
        let session = self.session_page(ctx);
        self.get_page_for_epoch(create, epoch, &session).await
    }

    async fn get_page_for_epoch(
        &self,
        create: bool,
        epoch: u64,
        session: &SessionPage,
    ) -> Result<Page, BrowserError> {
        self.open(create, epoch, Some(session))
            .await?
            .ok_or(BrowserError::NoPage)
    }

    /// Launch Chrome when it is not running; with a `session`, also hand back
    /// its page, opening one when `create` is set.
    async fn open(
        &self,
        create: bool,
        epoch: u64,
        session: Option<&SessionPage>,
    ) -> Result<Option<Page>, BrowserError> {
        self.ensure_epoch(epoch)?;
        let mut slot = match session {
            Some(session) => Some(session.slot.lock().await),
            None => None,
        };
        if let Some((generation, page)) = slot.as_deref().and_then(Option::as_ref) {
            if *generation == self.state.generation.load(Ordering::SeqCst) {
                self.ensure_epoch(epoch)?;
                return Ok(Some(page.clone()));
            }
        }
        if !create {
            return Err(BrowserError::NoPage);
        }
        if let Some(session) = session {
            session.hold();
        }

        let (page, generation) = {
            let mut guard = self.state.browser.lock().await;
            self.ensure_epoch(epoch)?;
            if guard.is_none() {
                let config = browser_config(self.settings_snapshot()).map_err(launch_err)?;
                let (browser, mut handler) = Browser::launch(config).await.map_err(launch_err)?;
                let my_generation = self.state.generation.fetch_add(1, Ordering::SeqCst) + 1;
                let state = self.state.clone();
                let handler_task = tokio::spawn(async move {
                    while let Some(event) = handler.next().await {
                        if event.is_err() {
                            break;
                        }
                    }
                    let mut browser = state.browser.lock().await;
                    if state.generation.load(Ordering::SeqCst) == my_generation {
                        *browser = None;
                        // Every session's page of this Chrome is stale now.
                        state.generation.fetch_add(1, Ordering::SeqCst);
                        state.running.store(false, Ordering::Relaxed);
                    }
                });
                // Shutdown marks the lifecycle closed before waiting for this
                // mutex. If Chrome finished launching in that interval, close
                // the just-created process instead of publishing it after the
                // agent has completed teardown.
                if let Err(error) = self.ensure_epoch(epoch) {
                    self.state.generation.fetch_add(1, Ordering::SeqCst);
                    drop(guard);
                    close_browser(browser).await;
                    finish_handler(handler_task).await;
                    return Err(error);
                }
                self.state.running.store(true, Ordering::Relaxed);
                if let Some(previous) = self.state.handler.lock().await.replace(handler_task) {
                    finish_handler(previous).await;
                }
                *guard = Some(browser);
            }
            if slot.is_none() {
                return Ok(None);
            }
            let page = match guard.as_ref() {
                Some(browser) => match browser.new_page("about:blank").await {
                    Ok(page) => page,
                    Err(error) => {
                        let error = BrowserError::from(error);
                        self.state.generation.fetch_add(1, Ordering::SeqCst);
                        let browser = guard.take();
                        // Detach the handler and clear every published field
                        // while the browser ownership mutex still excludes a
                        // new launch. Slow cleanup below then owns a matched
                        // browser/handler pair and cannot take a successor's
                        // handler after releasing this guard.
                        let handler = self.state.handler.lock().await.take();
                        self.state.running.store(false, Ordering::Relaxed);
                        drop(guard);
                        if let Some(browser) = browser {
                            close_browser(browser).await;
                        }
                        if let Some(handler) = handler {
                            finish_handler(handler).await;
                        }
                        return Err(error);
                    }
                },
                None => return Err(BrowserError::LaunchFailed),
            };
            // Before the page loads anything, every document it asks for is
            // judged (`navigation`). A page whose check cannot be installed is
            // not used: it would follow a redirect anywhere.
            if let Some(session) = session {
                if let Err(error) = navigation::install(&page, session.navigation.clone()).await {
                    let _ = tokio::time::timeout(BROWSER_IO_TIMEOUT, page.close()).await;
                    return Err(BrowserError::Cdp(format!(
                        "could not install the navigation check: {error}"
                    )));
                }
            }
            if let Err(error) = self.ensure_epoch(epoch) {
                self.state.generation.fetch_add(1, Ordering::SeqCst);
                let browser = guard.take();
                let handler = self.state.handler.lock().await.take();
                self.state.running.store(false, Ordering::Relaxed);
                drop(guard);
                if let Some(browser) = browser {
                    close_browser(browser).await;
                }
                if let Some(handler) = handler {
                    finish_handler(handler).await;
                }
                return Err(error);
            }
            // The generation is read before the browser mutex is let go, so a
            // stop that follows makes this page stale rather than current.
            (page, self.state.generation.load(Ordering::SeqCst))
        };
        if let Some(slot) = slot.as_deref_mut() {
            *slot = Some((generation, page.clone()));
        }
        Ok(Some(page))
    }

    /// Close the running Chrome: every session's page goes stale with it.
    pub async fn stop(&self) {
        let closed_epoch = self.close_admission();
        let _lifecycle = self.state.lifecycle.lock().await;
        self.stop_resources().await;
        let _ = self.reopen_admission(closed_epoch);
    }

    async fn stop_resources(&self) {
        self.state.generation.fetch_add(1, Ordering::SeqCst);
        let browser = self.state.browser.lock().await.take();
        if let Some(browser) = browser {
            close_browser(browser).await;
        }
        if let Some(handler) = self.state.handler.lock().await.take() {
            finish_handler(handler).await;
        }
        self.state.running.store(false, Ordering::Relaxed);
    }

    /// Stop the current Chrome and relaunch it with this instance's settings.
    pub async fn restart(&self) -> Result<(), String> {
        if self.state.shutdown_requested.load(Ordering::SeqCst) {
            return Err(String::from(BrowserError::ShuttingDown));
        }
        let closed_epoch = self.close_admission();
        let _lifecycle = self.state.lifecycle.lock().await;
        if self.state.shutdown_requested.load(Ordering::SeqCst) {
            return Err(String::from(BrowserError::ShuttingDown));
        }
        if self.state.lifecycle_epoch.load(Ordering::SeqCst) != closed_epoch {
            return Err(String::from(BrowserError::LifecycleChanged));
        }
        self.stop_resources().await;
        let epoch = self
            .reopen_admission(closed_epoch)
            .ok_or_else(|| String::from(BrowserError::LifecycleChanged))?;
        self.open(true, epoch, None)
            .await
            .map(|_| ())
            .map_err(String::from)
    }

    /// Let go of what sessions that are gone held: close the pages released,
    /// and stop Chrome when no session holds it any more. It takes no
    /// admission away, so a call in flight in another session finishes: the
    /// process is stopped by the last session to let go of it, never by one
    /// that starts or resets.
    ///
    /// The boundary of a session runs it (the [`Capability::reset_session`]
    /// hook), and so does the last session to drop its state. A host that stops
    /// an agent where it stands, with no boundary and no shutdown (the app's
    /// close of a session), calls it for the same reason.
    pub async fn release_sessions(&self) {
        let lifecycle = self.state.lifecycle.lock().await;
        let pages = std::mem::take(
            &mut *self
                .state
                .released
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        // Checked again under the browser mutex that a launch for a session
        // needs, so a session that took hold after the first look keeps Chrome.
        let idle = if self.state.sessions.load(Ordering::SeqCst) == 0 && self.is_running() {
            let mut guard = self.state.browser.lock().await;
            if self.state.sessions.load(Ordering::SeqCst) == 0 {
                self.state.generation.fetch_add(1, Ordering::SeqCst);
                let handler = self.state.handler.lock().await.take();
                self.state.running.store(false, Ordering::Relaxed);
                // The mutex is kept until Chrome has exited: a session that
                // takes hold next launches on a profile directory the old
                // process no longer has, not beside it.
                if let Some(browser) = guard.take() {
                    close_browser(browser).await;
                }
                drop(guard);
                if let Some(handler) = handler {
                    finish_handler(handler).await;
                }
                true
            } else {
                false
            }
        } else {
            false
        };
        drop(lifecycle);
        if !idle {
            // Concurrent, and outside the lifecycle lock: a hung Chrome costs
            // one wait, and a stop or restart does not wait behind it.
            futures::future::join_all(pages.into_iter().map(|page| async move {
                let _ = tokio::time::timeout(BROWSER_IO_TIMEOUT, page.close()).await;
            }))
            .await;
        }
    }

    async fn focus_element(
        &self,
        ctx: &CapabilityContext,
        selector: &str,
    ) -> Result<chromiumoxide::element::Element, BrowserError> {
        let page = self.get_page(ctx, false).await?;
        let element =
            page.find_element(selector)
                .await
                .map_err(|error| BrowserError::NoElement {
                    selector: selector.to_string(),
                    detail: error.to_string(),
                })?;
        element.click().await?;
        Ok(element)
    }

    /// Whether this capability instance currently owns a running Chrome.
    #[must_use]
    pub fn is_running(&self) -> bool {
        self.state.running.load(Ordering::Relaxed)
    }
}

async fn close_browser(mut browser: Browser) {
    let _ = tokio::time::timeout(BROWSER_SHUTDOWN_TIMEOUT, async {
        let _ = browser.close().await;
        let _ = browser.wait().await;
    })
    .await;
}

async fn finish_handler(mut handler: tokio::task::JoinHandle<()>) {
    if tokio::time::timeout(BROWSER_HANDLER_TIMEOUT, &mut handler)
        .await
        .is_err()
    {
        handler.abort();
        let _ = handler.await;
    }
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

#[must_use]
pub fn register() -> Arc<BrowserCapability> {
    Arc::new(BrowserCapability::default())
}

#[async_trait]
impl Capability for BrowserCapability {
    fn name(&self) -> &'static str {
        "browser"
    }

    fn description(&self) -> &'static str {
        "Drives a real browser"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Web
    }

    fn configure(&self, cfg: &config::Config) {
        self.configure_lifecycle(cfg);
    }

    /// Only this session's own: its state, with its page, was dropped by the
    /// bundle just before, so the page is detached here and Chrome stays for
    /// any other session that uses it.
    async fn reset_session(&self, _source: capabilities_core::SessionSource) {
        self.release_sessions().await;
    }

    async fn shutdown(&self, _reason: capabilities_core::SessionEndReason) {
        // Close admission before waiting behind a stop/restart. That operation
        // observes `shutdown_requested` before it can publish a fresh epoch,
        // so it cannot finish by launching or re-admitting work while shutdown
        // is queued on the lifecycle mutex.
        self.state.shutdown_requested.store(true, Ordering::SeqCst);
        self.close_admission();
        let _lifecycle = self.state.lifecycle.lock().await;
        self.stop_resources().await;
    }

    /// One line of the tool-search note names all five.
    fn tools(&self) -> Vec<Tool<CapabilityContext>> {
        let mut tools = vec![
            self.browser_navigate_tool(),
            self.browser_snapshot_tool(),
            self.browser_click_tool(),
            self.browser_type_tool(),
            self.browser_screenshot_tool(),
        ];
        for tool in &mut tools {
            tool.def.group = Some("control Chrome");
        }
        tools
    }

    fn default_config(&self) -> serde_json::Map<String, serde_json::Value> {
        // Only `headless` has a universal default; `window`/`chrome` are written
        // only once set, so they stay absent until the user picks a value.
        let mut m = serde_json::Map::new();
        m.insert("headless".into(), serde_json::Value::String("true".into()));
        m
    }
}

// ── URL guard ─────────────────────────────────────────────────────────────

/// Restrict the browser to `http`/`https` URLs on hosts that are not a cloud
/// metadata service.
///
/// Unlike `capability-web-fetch` — which fetches arbitrary URLs (sometimes
/// ones surfaced by untrusted page content) and therefore blocks local/private
/// targets to guard against SSRF — this capability exists to drive the user's
/// own Chrome against their own local dev servers. Blocking `localhost`,
/// loopback, or LAN addresses here would defeat its entire purpose, so those
/// stay allowed. What is refused, besides non-http schemes (`file:`/`ftp:`/
/// `chrome:` and friends), is the small set of addresses that only ever name
/// an instance-metadata endpoint: link-local ranges, the well-known metadata
/// IPs, and `*.internal` hostnames. `browser_snapshot` reads pages back
/// without an approval prompt, so a navigation there would hand the model
/// cloud credentials un-gated. Hostnames are judged by name only — no DNS.
///
/// This block is kept beside the URL guard, not replaced by it (#629). The
/// guard covers all of these addresses, but as findings: the permission gate
/// asks about one (and `Bypass` runs it), and a document the page asks for on
/// its own is refused for any finding, a local address included only where
/// the user allowed that host. This function is the unconditional part, which
/// no answer lifts: it runs before the tool opens anything, and again on every
/// document the page requests (`navigation`).
fn validate_url(raw: &str) -> Result<(), String> {
    let u = url::Url::parse(raw).map_err(|e| format!("invalid url: {e}"))?;
    match u.scheme() {
        "http" | "https" => {}
        other => return Err(format!("scheme `{other}` not allowed (http/https only)")),
    }
    let blocked = match u.host() {
        None => return Err("url has no host".to_string()),
        Some(url::Host::Domain(name)) => {
            let name = name.to_ascii_lowercase();
            let name = name.trim_end_matches('.');
            name == "metadata.google.internal" || name.ends_with(".internal")
        }
        Some(url::Host::Ipv4(v4)) => is_metadata_ipv4(v4),
        Some(url::Host::Ipv6(v6)) => is_metadata_ipv6(v6),
    };
    if blocked {
        return Err(format!(
            "host `{}` is a cloud metadata / link-local address and cannot be opened",
            u.host_str().unwrap_or_default()
        ));
    }
    Ok(())
}

fn is_metadata_ipv4(v4: std::net::Ipv4Addr) -> bool {
    // 169.254.0.0/16 (AWS/Azure/GCP/OpenStack metadata) and Alibaba Cloud's
    // 100.100.100.200.
    v4.is_link_local() || v4 == std::net::Ipv4Addr::new(100, 100, 100, 200)
}

fn is_metadata_ipv6(v6: std::net::Ipv6Addr) -> bool {
    // fe80::/10, AWS IMDSv6 `fd00:ec2::254`, and either v4 target wrapped as
    // an IPv4-mapped/compatible v6 literal.
    (v6.segments()[0] & 0xffc0) == 0xfe80
        || v6 == std::net::Ipv6Addr::new(0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x254)
        || v6
            .to_ipv4_mapped()
            .or_else(|| v6.to_ipv4())
            .is_some_and(is_metadata_ipv4)
}

// ── Tests ─────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests;
