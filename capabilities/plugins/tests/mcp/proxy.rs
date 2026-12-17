//! A server behind lulu's egress proxy: its stanza, redirects and the proxy down.

use super::*;

// Lulu's egress proxy for a plugin's server.

/// A plugin `name` bundling the test "browser" server, which asks for the
/// egress proxy with `stanza` (or does not, with `None`).
fn browser_plugin(fixture: &Fx, name: &str, args: &Value, stanza: Option<Value>) -> PathBuf {
    let dir = fixture.plugin_bundling(
        false,
        name,
        &json!({"browser": {"type": "stdio", "command": "./bin/server", "args": args}}),
        Path::new(env!("CARGO_BIN_EXE_test_browser_server")),
    );
    if let Some(stanza) = stanza {
        std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
        std::fs::write(
            dir.join("dev.lulu/hooks.json"),
            json!({"protocol": 1, "egress_proxy": stanza}).to_string(),
        )
        .unwrap();
    }
    dir
}

/// The `/status` row the proxy shows while it runs.
fn proxy_row(fixture: &Fx) -> Option<String> {
    fixture
        .plugins
        .status_rows(&CapabilityContext::detached())
        .into_iter()
        .find(|row| row.field == "plugins")
        .map(|row| row.value)
}

/// Whether something serves HTTP proxy requests on `address`: it is asked for
/// a `CONNECT` to its own address, which lulu's proxy refuses at once, with no
/// network and no lookup, and any bytes back mean it answered.
///
/// A bare "the connect must fail" is not a sound check that a proxy is shut
/// down. On macOS a socket is not made close-on-exec atomically, so a child
/// that another test spawns at that instant can inherit the listener and keep
/// the port open until the child exits. A connect then succeeds, into a
/// backlog nobody accepts from, and nothing ever answers.
async fn proxy_answers(address: &str) -> bool {
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    let connect = tokio::net::TcpStream::connect(address);
    let Ok(Ok(mut stream)) = tokio::time::timeout(Duration::from_millis(500), connect).await else {
        return false;
    };
    let request = format!("CONNECT {address} HTTP/1.1\r\nHost: {address}\r\n\r\n");
    if stream.write_all(request.as_bytes()).await.is_err() {
        return false;
    }
    let mut buffer = [0_u8; 256];
    matches!(
        tokio::time::timeout(Duration::from_millis(500), stream.read(&mut buffer)).await,
        Ok(Ok(read)) if read > 0
    )
}

