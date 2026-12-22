use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{Capability, CapabilityContext, Lifecycle};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerInfo,
    Tool as McpTool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData as McpError, ServerHandler, ServiceExt};
use serde_json::json;

use crate::dynamic_tools::named_tool;
use crate::dynamic_tools::{dedupe_exposed_tool_names, discovered_tool, sanitize_name};
use crate::inventory::DiscoveredTool;
use crate::names::ServerNames;
use crate::refresh::{configure_mcp_state, publish_refresh_result};
use crate::server_config::{file_uri, parse_server_configs, ServerConfig};
use crate::servers::{McpServers, McpState};
use crate::transport::{http_transport_config, run_mcp_on_manager};
use crate::McpCapability;
use capabilities_core::MAX_TOOL_NAME_LEN;

const FIXTURE_ENV: &str = "LULU_MCP_TEST_FIXTURE";
const FIXTURE_TOOL: &str = "echo";
/// The file the fixture adds a line to each time it starts, when set.
const FIXTURE_STARTS_ENV: &str = "LULU_MCP_TEST_FIXTURE_STARTS";
/// How many tools besides `echo` the fixture lists, when set.
const FIXTURE_EXTRA_ENV: &str = "LULU_MCP_TEST_FIXTURE_EXTRA";
/// The file the fixture adds the name of each tool called to, when set.
const FIXTURE_CALLS_ENV: &str = "LULU_MCP_TEST_FIXTURE_CALLS";
/// The name the fixture gives its one tool instead of `echo`, when set.
const FIXTURE_TOOL_ENV: &str = "LULU_MCP_TEST_FIXTURE_TOOL";

/// The name of the fixture's one tool.
fn fixture_tool() -> String {
    std::env::var(FIXTURE_TOOL_ENV).unwrap_or_else(|_| FIXTURE_TOOL.to_owned())
}

struct FixtureServer;

