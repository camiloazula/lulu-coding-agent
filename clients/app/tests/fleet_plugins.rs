//! Two sessions on one folder share its plugins (`fleet.rs`, "Plugins"): a
//! plugin whose MCP server asks for lulu's egress proxy keeps one server and
//! one proxy while either session's agent rebuilds.
//!
//! Before the folder's agents shared the plugins capability, each agent's
//! own handed the folder's one MCP capability that server with its own proxy,
//! so every rebuild of one session restarted the server the other ran on (a
//! browser plugin's Chrome).
//!
//! The plugin's server is this very program: started with `serve` it speaks
//! the MCP stdio transport by hand (a hard link to it is the plugin's
//! `bin/server`), and otherwise it runs the test. Nothing here reads or
//! writes the developer's own folders: the Lulu home, the storage and the
//! workspace are temporary folders.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    reason = "a test: a failed step fails it loudly; as the plugin's server it answers on stdout"
)]
use std::io::{BufRead, Write};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent::capabilities_core::{Capability, CapabilityContext};
use agent::{AgentOp, Config, StorageDirs};
use lulu_app::bridge::Bridge;
use lulu_app::fleet::{Fleet, Started};
use lulu_app::settings::Saver;
use serde_json::{json, Value};

const SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";
const MCP_SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json";
/// The tool the plugin's server lists, under the name MCP gives it.
const ARGV: &str = "mcp__pages__argv";
const LIMIT: Duration = Duration::from_mins(2);

fn main() {
    // First, as in the app's own `main` (`docs/design/sandbox.md`).
    lulu_sdk::capabilities::io::sandbox::enter();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("serve") {
        serve(&args);
        return;
    }
    if cfg!(unix) {
        rebuilding_one_session_leaves_the_others_plugin_server_and_proxy_alone();
        println!("fleet_plugins: ok");
    } else {
        println!("fleet_plugins: skipped; the plugin's server is a unix process here");
    }
}

/// The plugin's stdio MCP server: it writes its pid into the data folder it
/// is given, and its one tool, `argv`, says the arguments it was started
/// with (lulu appends the proxy's address to them).
fn serve(args: &[String]) {
    if let Some(data) = args.get(1) {
        std::fs::write(Path::new(data).join("pid"), std::process::id().to_string()).unwrap();
    }
    let mut out = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let Ok(line) = line else { break };
        let Ok(request) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let Some(id) = request.get("id").cloned() else {
            continue;
        };
        let result = match request.get("method").and_then(Value::as_str) {
            Some("initialize") => json!({
                "protocolVersion": request["params"]["protocolVersion"],
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "lulu-fleet-test", "version": "1"}
            }),
            Some("tools/list") => json!({"tools": [{
                "name": "argv",
                "description": "Say the arguments the server was started with.",
                "inputSchema": {"type": "object", "properties": {}}
            }]}),
            Some("tools/call") => json!({"content": [{
                "type": "text",
                "text": format!("{:?}", &args[2..])
            }]}),
            _ => json!({}),
        };
        let reply = json!({"jsonrpc": "2.0", "id": id, "result": result});
        if writeln!(out, "{reply}").and_then(|()| out.flush()).is_err() {
            break;
        }
    }
}

/// A global plugin in `storage` whose server is this program and asks for
/// the egress proxy.
fn guarded_plugin(storage: &Path) {
    let dir = storage.join("plugins/pages");
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        json!({"$schema": SCHEMA, "name": "pages"}).to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("mcp.json"),
        json!({"$schema": MCP_SCHEMA, "mcpServers": {"pages": {
            "type": "stdio", "command": "./bin/server", "args": ["serve", "${PLUGIN_DATA}"]
        }}})
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        json!({"protocol": 1, "egress_proxy": {"server": "pages"}}).to_string(),
    )
    .unwrap();
    // A link, not a copy: the test binary is large. The folder is under the
    // same `target`, so on the same volume; a copy is the fallback all the
    // same.
    let me = std::env::current_exe().unwrap();
    let server = dir.join("bin/server");
    if std::fs::hard_link(&me, &server).is_err() {
        std::fs::copy(&me, &server).unwrap();
    }
}

/// The config the agents start from: a model nobody answers (no turn runs).
fn config_at(dir: &Path) -> Config {
    let file = dir.join("config.yaml");
    std::fs::write(
        &file,
        "model: {provider: openai, id: fake}\n\
         providers: {openai: {base_url: 'http://127.0.0.1:9/v1', models: {}}}\n",
    )
    .unwrap();
    agent::config::load_config_files(&file, None).unwrap()
}

