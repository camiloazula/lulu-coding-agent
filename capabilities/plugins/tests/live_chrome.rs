//! `lulu-chrome` from the official registry, with the real vendor server.
//!
//! This test is **skipped** (it prints why and passes) unless
//! `LULU_LIVE_PLUGINS` names a checkout of the plugins repository whose
//! `index.json` and `lulu-chrome/` are committed, and `npx` is on the `PATH`.
//! It needs the network (npm fetches `chrome-devtools-mcp`) and a Chrome, so
//! no gate runs it:
//!
//! ```text
//! LULU_LIVE_PLUGINS=/path/to/lulu-coding-agents-plugins \
//!   cargo test -p capability-plugins --test live_chrome -- --nocapture
//! ```
//!
//! It installs `lulu-chrome` by name from that checkout used as the registry
//! (`file://`), builds the agent with MCP and plugins, and checks: the
//! server's tools are listed under the plugin's name; the server was spawned
//! with `--proxy-server=127.0.0.1:<port>`; and a navigation to the cloud
//! metadata address, and one to a local page that redirects there, are both
//! refused at lulu's proxy with the reason in the tool's result.
//!
//! Nothing here touches the developer's own folders: the Lulu home and the
//! workspace are temporary, and the browser profile lives under the plugin's
//! data folder in that home.
#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "tests: a failed step should fail the test loudly, and a skip says why"
)]

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent::AgentBundle;
use capabilities_core::{Capability, CapabilityContext};
use capability_io::LocalIo;
use capability_plugins::install;
use capability_plugins::{PluginsCapability, RootSpec, Roots, Scope, Source};
use config::{Config, Profile, StorageDirs};
use model::{CompletionRequest, Model};
use serde_json::{json, Value};
use tempfile::TempDir;

struct NoModel;

#[async_trait::async_trait]
impl Model for NoModel {
    #[allow(clippy::unnecessary_literal_bound)]
    fn name(&self) -> &str {
        "none"
    }

    async fn complete(
        &self,
        _req: CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }

    fn stream(&self, _req: CompletionRequest) -> model::BoxStream {
        Box::pin(futures::stream::empty())
    }
}

/// The plugins checkout to use, or why the test is skipped.
fn checkout() -> Result<PathBuf, String> {
    let path = std::env::var_os("LULU_LIVE_PLUGINS")
        .map(PathBuf::from)
        .ok_or("LULU_LIVE_PLUGINS is not set")?;
    if !path.join("index.json").is_file() {
        return Err(format!("{} has no index.json", path.display()));
    }
    let npx = std::process::Command::new("npx")
        .arg("--version")
        .output()
        .map_err(|error| format!("npx is not available: {error}"))?;
    if !npx.status.success() {
        return Err("npx --version failed".to_owned());
    }
    Ok(path)
}