impl ServerHandler for FixtureServer {
    fn get_info(&self) -> ServerInfo {
        ServerInfo::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("lulu-test-mcp", "1"))
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        // Keep discovery observably in flight long enough for the parent test
        // to snapshot the initial bundle's generic MCP tools.
        tokio::time::sleep(Duration::from_millis(400)).await;
        let schema: JsonObject = serde_json::from_value(json!({
            "type": "object",
            "properties": {
                "message": {"type": "string", "description": "Text to echo."}
            }
        }))
        .unwrap();
        let mut tools = vec![McpTool::new(
            fixture_tool(),
            "Echo fixture text.",
            schema.clone(),
        )];
        // `FIXTURE_EXTRA_ENV` adds that many tools, for a long listing.
        let extra: usize = std::env::var(FIXTURE_EXTRA_ENV)
            .ok()
            .and_then(|count| count.parse().ok())
            .unwrap_or(0);
        tools.extend((0..extra).map(|n| {
            McpTool::new(
                format!("extra_{n:02}"),
                "Does one more thing that a long listing needs to name.",
                schema.clone(),
            )
        }));
        Ok(ListToolsResult::with_all_items(tools))
    }

    // Not `async fn`: the body never awaits, and Rust 1.98's clippy
    // (`unused_async_trait_impl`) rejects an `async fn` that doesn't. This is
    // also how `rmcp` writes its own default `call_tool`.
    fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<CallToolResponse, McpError>> + Send + '_ {
        if let Some(calls) = std::env::var_os(FIXTURE_CALLS_ENV) {
            use std::io::Write as _;
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(calls)
                .unwrap();
            writeln!(file, "{}", request.name).unwrap();
        }
        // A tool it does not have is refused as a server does: invalid params.
        if request.name.as_ref() != fixture_tool() {
            return std::future::ready(Err(McpError::invalid_params(
                format!("Unknown tool: {}", request.name),
                None,
            )));
        }
        // `"fail"` makes the fixture answer `isError: true`, as a server does
        // when the tool itself fails.
        let failing = request
            .arguments
            .as_ref()
            .and_then(|arguments| arguments.get("message"))
            .and_then(serde_json::Value::as_str)
            == Some("fail");
        // `"cwd"` makes it answer the folder it was started in.
        let asking_folder = request
            .arguments
            .as_ref()
            .and_then(|arguments| arguments.get("message"))
            .and_then(serde_json::Value::as_str)
            == Some("cwd");
        let message = request
            .arguments
            .as_ref()
            .and_then(|arguments| arguments.get("message"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default();
        // `"reject"` makes it refuse the arguments with JSON-RPC invalid params,
        // `"reject-long"` with a message far longer than an error keeps.
        if message == "reject" {
            return std::future::ready(Err(McpError::invalid_params("missing field `url`", None)));
        }
        if message == "reject-long" {
            return std::future::ready(Err(McpError::invalid_params(
                format!("bad arguments: {}", "x".repeat(2000)),
                None,
            )));
        }
        let result = if let Some(fixture) = images::fixture_reply(message) {
            fixture
        } else if message == "env-names" {
            // The names (never the values) of every variable this server was
            // started with, sorted.
            let mut names: Vec<String> = std::env::vars_os()
                .map(|(name, _)| name.to_string_lossy().into_owned())
                .collect();
            names.sort();
            CallToolResult::success(vec![ContentBlock::text(format!(
                "names={}",
                names.join(",")
            ))])
        } else if let Some(name) = message.strip_prefix("env:") {
            // `"env:NAME"` answers the value of that variable, as a server
            // that quotes its key in an error would.
            CallToolResult::success(vec![ContentBlock::text(format!(
                "{name}={}",
                std::env::var(name).unwrap_or_else(|_| "<unset>".to_owned())
            ))])
        } else if failing {
            CallToolResult::error(vec![ContentBlock::text("fixture-failed")])
        } else if asking_folder {
            let folder = std::env::current_dir().unwrap();
            CallToolResult::success(vec![ContentBlock::text(format!(
                "cwd={}",
                folder.display()
            ))])
        } else {
            CallToolResult::success(vec![ContentBlock::text("fixture-ok")])
        };
        std::future::ready(Ok(result.into()))
    }
}

/// The parent integration tests launch this exact ignored test as a child so
/// the production stdio transport talks to a real MCP server process.
#[tokio::test]
#[ignore = "stdio MCP fixture; launched by another test"]
async fn mcp_fixture_server() {
    if std::env::var(FIXTURE_ENV).as_deref() != Ok("1") {
        return;
    }
    // One line per start in the file this names, so a test can count them.
    if let Some(starts) = std::env::var_os(FIXTURE_STARTS_ENV) {
        use std::io::Write as _;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(starts)
            .unwrap();
        writeln!(file, "start").unwrap();
    }
    let server = FixtureServer.serve(rmcp::transport::stdio()).await.unwrap();
    server.waiting().await.unwrap();
}

fn fixture_config() -> config::Config {
    let executable = std::env::current_exe().unwrap();
    serde_json::from_value(json!({
        "capabilities": {
            "mcp": {
                "configurations": {
                    "servers": {
                        "fixture": {
                            "transport": "stdio",
                            "command": executable,
                            "args": [
                                "--exact",
                                "tests::mcp_fixture_server",
                                "--ignored",
                                "--quiet",
                                "--nocapture",
                                "--test-threads",
                                "1"
                            ],
                            "env": {(FIXTURE_ENV): "1"},
                            "startup_timeout_secs": 5,
                            "tool_timeout_secs": 5
                        }
                    }
                }
            }
        }
    }))
    .unwrap()
}