/// A server whose plugin declares `egress_proxy` is spawned with
/// `--proxy-server=127.0.0.1:<port>` after its own arguments and nothing else
/// changed; two plugins that ask share one proxy; the port is in no file and
/// not in the servers' static transport; `/status` names the proxy while it
/// runs; and `shutdown` closes the port.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_that_asks_is_spawned_with_the_live_proxy_and_two_plugins_share_it() {
    let fixture = Fx::new();
    let one = browser_plugin(
        &fixture,
        "one",
        &json!(["--headless"]),
        Some(json!({"server": "browser"})),
    );
    browser_plugin(
        &fixture,
        "two",
        &json!([]),
        Some(json!({"server": "browser", "arg": "--proxy={proxy}"})),
    );
    // A plugin that does not ask is spawned as it always was.
    browser_plugin(&fixture, "plain", &json!(["--plain"]), None);
    assert!(
        proxy_row(&fixture).is_none(),
        "no proxy runs before a server asks"
    );
    let _bundle = fixture.build(&config());
    fixture.settled();

    let argv_of = |plugin: &'static str| {
        let fixture = &fixture;
        async move { tool_text(fixture, &format!("mcp__{plugin}__browser__argv"), json!({})).await }
    };
    let (one_says, two_says, plain_says) = (
        argv_of("one").await,
        argv_of("two").await,
        argv_of("plain").await,
    );
    let port_of = |text: &str, after: &str| -> String {
        let rest = &text[text.find(after).unwrap() + after.len()..];
        rest.chars()
            .take_while(|ch| ch.is_ascii_digit() || *ch == '.' || *ch == ':')
            .collect()
    };
    let address = port_of(&one_says, "--proxy-server=");
    assert!(address.starts_with("127.0.0.1:"), "{one_says}");
    assert_eq!(
        one_says,
        format!("argv=[\"--headless\", \"--proxy-server={address}\"] HTTPS_PROXY="),
        "its own argument first, the proxy appended, nothing else"
    );
    assert_eq!(
        two_says,
        format!("argv=[\"--proxy={address}\"] HTTPS_PROXY="),
        "the other plugin got the same proxy, in the form it asked for"
    );
    assert_eq!(
        plain_says, "argv=[\"--plain\"] HTTPS_PROXY=",
        "a plugin that did not ask is untouched"
    );
    assert_eq!(
        proxy_row(&fixture).as_deref(),
        Some(format!("egress proxy {address}").as_str())
    );

    // The port is never written into the plugin, and the servers the loader
    // hands over hold only the plugin's own arguments.
    let on_disk = std::fs::read_to_string(one.join("mcp.json")).unwrap();
    assert!(
        !on_disk.contains(&address) && !on_disk.contains("proxy"),
        "{on_disk}"
    );
    let servers = capabilities_core::PluginMcpServers::mcp_servers(&*fixture.plugins, &config());
    let one_server = servers
        .iter()
        .find(|server| server.plugin == "one")
        .unwrap();
    let capabilities_core::PluginMcpTransport::Stdio { args, egress, .. } = &one_server.transport
    else {
        panic!("stdio");
    };
    assert_eq!(args, &["--headless".to_owned()]);
    assert!(egress.is_some());

    // The probe finds a live proxy, or the check after shutdown proves nothing.
    assert!(
        proxy_answers(&address).await,
        "the probe must see the running proxy"
    );
    assert_eq!(
        proxy_row(&fixture).as_deref(),
        Some(format!("egress proxy {address}").as_str()),
        "the probe leaves the proxy as it was"
    );

    fixture
        .plugins
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    assert!(
        !proxy_answers(&address).await,
        "shutdown closes the proxy: nothing serves on its port"
    );
    assert!(proxy_row(&fixture).is_none());
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// The `env` form sets only the variable it names, to the proxy as a URL; the
/// arguments are untouched.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_env_form_sets_the_variable_and_nothing_else() {
    let fixture = Fx::new();
    browser_plugin(
        &fixture,
        "viaenv",
        &json!(["--headless"]),
        Some(json!({"server": "browser", "env": "HTTPS_PROXY"})),
    );
    let _bundle = fixture.build(&config());
    fixture.settled();
    let said = tool_text(&fixture, "mcp__viaenv__browser__argv", json!({})).await;
    assert!(
        said.starts_with("argv=[\"--headless\"] HTTPS_PROXY=http://127.0.0.1:"),
        "{said}"
    );
    fixture
        .plugins
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A server that cannot get the proxy is not spawned without it: after
/// `shutdown` the proxy will not start, and the server's row says why.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_server_is_not_spawned_unguarded_when_the_proxy_cannot_run() {
    let fixture = Fx::new();
    browser_plugin(
        &fixture,
        "late",
        &json!([]),
        Some(json!({"server": "browser"})),
    );
    // The plugins capability is closed before the server first spawns, and
    // MCP is handed its servers with no assembly in between (an assembly
    // binds the plugins capability, which opens it again).
    fixture
        .plugins
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    fixture.mcp.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![fixture.workspace.path().to_path_buf()])
            .with::<dyn capabilities_core::PluginMcpServers>(
                Provided::of(fixture.plugins.as_ref())
                    .take::<dyn capabilities_core::PluginMcpServers>(),
            ),
    );
    fixture.mcp.configure(&config());
    fixture.settled();
    let statuses = fixture.mcp.server_statuses();
    assert_eq!(statuses.len(), 1, "{statuses:?}");
    assert_ne!(statuses[0].status, "ok", "{statuses:?}");
    assert!(
        format!("{statuses:?}").contains("egress proxy cannot run"),
        "{statuses:?}"
    );
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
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
                    "HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\nhello local"
                        .to_owned()
                };
                let _ = stream.write_all(answer.as_bytes()).await;
                let _ = stream.shutdown().await;
            });
        }
    });
    address
}

