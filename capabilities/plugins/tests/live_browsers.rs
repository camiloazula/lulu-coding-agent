//! `lulu-chrome` and `lulu-playwright` from the plugins repository, installed
//! in one home and run side by side with the real vendor servers.
//!
//! This test is **skipped** (it prints why and passes) unless
//! `LULU_LIVE_PLUGINS` names a checkout of the plugins repository holding both
//! plugin folders, and `npx` is on the `PATH`. It needs the network (npm
//! fetches both servers) and a Chrome, so no gate runs it. Playwright's
//! Chromium is an optional download (`npx @playwright/mcp@<version>
//! install-browser chromium --no-shell`): when the server says it is not
//! installed, the test is skipped too, before any other step, and says how to
//! install it.
//!
//! ```text
//! LULU_LIVE_PLUGINS=/path/to/lulu-coding-agents-plugins \
//!   cargo test -p capability-plugins --test live_browsers -- --nocapture
//! ```
//!
//! Each plugin is installed from its **folder** in the checkout, so the test
//! reads the working tree, committed or not (unlike `live_chrome`, which
//! installs by name from the committed `index.json`). It builds one agent with
//! MCP and plugins and checks:
//!
//! - both servers are `ok`, and their tools are told apart by the plugin's
//!   name: `mcp__lulu-chrome__…` and `mcp__lulu-playwright__…` (each server is
//!   named like its plugin, so its tools have no middle part);
//! - lulu runs one proxy: each plugin's server is spawned with that address in
//!   its `--proxy-server`, and every `--proxy-server` on a process of either
//!   plugin (its server, the browser it starts) is that one address;
//! - each plugin's browser profile is in its own data folder;
//! - under each plugin, a navigation to the cloud metadata address and one to a
//!   local page that redirects there are refused at lulu's proxy, with the
//!   proxy's own text (`lulu blocked the connection to …`) as the page.
//!
//! Nothing here touches the developer's own folders: the Lulu home and the
//! workspace are temporary, and both profiles live under the plugins' data
//! folders in that home.
// Lists processes with `ps` and runs the browsers as they are installed on Unix.
#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "tests: a failed step should fail the test loudly, and a skip says why"
)]

mod agreed;
mod live_support;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent::AgentBundle;
use capabilities_core::{Capability, CapabilityContext, Lifecycle};
use capability_io::LocalIo;
use capability_plugins::install;
use capability_plugins::{PluginsCapability, RootSpec, Roots, Scope, Source};
use config::{Config, Profile, StorageDirs};
use live_support::{
    call, npx_available, origin_redirecting_to, process_arguments, refused_at_proxy, NoModel,
};
use serde_json::{json, Value};
use tempfile::TempDir;

const PLUGINS: [&str; 2] = ["lulu-chrome", "lulu-playwright"];

/// The plugins checkout to use, or why the test is skipped.
fn checkout() -> Result<PathBuf, String> {
    let path = std::env::var_os("LULU_LIVE_PLUGINS")
        .map(PathBuf::from)
        .ok_or("LULU_LIVE_PLUGINS is not set")?;
    for plugin in PLUGINS {
        if !path.join(plugin).join("plugin.json").is_file() {
            return Err(format!("{} has no {plugin}/plugin.json", path.display()));
        }
    }
    npx_available()?;
    Ok(path)
}