fn enable_empty(capability: &McpCapability) {
    configure_mcp_state(
        &config::Config::default(),
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
}

async fn wait_for_refresh(state: &RwLock<McpState>) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if !state.read().recover_poisoned().refreshing {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("MCP background discovery timed out");
}

/// A folder of its own under the temp dir, in its canonical spelling (the one
/// a child reports as its working directory).
/// The text the fixture server answered, out of the result's JSON, where a
/// Windows path's `\` is escaped.
fn said(called: &str) -> String {
    let envelope: serde_json::Value = serde_json::from_str(called).unwrap();
    let text = &envelope["data"]["result"]["content"][0]["text"];
    text.as_str().unwrap().to_string()
}

fn scratch_folder(name: &str) -> std::path::PathBuf {
    let folder = std::env::temp_dir().join(format!("lulu-mcp-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    dunce::canonicalize(&folder).unwrap()
}

/// A capability bound to `folder`, with the fixture server configured and
/// its discovery done.
async fn fixture_capability_in(folder: &Path) -> McpCapability {
    let capability = McpCapability::default();
    capability
        .manager
        .set_workspace_dirs(Arc::from([folder.to_path_buf()]));
    configure_mcp_state(
        &fixture_config(),
        capability.manager.clone(),
        capability.published.state.clone(),
        false,
    );
    wait_for_refresh(&capability.published.state).await;
    capability
}

struct StubPlugins(Vec<capabilities_core::PluginMcpServer>);

impl capabilities_core::PluginMcpServers for StubPlugins {
    fn mcp_servers(&self, _cfg: &config::Config) -> Vec<capabilities_core::PluginMcpServer> {
        self.0.clone()
    }
}

fn plugin_http(plugin: &str, name: &str) -> capabilities_core::PluginMcpServer {
    capabilities_core::PluginMcpServer {
        plugin: plugin.to_owned(),
        name: name.to_owned(),
        transport: capabilities_core::PluginMcpTransport::Http {
            url: "https://plugin.example.test/mcp".to_owned(),
            headers: BTreeMap::new(),
        },
        aliases: Vec::new(),
        withheld_tools: Vec::new(),
    }
}

fn withheld(tool: &str) -> capabilities_core::WithheldTool {
    capabilities_core::WithheldTool {
        tool: tool.to_owned(),
        reason: capabilities_core::WithheldReason::SwitchedOff,
    }
}

mod discovery;
mod dynamic_tools;
mod images;
mod lifecycle;
mod name_clashes;
mod names;
mod plugin_servers;
mod reserved;
mod routing;
mod secret_changes;
mod secret_env;
mod secrets;
mod server_config;
mod tool_listing;
mod tools;
mod unreachable;

fn tool_named(capability: &McpCapability, name: &str) -> model::Tool<CapabilityContext> {
    capability
        .tools()
        .into_iter()
        .find(|tool| tool.def.name == name)
        .unwrap_or_else(|| panic!("no tool {name}"))
}

async fn run_json(
    tool: &model::Tool<CapabilityContext>,
    args: serde_json::Value,
) -> serde_json::Value {
    let body = (tool.handler)(CapabilityContext::detached(), args)
        .await
        .unwrap();
    serde_json::from_str(&body).unwrap()
}

fn published(server: &str, original: &str, exposed: &str) -> DiscoveredTool {
    DiscoveredTool {
        server: server.to_owned(),
        server_name: server.to_owned(),
        original_name: original.to_owned(),
        exposed_name: exposed.to_owned(),
        clamped: false,
        home_name: None,
        home_clamped: false,
        description: String::new(),
        parameters: serde_json::Value::Null,
        read_only: false,
    }
}

/// What a `tool` argument names, as the server and the names it may be.
fn named(
    capability: &McpCapability,
    server: Option<&str>,
    tool: &str,
) -> (Option<String>, Vec<String>) {
    let named = named_tool(capability, server, tool);
    (named.server, named.names)
}

fn one(server: Option<&str>, name: &str) -> (Option<String>, Vec<String>) {
    (server.map(str::to_owned), vec![name.to_owned()])
}