/// The bad-model run: a "browser" told to open a page on a dev server that
/// redirects to the cloud metadata service. The page it was asked for opens
/// (loopback is allowed by rule); the redirect never connects, and the
/// proxy's reason is the tool result the model reads.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_redirect_to_a_blocked_host_is_refused_and_the_reason_reaches_the_tool_result() {
    let fixture = Fx::new();
    browser_plugin(
        &fixture,
        "chrome",
        &json!([]),
        Some(json!({"server": "browser"})),
    );
    let _bundle = fixture.build(&config());
    fixture.settled();
    let origin = origin_redirecting_to("http://169.254.169.254/latest/meta-data/").await;

    let page = tool_text(
        &fixture,
        "mcp__chrome__browser__fetch",
        json!({"url": format!("http://{origin}/")}),
    )
    .await;
    assert_eq!(page, "200: hello local");

    let hop = tool_text(
        &fixture,
        "mcp__chrome__browser__fetch",
        json!({"url": format!("http://{origin}/hop")}),
    )
    .await;
    assert!(hop.starts_with("refused by the proxy (403): "), "{hop}");
    assert!(
        hop.contains("lulu blocked the connection to 169.254.169.254:80"),
        "{hop}"
    );
    assert!(
        !hop.contains("latest/meta-data"),
        "no path is echoed: {hop}"
    );

    fixture
        .plugins
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    fixture
        .mcp
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A stanza that names a server `mcp.json` lacks, or a remote one, is a
/// finding on the plugin's row and guards nothing; one that cannot be read
/// makes the whole declaration invalid, as any hooks declaration is.
#[test]
fn a_stanza_that_guards_nothing_or_cannot_be_read_is_reported_on_the_row() {
    let fixture = Fx::new();
    browser_plugin(
        &fixture,
        "ghost",
        &json!([]),
        Some(json!({"server": "missing"})),
    );
    browser_plugin(
        &fixture,
        "both",
        &json!([]),
        Some(json!({"server": "browser", "arg": "--p={proxy}", "env": "HTTPS_PROXY"})),
    );
    browser_plugin(
        &fixture,
        "noaddr",
        &json!([]),
        Some(json!({"server": "browser", "arg": "--p"})),
    );
    fixture.plugins.bind_resources(
        &capabilities_core::CapabilityResources::new(None)
            .with_workspace_dirs(vec![fixture.workspace.path().to_path_buf()]),
    );
    fixture.plugins.configure(&config());
    let found = fixture.plugins.found();
    let plugin = |name: &str| {
        found
            .iter()
            .find(|entry| entry.name == name)
            .and_then(|entry| entry.plugin())
            .unwrap_or_else(|| panic!("{name} loaded"))
    };
    let ghost = plugin("ghost");
    assert!(
        ghost
            .findings
            .iter()
            .any(|finding| finding.rung == Rung::Skipped
                && finding.component == Component::Hooks
                && finding.message.contains("egress_proxy")
                && finding.message.contains("\"missing\"")),
        "{:?}",
        ghost.findings
    );
    for name in ["both", "noaddr"] {
        let refused = plugin(name);
        assert!(
            refused
                .findings
                .iter()
                .any(|finding| finding.rung == Rung::TypeInvalid
                    && finding.component == Component::Hooks
                    && finding.message.contains("egress_proxy is refused")),
            "{name}: {:?}",
            refused.findings
        );
        // The refused declaration may have asked for the proxy: none of the
        // plugin's servers is handed over to start unguarded.
        assert!(refused.mcp_servers.is_empty(), "{name}: no server");
        assert!(
            refused
                .findings
                .iter()
                .any(|finding| finding.rung == Rung::TypeInvalid
                    && finding.component == Component::Mcp),
            "{name}: {:?}",
            refused.findings
        );
    }
    // A stanza that guards nothing (it names a server mcp.json lacks) cannot
    // say which server it meant: none of the plugin's servers starts.
    assert!(ghost.mcp_servers.is_empty(), "ghost starts no server");
    assert!(
        ghost
            .findings
            .iter()
            .any(|finding| finding.rung == Rung::TypeInvalid && finding.component == Component::Mcp),
        "{:?}",
        ghost.findings
    );
}