/// The `@playwright/mcp@<version>` package `lulu-playwright`'s `mcp.json`
/// pins, so a skip names the install command for that very version.
fn playwright_package(registry: &Path) -> String {
    let text = std::fs::read_to_string(registry.join("lulu-playwright/mcp.json")).unwrap();
    let mcp: Value = serde_json::from_str(&text).unwrap();
    mcp["mcpServers"]["lulu-playwright"]["args"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .find(|arg| arg.starts_with("@playwright/mcp@"))
        .unwrap_or("@playwright/mcp")
        .to_owned()
}

/// Whether a Playwright reply says its browser is not installed, as 0.0.84
/// does: `Browser "chrome-for-testing" is not installed; …`, followed by the
/// `install-browser` command to run.
fn browser_missing(reply: &str) -> bool {
    reply.contains("is not installed") && reply.contains("install-browser")
}

/// Every `--proxy-server=` value on the command lines that mention `marker`,
/// with a leading `http://` removed.
fn proxy_values(lines: &[String], marker: &str) -> BTreeSet<String> {
    lines
        .iter()
        .filter(|line| line.contains(marker))
        .flat_map(|line| line.split_whitespace())
        .filter_map(|word| word.strip_prefix("--proxy-server="))
        .map(|value| value.strip_prefix("http://").unwrap_or(value).to_owned())
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn chrome_and_playwright_run_side_by_side_behind_one_proxy() {
    let registry = match checkout() {
        Ok(path) => path,
        Err(why) => {
            eprintln!("skipped: {why}");
            return;
        }
    };
    let home = TempDir::new().unwrap();
    let workspace = TempDir::new().unwrap();
    StorageDirs::set_lulu_home_override(home.path())
        .expect("nothing in this test process picked a Lulu home first");

    install_both(&registry, &home).await;

    let (mcp, plugins, _bundle) = start_session(&home, &workspace);

    discovered(&mcp).await;

    let tools = browser_tools(&mcp);

    let proxy = the_proxy(&plugins);

    // The same pages, one at a time through each browser. Both are plain
    // http, so the browser shows the proxy's `403` body (`lulu blocked the
    // connection to <host>:<port>: <why>`) as the page: a refusal by anything
    // else (a timeout, no route to the address) does not pass.
    let origin = origin_redirecting_to("http://169.254.169.254/latest/meta-data/").await;
    let metadata = "http://169.254.169.254/latest/meta-data/";
    let refused = |text: &str| refused_at_proxy(text, "169.254.169.254:80");

    // Playwright first: its browser is a download of its own, and when it is
    // missing the first browser tool answers with how to install it. That is
    // an environment gap, not a lulu failure: skip before anything else runs.
    // Otherwise `browser_navigate` answers with the page's snapshot.
    let local_page = call(
        &mcp,
        tools.navigate_playwright.clone(),
        json!({"url": format!("http://{origin}/")}),
    )
    .await;
    let local_page = with_snapshot(local_page, workspace.path());
    eprintln!("playwright local page: {local_page}");
    if browser_missing(&local_page) {
        eprintln!(
            "skipped: Playwright's Chromium is not installed; run `npx {} install-browser chromium --no-shell` once ({local_page})",
            playwright_package(&registry)
        );
        plugins
            .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
            .await;
        mcp.shutdown(capabilities_core::SessionEndReason::AgentShutdown)
            .await;
        return;
    }
    assert!(
        local_page.contains("hello local"),
        "playwright did not open the page: {local_page}"
    );

    chrome_navigations_are_refused(&mcp, &tools, &origin, metadata, refused).await;

    playwright_navigations_are_refused(&mcp, &tools, &origin, metadata, refused, &workspace).await;

    every_process_carries_the_proxy(&home, &proxy);

    plugins
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    mcp.shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// The tools of the two servers the test calls, each one listed.
struct BrowserTools {
    navigate_chrome: String,
    new_page: String,
    snapshot_chrome: String,
    navigate_playwright: String,
    snapshot_playwright: String,
}

/// `lulu plugin add` each of [`PLUGINS`] into `home`, from the checkout at
/// `registry`.
async fn install_both(registry: &Path, home: &TempDir) {
    // `lulu plugin add ./lulu-chrome` and `./lulu-playwright`, into one home.
    let roots = Roots {
        roots: vec![RootSpec {
            base: home.path().to_path_buf(),
            relative: "plugins",
            scope: Scope::Global,
        }],
        data_root: home.path().join("plugins").join("data"),
        checks_root: home.path().join("plugin-checks"),
        installs_root: home.path().join("plugin-installs"),
        trust_root: home.path().join("plugin-trust"),
    };
    for plugin in PLUGINS {
        let report = agreed::install(install::PrepareRequest {
            source: &Source::Path(registry.join(plugin)),
            registry: &format!("file://{}", registry.display()),
            roots: &roots,
            scope: Scope::Global,
            force: false,
            sandbox: None,
            pins: &std::collections::HashMap::new(),
        })
        .await
        .unwrap_or_else(|why| panic!("{plugin} does not install: {why}"));
        assert!(!report.failed(), "{plugin}: {report:?}");
        assert!(home
            .path()
            .join(format!("plugins/{plugin}/plugin.json"))
            .is_file());
    }
}

/// A session in `home`, its workspace `workspace`: its MCP capability, its
/// plugins capability and the agent.
fn start_session(
    home: &TempDir,
    workspace: &TempDir,
) -> (
    Arc<capability_mcp::McpCapability>,
    Arc<PluginsCapability>,
    AgentBundle,
) {
    // One session with MCP and plugins, as `lulu` registers them.
    let mut cfg = Config::default();
    cfg.set_profile(Profile::Off);
    let io = LocalIo::with_workspace(vec![workspace.path().to_path_buf()])
        .expect("a workspace root")
        .without_sandbox();
    let mcp = capability_mcp::McpCapability::shared();
    // A test binary cannot be the sandbox's launcher; both plugins declare
    // their servers outside the sandbox all the same (`outside_sandbox`).
    let plugins =
        Arc::new(PluginsCapability::with_storage(StorageDirs::at(home.path())).without_sandbox());
    let bundle: AgentBundle = agent::AgentBuilder::new()
        .config(cfg)
        .own_model(Arc::new(NoModel))
        .storage(StorageDirs::at(home.path()))
        .capability_arc(Arc::new(io))
        .capability_arc(mcp.clone())
        .capability_arc(plugins.clone())
        .build()
        .expect("the agent builds");
    (mcp, plugins, bundle)
}

/// Wait until `mcp` has discovered both servers, each of which goes by its
/// plugin's name.
async fn discovered(mcp: &Arc<capability_mcp::McpCapability>) {
    // npx may download both packages: give discovery time.
    let deadline = Instant::now() + Duration::from_secs(300);
    while mcp
        .server_statuses()
        .iter()
        .any(|server| server.status == "discovering")
    {
        assert!(Instant::now() < deadline, "discovery never finished");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let statuses = mcp.server_statuses();
    let mut ids: Vec<&str> = statuses.iter().map(|server| server.id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(
        ids,
        ["lulu-chrome/lulu-chrome", "lulu-playwright/lulu-playwright"],
        "{statuses:?}"
    );
    // The model and people know each by the plugin's name.
    let mut known: Vec<&str> = statuses.iter().map(|server| server.name.as_str()).collect();
    known.sort_unstable();
    assert_eq!(known, ["lulu-chrome", "lulu-playwright"], "{statuses:?}");
    assert!(
        statuses.iter().all(|server| server.status == "ok"),
        "{statuses:?}"
    );
}

/// The tools the test calls, after checking every tool is under one of the
/// two plugins' names.
fn browser_tools(mcp: &Arc<capability_mcp::McpCapability>) -> BrowserTools {
    // Two sets of tools, told apart by the plugin's name.
    let names: Vec<String> = mcp
        .tools()
        .into_iter()
        .map(|tool| tool.def.name)
        .filter(|name| name.starts_with("mcp__lulu"))
        .collect();
    eprintln!("tools: {names:?}");
    let chrome_tools = |name: &str| {
        let full = format!("mcp__lulu-chrome__{name}");
        assert!(names.contains(&full), "no {full} in {names:?}");
        full
    };
    let playwright_tools = |name: &str| {
        let full = format!("mcp__lulu-playwright__{name}");
        assert!(names.contains(&full), "no {full} in {names:?}");
        full
    };
    assert!(
        names.iter().all(|name| {
            name.starts_with("mcp__lulu-chrome__") || name.starts_with("mcp__lulu-playwright__")
        }),
        "{names:?}"
    );
    let navigate_chrome = chrome_tools("navigate_page");
    let new_page = chrome_tools("new_page");
    let snapshot_chrome = chrome_tools("take_snapshot");
    let navigate_playwright = playwright_tools("browser_navigate");
    let snapshot_playwright = playwright_tools("browser_snapshot");
    BrowserTools {
        navigate_chrome,
        new_page,
        snapshot_chrome,
        navigate_playwright,
        snapshot_playwright,
    }
}

/// The address of the one proxy `plugins` runs.
fn the_proxy(plugins: &PluginsCapability) -> String {
    // One proxy, shared.
    let proxy = plugins
        .status_rows(&CapabilityContext::detached())
        .into_iter()
        .find(|row| row.field == "plugins")
        .and_then(|row| row.value.strip_prefix("egress proxy ").map(str::to_owned))
        .expect("the proxy runs while the servers do");
    assert!(proxy.starts_with("127.0.0.1:"), "{proxy}");
    proxy
}

/// In Chrome, a navigation to `metadata`, straight or through `origin`'s
/// redirect, is `refused` at lulu's proxy.
async fn chrome_navigations_are_refused(
    mcp: &Arc<capability_mcp::McpCapability>,
    tools: &BrowserTools,
    origin: &str,
    metadata: &str,
    refused: impl Fn(&str) -> bool,
) {
    // Chrome: `new_page` lists the pages, the new one selected:
    // `2: http://127.0.0.1:…/ [selected]`.
    let page = call(
        mcp,
        tools.new_page.clone(),
        json!({"url": format!("http://{origin}/")}),
    )
    .await;
    eprintln!("chrome local page: {page}");
    assert!(
        page.contains(origin),
        "chrome did not open the page: {page}"
    );
    let page_id: u64 = page
        .lines()
        .find(|line| line.contains("[selected]"))
        .and_then(|line| line.split(':').next())
        .and_then(|id| id.trim().parse().ok())
        .unwrap_or_else(|| panic!("no selected page id in {page}"));
    for (what, url) in [
        ("direct", metadata.to_owned()),
        ("redirect", format!("http://{origin}/hop")),
    ] {
        let reply = call(
            mcp,
            tools.navigate_chrome.clone(),
            json!({"pageId": page_id, "type": "url", "url": url}),
        )
        .await;
        let snapshot = call(
            mcp,
            tools.snapshot_chrome.clone(),
            json!({"pageId": page_id}),
        )
        .await;
        eprintln!("chrome {what}: {reply}\nsnapshot: {snapshot}");
        assert!(
            refused(&reply) || refused(&snapshot),
            "chrome: the {what} navigation was not refused at lulu's proxy: {reply}\n{snapshot}"
        );
        assert!(
            !reply.contains("ami-id") && !snapshot.contains("ami-id"),
            "chrome: metadata content reached the page"
        );
    }
}

/// In Playwright, a navigation to `metadata`, straight or through
/// `origin`'s redirect, is `refused` at lulu's proxy; its snapshots are read
/// from `workspace`.
async fn playwright_navigations_are_refused(
    mcp: &Arc<capability_mcp::McpCapability>,
    tools: &BrowserTools,
    origin: &str,
    metadata: &str,
    refused: impl Fn(&str) -> bool,
    workspace: &TempDir,
) {
    // Playwright: the same two navigations, from the local page it has open.
    for (what, url) in [
        ("direct", metadata.to_owned()),
        ("redirect", format!("http://{origin}/hop")),
    ] {
        let reply = with_snapshot(
            call(mcp, tools.navigate_playwright.clone(), json!({"url": url})).await,
            workspace.path(),
        );
        let snapshot = with_snapshot(
            call(mcp, tools.snapshot_playwright.clone(), json!({})).await,
            workspace.path(),
        );
        eprintln!("playwright {what}: {reply}\nsnapshot: {snapshot}");
        assert!(
            refused(&reply) || refused(&snapshot),
            "playwright: the {what} navigation was not refused at lulu's proxy: {reply}\n{snapshot}"
        );
        assert!(
            !reply.contains("ami-id") && !snapshot.contains("ami-id"),
            "playwright: metadata content reached the page"
        );
    }
}

/// Each plugin's browser profile is in its data folder under `home`, and
/// every process of either plugin carries the one `proxy`.
fn every_process_carries_the_proxy(home: &TempDir, proxy: &str) {
    // Both browsers are up now. Each wrote its profile in its own plugin's
    // data folder (lulu makes the data folder; the browser makes `profile`),
    // and every `--proxy-server` on a process of either plugin (the server and
    // the browser it started, both named by their profile) is the one proxy.
    let data = home.path().join("plugins").join("data");
    let processes = process_arguments();
    for plugin in PLUGINS {
        let profile = data.join(plugin).join("profile");
        assert!(
            std::fs::read_dir(&profile).is_ok_and(|mut entries| entries.next().is_some()),
            "{plugin}: no browser profile at {}",
            profile.display()
        );
        let seen = proxy_values(&processes, &profile.display().to_string());
        assert_eq!(
            seen,
            BTreeSet::from([proxy.to_owned()]),
            "{plugin}: every process should carry exactly --proxy-server={proxy}"
        );
    }
    // Each server itself was spawned with the argument its `hooks.json` asks
    // for. The markers name the server's package, which a browser's command
    // line does not hold (Playwright's Chromium lives under `ms-playwright`,
    // so a bare `playwright` would match the browser too).
    let server_lines = |markers: &[&str], flag: &str| {
        processes
            .iter()
            .filter(|line| {
                markers.iter().any(|marker| line.contains(marker)) && line.contains(flag)
            })
            .count()
    };
    assert!(
        server_lines(&["chrome-devtools-mcp"], &format!("--proxy-server={proxy}")) > 0,
        "no chrome-devtools-mcp process with --proxy-server={proxy}"
    );
    assert!(
        server_lines(
            &["@playwright/mcp", "playwright-mcp"],
            &format!("--proxy-server=http://{proxy}")
        ) > 0,
        "no @playwright/mcp process with --proxy-server=http://{proxy}"
    );
}

/// The skip reads the error `@playwright/mcp` 0.0.84 gives when its browser
/// is missing (`throwIfExecutableMissing`), and nothing else: a page that
/// merely says "not installed" still fails the test.
#[test]
fn a_missing_playwright_browser_is_read_as_a_skip() {
    let missing = "### Error\nError: Browser \"chrome-for-testing\" is not installed; expected \
                   executable at /cache/ms-playwright/chromium-1252/chrome. Run `npx \
                   @playwright/mcp install-browser chrome-for-testing` to install";
    assert!(browser_missing(missing));
    assert!(!browser_missing(
        "### Page\n- text: the add-on is not installed"
    ));
    assert!(!browser_missing(
        "lulu blocked the connection to 169.254.169.254:80"
    ));
}

/// The skip names the package the plugin pins, read from its `mcp.json`.
#[test]
fn the_skip_names_the_pinned_playwright_package() {
    let checkout = TempDir::new().unwrap();
    std::fs::create_dir(checkout.path().join("lulu-playwright")).unwrap();
    std::fs::write(
        checkout.path().join("lulu-playwright/mcp.json"),
        r#"{"mcpServers":{"lulu-playwright":{"type":"stdio","command":"npx","args":["-y","@playwright/mcp@9.8.7","--browser","chromium"]}}}"#,
    )
    .unwrap();
    assert_eq!(playwright_package(checkout.path()), "@playwright/mcp@9.8.7");
}

/// Playwright MCP 0.0.84 writes a page's snapshot to a file under its
/// `--output-dir` and answers with a link to it (`[Snapshot](<path>)`, the
/// path relative to the workspace root lulu gives it through `roots`):
/// the answer with that file's text added, so the page's own words can be
/// checked. An answer with no link, or a file that cannot be read, is
/// returned as it is.
fn with_snapshot(text: String, workspace: &Path) -> String {
    let Some(start) = text.find("[Snapshot](") else {
        return text;
    };
    let rest = &text[start + "[Snapshot](".len()..];
    let Some(end) = rest.find(')') else {
        return text;
    };
    match std::fs::read_to_string(workspace.join(&rest[..end])) {
        Ok(body) => format!("{text}\n{body}"),
        Err(_) => text,
    }
}