/// Whether process `pid` is alive (`kill -0`).
fn alive(pid: &str) -> bool {
    std::process::Command::new("kill")
        .args(["-0", pid])
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// Wait until `ready` holds, for `limit` at most.
fn wait_for(limit: Duration, what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + limit;
    while !ready() {
        assert!(Instant::now() < deadline, "never happened: {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The pid the plugin's server wrote, once it wrote one.
fn pid_in(data: &Path) -> Option<String> {
    std::fs::read_to_string(data.join("pid"))
        .ok()
        .map(|pid| pid.trim().to_owned())
        .filter(|pid| !pid.is_empty())
}

/// The proxy address in a server's `argv` answer.
fn proxy_in(argv: &str) -> String {
    let after = "--proxy-server=";
    let rest = &argv[argv
        .find(after)
        .unwrap_or_else(|| panic!("no proxy in {argv}"))
        + after.len()..];
    rest.chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == '.' || *ch == ':')
        .collect()
}

/// Whether something serves HTTP proxy requests on `address`: it is asked for
/// a `CONNECT` to its own address, which lulu's proxy refuses at once, with no
/// network and no lookup, and any bytes back mean it answered.
///
/// A bare "the connect must fail" is not a sound check that a proxy is shut
/// down. On macOS a socket is not made close-on-exec atomically, so a child
/// spawned at that instant can inherit the listener and keep the port open
/// until the child exits. A connect then succeeds, into a backlog nobody
/// accepts from, and nothing ever answers.
fn proxy_answers(address: &str) -> bool {
    use std::io::Read as _;
    let Ok(target) = address.parse() else {
        return false;
    };
    let Ok(mut stream) = std::net::TcpStream::connect_timeout(&target, Duration::from_millis(500))
    else {
        return false;
    };
    let request = format!("CONNECT {address} HTTP/1.1\r\nHost: {address}\r\n\r\n");
    if stream.write_all(request.as_bytes()).is_err()
        || stream
            .set_read_timeout(Some(Duration::from_millis(500)))
            .is_err()
    {
        return false;
    }
    let mut buffer = [0_u8; 256];
    matches!(stream.read(&mut buffer), Ok(read) if read > 0)
}

/// The `plugins` row of `/status` an agent shows for its proxy.
fn proxy_row(bridge: &Bridge, started: &Started) -> String {
    let op_tx = started.op_tx.clone();
    let report = bridge
        .block_on_for(LIMIT, async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::StatusSnapshot {
                    session_id: String::new(),
                    reply,
                })
                .await
                .unwrap();
            answer.await.unwrap()
        })
        .unwrap();
    report
        .capabilities
        .into_iter()
        .find(|row| row.field == "plugins" && row.value.starts_with("egress proxy "))
        .map_or_else(|| panic!("no egress proxy row"), |row| row.value)
}

fn rebuilding_one_session_leaves_the_others_plugin_server_and_proxy_alone() {
    // Under the build's `target`, so on the test binary's volume (the
    // plugin's server is a hard link to it), and not beside it in `deps`:
    // on Linux the server's sandbox lists the folders beside the hidden Lulu
    // home, and `deps` holds more entries than a sandbox lists.
    let here = tempfile::tempdir_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let home = here.path().join("home");
    let folder = here.path().join("work");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    StorageDirs::set_lulu_home_override(&home).expect("nothing picked a Lulu home first");
    let storage = StorageDirs::at(&home);
    guarded_plugin(&home);
    let data = home.join("plugins/data/pages");

    let bridge = Bridge::new().unwrap();
    let config = config_at(&home);
    let fleet = fleet_at(&home, &config, storage, &folder);
    let start = || {
        let (fleet, folder) = (fleet.clone(), folder.clone());
        bridge
            .block_on_for(LIMIT, async move { fleet.start(folder).await })
            .unwrap()
            .unwrap()
    };
    let (one, two) = (start(), start());
    let key = lulu_app::directory::resolve(&folder);
    assert!(
        Arc::ptr_eq(&fleet.plugins_for(&key), &fleet.plugins_for(&key)),
        "the folder's sessions share one plugins capability"
    );
    let mcp = fleet.mcp_for(&key);
    wait_for(Duration::from_secs(30), "the plugin's server is up", || {
        settled(&mcp)
    });
    wait_for(Duration::from_secs(10), "the server wrote its pid", || {
        pid_in(&data).is_some()
    });
    let pid = pid_in(&data).unwrap();
    let address = proxy_in(&argv(&bridge, &mcp));
    assert!(address.starts_with("127.0.0.1:"), "{address}");
    let row = format!("egress proxy {address}");
    assert_eq!(proxy_row(&bridge, &one), row, "the first session's proxy");
    assert_eq!(
        proxy_row(&bridge, &two),
        row,
        "the second's is the same one"
    );

    rebuild(&bridge, &one, config);
    // A restart would stop the server and start another in the background:
    // give it the time it would take.
    std::thread::sleep(Duration::from_secs(1));
    wait_for(Duration::from_secs(30), "the servers settle", || {
        settled(&mcp)
    });
    assert!(alive(&pid), "the second session's plugin server still runs");
    assert_eq!(
        pid_in(&data).as_deref(),
        Some(pid.as_str()),
        "and no other started"
    );
    assert_eq!(proxy_in(&argv(&bridge, &mcp)), address, "on the same proxy");
    assert_eq!(proxy_row(&bridge, &one), row);
    assert_eq!(proxy_row(&bridge, &two), row);

    quitting_ends_the_server_and_its_proxy(&bridge, &fleet, &pid, &address);
    drop((one, two));
}

/// The folder's fleet, its saver writing beside the home's config.
fn fleet_at(home: &Path, cfg: &Config, storage: StorageDirs, folder: &Path) -> Fleet {
    let saver = Arc::new(Saver::new(
        cfg.clone(),
        cfg.clone(),
        agent::config_writer::ConfigWriter::new(home.join("saved.yaml")),
    ));
    Fleet::new(
        Arc::new(capability_memory::MemoryCapability::in_storage(&storage)),
        capability_mcp::McpCapability::shared(),
        saver,
        storage,
        folder,
    )
}

/// The folder's MCP servers are past discovering, the plugin's tool listed.
fn settled(mcp: &capability_mcp::McpCapability) -> bool {
    let statuses = mcp.server_statuses();
    !statuses.is_empty()
        && statuses.iter().all(|server| server.status != "discovering")
        && mcp.tools().iter().any(|tool| tool.def.name == ARGV)
}

/// What the plugin's tool says its server was started with.
fn argv(bridge: &Bridge, mcp: &capability_mcp::McpCapability) -> String {
    let tool = mcp
        .tools()
        .into_iter()
        .find(|tool| tool.def.name == ARGV)
        .expect("the plugin's tool");
    let text = bridge
        .block_on_for(LIMIT, async move {
            (tool.handler)(CapabilityContext::detached(), json!({})).await
        })
        .unwrap()
        .unwrap();
    let reply: Value = serde_json::from_str(&text).unwrap();
    reply["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("no text in {reply}"))
        .to_owned()
}

/// Rebuilds the agent of `one`, as a config change rebuilds it.
fn rebuild(bridge: &Bridge, one: &Started, cfg: Config) {
    // The first session's agent rebuilds, as a config change rebuilds it.
    let op_tx = one.op_tx.clone();
    let rebuilt = bridge
        .block_on_for(LIMIT, async move {
            let (reply, answer) = tokio::sync::oneshot::channel();
            op_tx
                .send(AgentOp::ReloadConfig {
                    cfg,
                    renames: Vec::new(),
                    session_id: String::new(),
                    reply,
                })
                .await
                .unwrap();
            answer.await.unwrap()
        })
        .unwrap();
    assert!(rebuilt.is_ok(), "the rebuild: {rebuilt:?}");
}

/// Quitting ends the server and the proxy.
fn quitting_ends_the_server_and_its_proxy(
    bridge: &Bridge,
    fleet: &Fleet,
    pid: &str,
    address: &str,
) {
    // Quitting ends the server and the proxy. The probe first finds the live one.
    assert!(
        proxy_answers(address),
        "the probe must see the running proxy"
    );
    let all = fleet.clone();
    bridge
        .block_on_for(LIMIT, async move { all.shutdown().await })
        .unwrap();
    wait_for(Duration::from_secs(10), "the server ends at quit", || {
        !alive(pid)
    });
    assert!(
        !proxy_answers(address),
        "the proxy is closed at quit: nothing serves on its port"
    );
}