/// A plain-HTTP origin on the loopback interface: `/` is a page and `/hop`
/// redirects to `target`.
async fn origin_redirecting_to(target: &str) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let target = target.to_owned();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let target = target.clone();
            tokio::spawn(async move {
                let mut buffer = vec![0_u8; 4096];
                let read = stream.read(&mut buffer).await.unwrap_or(0);
                let head = String::from_utf8_lossy(&buffer[..read]).into_owned();
                let answer = if head.starts_with("GET /hop ") {
                    format!("HTTP/1.1 302 Found\r\nLocation: {target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 38\r\nConnection: close\r\n\r\n<html><body>hello local</body></html>"
                        .to_owned()
                };
                let _ = stream.write_all(answer.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    address
}

/// Every text block of a tool result, joined.
fn texts(reply: &str) -> String {
    let reply: Value = serde_json::from_str(reply).unwrap_or(Value::String(reply.to_owned()));
    reply["result"]["content"].as_array().map_or_else(
        || reply.to_string(),
        |blocks| {
            blocks
                .iter()
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n")
        },
    )
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lulu_chrome_installs_from_the_registry_and_every_navigation_is_guarded() {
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

    // `lulu plugin add lulu-chrome`, with the checkout as the registry.
    let roots = Roots {
        roots: vec![RootSpec {
            base: home.path().to_path_buf(),
            relative: "plugins",
            scope: Scope::Global,
        }],
        data_root: home.path().join("plugins").join("data"),
        checks_root: home.path().join("plugin-checks"),
    };
    let address = format!("file://{}", registry.display());
    let report = install::add(
        &Source::Name {
            name: "lulu-chrome".to_owned(),
            tag: None,
        },
        &address,
        &roots,
        Scope::Global,
        false,
        &[],
    )
    .await
    .expect("lulu-chrome installs from the registry");
    assert!(!report.failed(), "{report:?}");
    assert!(home
        .path()
        .join("plugins/lulu-chrome/plugin.json")
        .is_file());

    // A session with MCP and plugins, as `lulu` registers them.
    let mut cfg = Config::default();
    cfg.set_profile(Profile::Off);
    let io = LocalIo::with_workspace(vec![workspace.path().to_path_buf()])
        .expect("a workspace root")
        .without_sandbox();
    let mcp = capability_mcp::register();
    let plugins = Arc::new(PluginsCapability::with_storage(StorageDirs::at(
        home.path(),
    )));
    let _bundle: AgentBundle = agent::AgentBuilder::new()
        .config(cfg)
        .model_impl(Arc::new(NoModel))
        .storage(StorageDirs::at(home.path()))
        .capability_arc(Arc::new(io))
        .capability_arc(mcp.clone())
        .capability_arc(plugins.clone())
        .build()
        .expect("the agent builds");

    // npx may download the package: give discovery time.
    let deadline = Instant::now() + Duration::from_secs(240);
    while mcp
        .server_statuses()
        .iter()
        .any(|server| server.status == "discovering")
    {
        assert!(Instant::now() < deadline, "discovery never finished");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let statuses = mcp.server_statuses();
    assert_eq!(statuses.len(), 1, "{statuses:?}");
    assert_eq!(statuses[0].id, "lulu-chrome/chrome");
    assert_eq!(statuses[0].status, "ok", "{statuses:?}");

    // Its tools are listed under the plugin's name.
    let names: Vec<String> = mcp
        .tools()
        .into_iter()
        .map(|tool| tool.def.name)
        .filter(|name| name.starts_with("mcp__lulu"))
        .collect();
    eprintln!("tools: {names:?}");
    // `mcp__<server>__<tool>`, the server `lulu-chrome/chrome` sanitized.
    let tool = |name: &str| {
        let full = format!("mcp__lulu-chrome_chrome__{name}");
        assert!(names.contains(&full), "no {full} in {names:?}");
        full
    };
    assert!(
        names
            .iter()
            .all(|name| name.starts_with("mcp__lulu-chrome_chrome__")),
        "{names:?}"
    );

    // The server was spawned with the live proxy in its argv.
    let proxy = plugins
        .status_rows(&CapabilityContext::detached())
        .into_iter()
        .find(|row| row.field == "plugins")
        .and_then(|row| row.value.strip_prefix("egress proxy ").map(str::to_owned))
        .expect("the proxy runs while the server does");
    assert!(proxy.starts_with("127.0.0.1:"), "{proxy}");
    let processes = std::process::Command::new("ps")
        .args(["-axo", "args"])
        .output()
        .unwrap();
    let processes = String::from_utf8_lossy(&processes.stdout);
    let argv = processes
        .lines()
        .find(|line| line.contains("chrome-devtools-mcp") && line.contains("--proxy-server="))
        .unwrap_or_else(|| panic!("no chrome-devtools-mcp with --proxy-server in ps"));
    assert!(
        argv.contains(&format!("--proxy-server={proxy}")),
        "{argv} should hold --proxy-server={proxy}"
    );

    let call = |name: String, args: Value| {
        let mcp = mcp.clone();
        async move {
            let tool = mcp
                .tools()
                .into_iter()
                .find(|candidate| candidate.def.name == name)
                .unwrap();
            // A failed call is a result too: the server's error text is what
            // the model would read.
            match (tool.handler)(CapabilityContext::detached(), args).await {
                Ok(reply) => texts(&reply),
                Err(error) => error,
            }
        }
    };

    // A navigation straight to the metadata address, and one through a local
    // page that redirects there, never connect. Both are plain http, so the
    // browser shows the proxy's `403` body (`lulu blocked the connection to
    // <host>:<port>: <why>`) as the page: a refusal by anything else (a
    // timeout, no route to the address) does not pass.
    let origin = origin_redirecting_to("http://169.254.169.254/latest/meta-data/").await;
    let page = call(
        tool("new_page"),
        json!({"url": format!("http://{origin}/")}),
    )
    .await;
    eprintln!("local page: {page}");
    // chrome-devtools-mcp 1.12 routes page tools by `pageId` (the default
    // `--page-id-routing`); `new_page` lists the pages, the new one selected:
    // `2: hello local (http://127.0.0.1:…/) [selected]`.
    let page_id: u64 = page
        .lines()
        .find(|line| line.contains("[selected]"))
        .and_then(|line| line.split(':').next())
        .and_then(|id| id.trim().parse().ok())
        .unwrap_or_else(|| panic!("no selected page id in {page}"));
    assert!(
        page.contains(&origin),
        "the local page did not open: {page}"
    );
    let refused = |text: &str| text.contains("lulu blocked the connection to 169.254.169.254:80");
    let direct = call(
        tool("navigate_page"),
        json!({"pageId": page_id, "type": "url", "url": "http://169.254.169.254/latest/meta-data/"}),
    )
    .await;
    let snapshot = call(tool("take_snapshot"), json!({"pageId": page_id})).await;
    eprintln!("direct: {direct}\nsnapshot: {snapshot}");
    assert!(
        refused(&direct) || refused(&snapshot),
        "the direct navigation was not refused at lulu's proxy: {direct}\n{snapshot}"
    );
    let hop = call(
        tool("navigate_page"),
        json!({"pageId": page_id, "type": "url", "url": format!("http://{origin}/hop")}),
    )
    .await;
    let snapshot = call(tool("take_snapshot"), json!({"pageId": page_id})).await;
    eprintln!("redirect: {hop}\nsnapshot: {snapshot}");
    assert!(
        refused(&hop) || refused(&snapshot),
        "the redirect was not refused at lulu's proxy: {hop}\n{snapshot}"
    );
    assert!(
        !hop.contains("ami-id") && !snapshot.contains("ami-id"),
        "metadata content reached the page"
    );

    plugins
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    mcp.shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}
