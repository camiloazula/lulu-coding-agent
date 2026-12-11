#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock};
use std::time::{Duration, Instant};

use capabilities_core::{Capability, CapabilityContext};
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    JsonObject, ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerInfo,
    Tool as McpTool,
};
use rmcp::service::{RequestContext, RoleServer};
use rmcp::{ErrorData as McpError, ServerHandler, ServiceExt};
use serde_json::json;

use crate::dynamic_tools::{dedupe_exposed_tool_names, discovered_tool, sanitize_name};
use crate::manager::{configure_mcp_state, publish_refresh_result, McpManager, McpState};
use crate::names::ServerNames;
use crate::server_config::{file_uri, parse_server_configs};
use crate::transport::{http_transport_config, run_mcp_on_manager};
use crate::{DiscoveredTool, McpCapability, ServerConfig, MAX_TOOL_NAME_LEN};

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
        capability.state.clone(),
        false,
    );
}

async fn wait_for_refresh(state: &RwLock<McpState>) {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if !state
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .refreshing
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("MCP background discovery timed out");
}

/// The provider tool-name constraint, mirrored for test assertions.
fn is_valid_tool_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_TOOL_NAME_LEN
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
}

#[test]
fn parses_stdio_and_http_servers() {
    let cfg: config::Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        fs:
          transport: stdio
          command: npx
          args:
            - -y
            - '@modelcontextprotocol/server-filesystem'
          env_from:
            TOKEN: MCP_TOKEN
        docs:
          transport: http
          url: https://mcp.example.test/mcp
          bearer_token_env: DOCS_MCP_TOKEN
",
    )
    .unwrap();
    let parsed = parse_server_configs(&cfg);
    assert_eq!(parsed.len(), 2);
    assert!(matches!(parsed["fs"], ServerConfig::Stdio { .. }));
    assert!(matches!(parsed["docs"], ServerConfig::Http { .. }));
}

/// A server in a log line or a failed assertion says its names, not the token,
/// header value or `env` value a person gave it.
#[test]
fn a_servers_debug_never_prints_a_token_a_header_value_or_an_env_value() {
    let cfg: config::Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        gateway:
          transport: http
          url: http://127.0.0.1:7341
          bearer_token: tok-SECRET-1
          headers:
            X-Api-Key: hdr-SECRET-2
        local:
          transport: stdio
          command: serve
          env:
            API_KEY: env-SECRET-3
",
    )
    .unwrap();
    let parsed = parse_server_configs(&cfg);
    let shown = format!("{:?} {:#?}", parsed["gateway"], parsed["local"]);
    for secret in ["tok-SECRET-1", "hdr-SECRET-2", "env-SECRET-3"] {
        assert!(!shown.contains(secret), "{secret} in {shown}");
    }
    for kept in [
        "Http",
        "Stdio",
        "X-Api-Key",
        "API_KEY",
        "[redacted]",
        "serve",
    ] {
        assert!(shown.contains(kept), "{kept} missing from {shown}");
    }
}

#[test]
fn an_http_server_takes_a_bearer_token_value() {
    let cfg: config::Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        gateway:
          transport: http
          url: http://127.0.0.1:7341
          bearer_token: coco_secret
",
    )
    .unwrap();
    let parsed = parse_server_configs(&cfg);
    assert!(matches!(
        &parsed["gateway"],
        ServerConfig::Http { bearer_token: Some(token), bearer_token_env: None, .. }
            if token == "coco_secret"
    ));
}

fn config_for(
    bearer_token: Option<&str>,
    bearer_token_env: Option<&str>,
    headers_from: &[(&str, &str)],
    env: &'static [(&'static str, &'static str)],
) -> Result<Option<String>, String> {
    let headers_from = headers_from
        .iter()
        .map(|(key, source)| ((*key).to_string(), (*source).to_string()))
        .collect();
    http_transport_config(
        "http://127.0.0.1:7341",
        bearer_token,
        bearer_token_env,
        &BTreeMap::new(),
        &headers_from,
        |name| {
            env.iter()
                .find(|(key, _)| *key == name)
                .map(|(_, value)| (*value).to_string())
        },
    )
    .map(|config| config.auth_header)
}

#[test]
fn the_bearer_token_value_is_sent_as_the_authorization_header() {
    assert_eq!(
        config_for(Some("coco_secret"), None, &[], &[]),
        Ok(Some("coco_secret".to_string()))
    );
}

#[test]
fn the_bearer_token_value_wins_over_its_env_var() {
    assert_eq!(
        config_for(
            Some("from-config"),
            Some("TOKEN_VAR"),
            &[],
            &[("TOKEN_VAR", "from-env")]
        ),
        Ok(Some("from-config".to_string()))
    );
}

#[test]
fn an_empty_bearer_token_value_falls_back_to_its_env_var() {
    assert_eq!(
        config_for(
            Some(""),
            Some("TOKEN_VAR"),
            &[],
            &[("TOKEN_VAR", "from-env")]
        ),
        Ok(Some("from-env".to_string()))
    );
}

#[test]
fn the_bearer_token_env_var_is_read_when_there_is_no_value() {
    assert_eq!(
        config_for(None, Some("TOKEN_VAR"), &[], &[("TOKEN_VAR", "from-env")]),
        Ok(Some("from-env".to_string()))
    );
}

#[test]
fn no_token_sends_no_authorization_header() {
    assert_eq!(config_for(None, None, &[], &[]), Ok(None));
}

#[test]
fn an_unset_bearer_token_env_var_fails_the_connect_and_names_it() {
    assert_eq!(
        config_for(None, Some("TOKEN_VAR"), &[], &[]),
        Err("bearer token env `TOKEN_VAR` is not set".to_string())
    );
}

#[test]
fn an_unset_headers_from_env_var_fails_the_connect_and_names_it() {
    assert_eq!(
        config_for(None, None, &[("X-Api-Key", "KEY_VAR")], &[]),
        Err("header `X-Api-Key` env `KEY_VAR` is not set".to_string())
    );
    assert!(config_for(None, None, &[("X-Api-Key", "KEY_VAR")], &[("KEY_VAR", "k")]).is_ok());
}

/// A config saved before the editor refused them can hold a token where a
/// variable's name goes; the message about it never repeats it.
#[test]
fn a_token_where_a_variable_name_goes_is_never_repeated() {
    let token = "coco_Zk3-9f0a1b2c3d4e5f60718293a4b5c6d7e8f90a1b2c3d4e5f60718293a4b5c6d";
    let said = config_for(None, Some(token), &[], &[]).unwrap_err();
    assert_eq!(
        said,
        "bearer token env is not an environment variable name; put the token in Bearer token"
    );
    assert!(!said.contains(token) && !said.contains("coco_"));

    let said = config_for(None, None, &[("X-Api-Key", token)], &[]).unwrap_err();
    assert_eq!(
        said,
        "header `X-Api-Key` env is not an environment variable name"
    );
    assert!(!said.contains(token));

    // A token-like name that is a valid variable name is a name, and said.
    assert_eq!(
        config_for(None, Some("coco_abc123"), &[], &[]).unwrap_err(),
        "bearer token env `coco_abc123` is not set"
    );
}

/// The unset variable reaches the server's status, in place of the bare
/// "Auth required" the server answers a request with no credentials.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unset_bearer_token_env_var_shows_in_the_servers_status() {
    let cfg: config::Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        gateway:
          transport: http
          url: http://127.0.0.1:1
          bearer_token_env: LULU_TEST_MCP_TOKEN_THAT_IS_NEVER_SET
",
    )
    .unwrap();
    let capability = McpCapability::default();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;
    let statuses = capability.server_statuses();
    assert_eq!(
        statuses[0].status,
        "error: bearer token env `LULU_TEST_MCP_TOKEN_THAT_IS_NEVER_SET` is not set"
    );
    assert!(!statuses[0].connected);
}

/// What the server sees on the wire: the token goes out once, as
/// `Authorization: Bearer <token>`, with no second `Bearer` in front.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_bearer_token_value_reaches_the_server_as_an_authorization_header() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(std::sync::Mutex::new(String::new()));
    let seen_by_server = Arc::clone(&seen);
    // The server says when the header arrives: the test waits for that, not
    // for discovery to give up on the 401, whose pace is the client's.
    let arrived = Arc::new(tokio::sync::Notify::new());
    let arrived_at_server = Arc::clone(&arrived);
    tokio::spawn(async move {
        loop {
            let Ok((mut stream, _)) = listener.accept().await else {
                return;
            };
            let mut buf = vec![0u8; 8192];
            let read = stream.read(&mut buf).await.unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..read]).to_lowercase();
            if request.contains("authorization:") {
                *seen_by_server.lock().unwrap() = request;
                arrived_at_server.notify_one();
            }
            let _ = stream
                .write_all(
                    b"HTTP/1.1 401 Unauthorized\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
                )
                .await;
        }
    });
    let cfg: config::Config = serde_yaml::from_str(&format!(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        gateway:
          transport: http
          url: {url}
          bearer_token: coco_secret
"
    ))
    .unwrap();
    let capability = McpCapability::default();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    tokio::time::timeout(Duration::from_secs(30), arrived.notified())
        .await
        .expect("the server saw no Authorization header");
    let request = seen.lock().unwrap().clone();
    assert!(
        request.contains("authorization: bearer coco_secret\r\n"),
        "the request carried: {request}"
    );
}

#[test]
fn disabled_mcp_config_exposes_no_servers() {
    let cfg: config::Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    enabled: false
    configurations:
      servers:
        fs:
          transport: stdio
          command: npx
",
    )
    .unwrap();

    assert!(parse_server_configs(&cfg).is_empty());
}

#[tokio::test]
async fn reload_global_propagates_config_load_errors() {
    let capability = McpCapability::default();
    enable_empty(&capability);
    let error = capability
        .reload_global_with(config::Config::default(), || {
            Err("invalid global config".to_string())
        })
        .await
        .unwrap_err();

    assert_eq!(error, "invalid global config");
}

/// With no server configured the seven `mcp_*` management tools can only say
/// "nothing configured": they leave the tool list and the discovery note, and
/// stay loadable. With a server only `mcp_list_tools` and `mcp_call_tool` stay
/// advertised; the other five are deferred but named, on one line.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn management_tools_are_hidden_with_no_server_and_two_are_advertised_with_one() {
    let none = McpCapability::default();
    enable_empty(&none);
    let tools = none.tools();
    assert_eq!(tools.len(), 7, "the seven management tools");
    for tool in &tools {
        assert!(tool.def.deferred, "{} is deferred", tool.def.name);
        assert!(tool.def.unlisted, "{} is unlisted", tool.def.name);
        assert_eq!(tool.def.group, None, "{} has no shared line", tool.def.name);
    }

    // With a server, the two a task starts from are advertised; the other
    // five are deferred, named in the discovery note, and share one line.
    let some = McpCapability::default();
    configure_mcp_state(
        &fixture_config(),
        some.manager.clone(),
        some.state.clone(),
        false,
    );
    let tools = some.tools();
    assert_eq!(tools.len(), 7);
    for tool in &tools {
        let name = tool.def.name.as_str();
        assert!(!tool.def.unlisted, "{name} is listed");
        if matches!(name, "mcp_list_tools" | "mcp_call_tool") {
            assert!(!tool.def.deferred, "{name} is advertised");
            assert_eq!(tool.def.group, None, "{name}");
        } else {
            assert!(tool.def.deferred, "{name} is deferred");
            assert_eq!(
                tool.def.group,
                Some("MCP server status, resources and prompt templates"),
                "{name}"
            );
        }
    }
    let deferred: Vec<&str> = tools
        .iter()
        .filter(|tool| tool.def.deferred)
        .map(|tool| tool.def.name.as_str())
        .collect();
    assert_eq!(
        deferred,
        [
            "mcp_list_servers",
            "mcp_list_resources",
            "mcp_read_resource",
            "mcp_list_prompts",
            "mcp_get_prompt"
        ]
    );
    some.shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn startup_discovery_is_non_blocking_and_initial_generic_tools_remain_live() {
    let capability = McpCapability::default();
    let cfg = fixture_config();

    let started = Instant::now();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    assert!(
        started.elapsed() < Duration::from_millis(200),
        "configure waited for MCP discovery: {:?}",
        started.elapsed()
    );

    // This is the same snapshot agent assembly takes. Background discovery
    // cannot mutate that vector, so startup intentionally relies on the live
    // generic tools until an explicit reload/rebuild adopts deferred wrappers.
    let initial_tools = capability.tools();
    assert!(initial_tools
        .iter()
        .any(|tool| tool.def.name == "mcp_list_tools"));
    assert!(initial_tools
        .iter()
        .any(|tool| tool.def.name == "mcp_call_tool"));
    assert!(!initial_tools
        .iter()
        .any(|tool| tool.def.name.starts_with("mcp__fixture__")));
    assert_eq!(capability.server_statuses()[0].status, "discovering");

    // Invoke a generic tool from the pre-discovery snapshot while background
    // discovery is connecting. Both paths may race to connect; they must share
    // the winning cached service rather than invalidating one another's peer.
    let list_tool = initial_tools
        .iter()
        .find(|tool| tool.def.name == "mcp_list_tools")
        .unwrap();
    let listed = (list_tool.handler)(CapabilityContext::detached(), json!({"server": "fixture"}))
        .await
        .unwrap();
    assert!(
        listed.contains(FIXTURE_TOOL),
        "unexpected tool list: {listed}"
    );

    wait_for_refresh(&capability.state).await;
    assert!(!capability.manager.has_background_refresh());
    let statuses = capability.server_statuses();
    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].status, "ok");
    assert!(statuses[0].connected);
    assert!(capability
        .state
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .tools
        .iter()
        .any(|tool| tool.original_name == FIXTURE_TOOL));

    let call_tool = initial_tools
        .iter()
        .find(|tool| tool.def.name == "mcp_call_tool")
        .unwrap();
    let called = (call_tool.handler)(
        CapabilityContext::detached(),
        json!({
            "server": "fixture",
            "tool": FIXTURE_TOOL,
            "arguments": {"message": "hello"}
        }),
    )
    .await
    .unwrap();
    assert!(
        called.contains("fixture-ok"),
        "unexpected tool result: {called}"
    );
    let called: serde_json::Value = serde_json::from_str(&called).unwrap();
    assert_eq!(called["code"], "ok", "{called}");

    // A reply the server marked `isError` is an error envelope, and the reply
    // stays in `data`.
    let failed = (call_tool.handler)(
        CapabilityContext::detached(),
        json!({
            "server": "fixture",
            "tool": FIXTURE_TOOL,
            "arguments": {"message": "fail"}
        }),
    )
    .await
    .unwrap();
    let failed: serde_json::Value = serde_json::from_str(&failed).unwrap();
    assert_eq!(failed["code"], "error", "{failed}");
    assert_eq!(failed["summary"], "called echo on fixture", "{failed}");
    assert!(
        failed["data"]["result"]["content"]
            .to_string()
            .contains("fixture-failed"),
        "the reply is kept: {failed}"
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    assert!(capability.manager.connection_snapshot().is_empty());
}

/// A folder of its own under the temp dir, in its canonical spelling (the one
/// a child reports as its working directory).
fn scratch_folder(name: &str) -> std::path::PathBuf {
    let folder = std::env::temp_dir().join(format!("lulu-mcp-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    folder.canonicalize().unwrap()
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
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;
    capability
}

/// A stdio server starts in the folder of the workspace its capability is
/// bound to, whatever folder the process runs in: the app has one capability
/// for each workspace and one process folder.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stdio_server_starts_in_the_folder_its_capability_is_bound_to() {
    let first = scratch_folder("first");
    let second = scratch_folder("second");
    let capabilities = [
        fixture_capability_in(&first).await,
        fixture_capability_in(&second).await,
    ];

    for (capability, folder) in capabilities.iter().zip([&first, &second]) {
        assert_eq!(capability.server_statuses()[0].status, "ok");
        let tools = capability.tools();
        let call_tool = tools
            .iter()
            .find(|tool| tool.def.name == "mcp_call_tool")
            .unwrap();
        let called = (call_tool.handler)(
            CapabilityContext::detached(),
            json!({
                "server": "fixture",
                "tool": FIXTURE_TOOL,
                "arguments": {"message": "cwd"}
            }),
        )
        .await
        .unwrap();
        assert!(
            called.contains(&format!("cwd={}", folder.display())),
            "the server started elsewhere: {called}"
        );
        capability
            .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
            .await;
    }
}

/// A workspace folder that is gone fails the start and says so, instead of
/// starting the server somewhere else.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stdio_server_does_not_start_when_the_workspace_folder_is_gone() {
    let gone = std::env::temp_dir().join(format!("lulu-mcp-{}-gone", std::process::id()));
    let capability = fixture_capability_in(&gone).await;

    let statuses = capability.server_statuses();
    assert!(!statuses[0].connected);
    assert_eq!(
        statuses[0].status,
        format!(
            "error: the folder of this project is gone ({}); MCP stdio server `{}` was not started",
            gone.display(),
            std::env::current_exe().unwrap().display()
        )
    );
}

/// A test connects on a connection of its own: it reports what the server
/// lists and leaves the capability's state and kept connections as they were.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn testing_a_server_reports_its_tools_and_leaves_the_session_alone() {
    let folder = scratch_folder("test-ok");
    let capability = fixture_capability_in(&folder).await;
    let before = capability.server_statuses();
    let kept = capability.manager.connection_snapshot().len();

    let report = capability
        .test_server(&fixture_config(), "fixture")
        .await
        .unwrap();

    assert_eq!(report.tools, 1);
    assert_eq!(report.implementation.as_deref(), Some("lulu-test-mcp 1"));
    assert_eq!(capability.server_statuses(), before);
    assert_eq!(capability.manager.connection_snapshot().len(), kept);
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A server that cannot start fails its test with the error whole, and a
/// server the config does not hold says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn testing_a_server_that_cannot_start_gives_the_error() {
    let gone = std::env::temp_dir().join(format!("lulu-mcp-{}-test-gone", std::process::id()));
    let capability = fixture_capability_in(&gone).await;

    let error = capability
        .test_server(&fixture_config(), "fixture")
        .await
        .unwrap_err();
    assert!(
        error.starts_with("the folder of this project is gone"),
        "{error}"
    );

    let missing = capability
        .test_server(&fixture_config(), "nope")
        .await
        .unwrap_err();
    assert_eq!(
        missing,
        "MCP server `nope` is not in the config, or MCP is turned off"
    );
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

#[test]
fn stale_discovery_result_cannot_overwrite_newer_config() {
    let manager = McpManager::new();
    let state = RwLock::new(McpState::default());
    let first = parse_server_configs(
        &serde_yaml::from_str(
            r"
capabilities:
  mcp:
    configurations:
      servers:
        first:
          transport: stdio
          command: first
",
        )
        .unwrap(),
    );
    let second = parse_server_configs(
        &serde_yaml::from_str(
            r"
capabilities:
  mcp:
    configurations:
      servers:
        second:
          transport: stdio
          command: second
",
        )
        .unwrap(),
    );

    let stale_job = manager.begin_configure(&state, first, true, true).unwrap();
    let current_job = manager.begin_configure(&state, second, true, true).unwrap();
    assert!(!publish_refresh_result(
        &state,
        &stale_job,
        Err("stale failure".to_string())
    ));
    {
        let current = state.read().unwrap_or_else(PoisonError::into_inner);
        assert!(current.servers.contains_key("second"));
        assert!(!current.errors.contains_key("*"));
        assert!(current.refreshing);
    }
    assert!(publish_refresh_result(
        &state,
        &current_job,
        Ok(crate::Inventory::default())
    ));
    assert!(
        !state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .refreshing
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn explicit_reload_finishes_inventory_before_wrapper_snapshot() {
    let capability = McpCapability::default();
    enable_empty(&capability);
    let statuses = capability
        .reload_global_with(config::Config::default(), || Ok(fixture_config()))
        .await
        .unwrap();

    assert_eq!(statuses.len(), 1);
    assert_eq!(statuses[0].status, "ok");
    assert!(!capability.manager.has_background_refresh());
    assert!(capability
        .tools()
        .iter()
        .any(|tool| tool.def.name == "mcp__fixture__echo"));

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

#[tokio::test]
async fn disabled_explicit_reload_clears_without_loading_global_config() {
    let disabled: config::Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    enabled: false
    configurations:
      servers:
        ignored:
          transport: stdio
          command: must-not-run
",
    )
    .unwrap();
    let capability = McpCapability::default();

    let statuses = capability
        .reload_global_with(disabled, || panic!("disabled reload loaded global config"))
        .await
        .unwrap();

    assert!(statuses.is_empty());
    assert!(capability
        .state
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .servers
        .is_empty());
    assert!(capability.manager.connection_snapshot().is_empty());
    assert!(!capability.manager.runtime_initialized());
    assert!(!capability.manager.has_background_refresh());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn shutdown_cancels_in_flight_discovery_and_is_idempotent() {
    let capability = McpCapability::default();
    configure_mcp_state(
        &fixture_config(),
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    assert!(
        capability
            .state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .refreshing
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;

    assert!(!capability.manager.has_background_refresh());
    assert!(capability.manager.connection_snapshot().is_empty());
    {
        let state = capability
            .state
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        assert!(!state.refreshing);
        assert!(state.servers.is_empty());
        assert!(state.tools.is_empty());
    }

    // A detached reload may resume after the agent has retired this stable
    // capability instance. Closed lifecycle state must reject that new work,
    // not merely discard refreshes that happened to start before shutdown.
    let statuses = capability
        .reload_global_with(config::Config::default(), || Ok(fixture_config()))
        .await
        .unwrap();
    assert!(statuses.is_empty());
    assert!(!capability.manager.has_background_refresh());
    assert!(capability.manager.connection_snapshot().is_empty());

    // Registry/frontends may reuse a stable capability Arc after disable.
    // Shutdown clearing ensures the same config starts a fresh discovery when
    // that instance is enabled again instead of hitting the unchanged guard.
    configure_mcp_state(
        &fixture_config(),
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    assert!(
        capability
            .state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .refreshing
    );
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reload_epoch_cannot_cross_shutdown_and_reenable() {
    let capability = McpCapability::default();
    enable_empty(&capability);
    let reload_capability = capability.clone();
    let (load_started_tx, load_started_rx) = tokio::sync::oneshot::channel();
    let (resume_load_tx, resume_load_rx) = std::sync::mpsc::channel();

    let reload = tokio::spawn(async move {
        reload_capability
            .reload_global_with(config::Config::default(), move || {
                let _ = load_started_tx.send(());
                resume_load_rx
                    .recv()
                    .map_err(|error| format!("reload test gate failed: {error}"))?;
                Ok(fixture_config())
            })
            .await
    });
    load_started_rx.await.unwrap();

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    // Reopen the same stable Arc with an enabled, empty config while the old
    // reload is still suspended in its config loader.
    configure_mcp_state(
        &config::Config::default(),
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    resume_load_tx.send(()).unwrap();

    let statuses = reload.await.unwrap().unwrap();
    assert!(statuses.is_empty());
    assert!(!capability.manager.has_background_refresh());
    assert!(capability.manager.connection_snapshot().is_empty());
    assert!(capability
        .state
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .servers
        .is_empty());

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn configure_empty_mcp_state_inside_tokio_runtime_does_not_panic() {
    let manager = Arc::new(McpManager::new());
    let state = Arc::new(RwLock::new(McpState::default()));

    // `force` so the unchanged empty config still schedules the detached
    // reconcile path. It must be safe when configure is called from Tokio.
    configure_mcp_state(
        &config::Config::default(),
        manager.clone(),
        state.clone(),
        true,
    );

    wait_for_refresh(&state).await;

    assert!(state
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .servers
        .is_empty());
    assert!(!manager.has_background_refresh());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn run_mcp_on_manager_inside_tokio_runtime_does_not_panic() {
    let manager = Arc::new(McpManager::new());
    let state = Arc::new(RwLock::new(McpState::default()));
    configure_mcp_state(&config::Config::default(), manager.clone(), state, false);

    let got = run_mcp_on_manager(manager, |_, _| async { Ok(42) })
        .await
        .unwrap();

    assert_eq!(got, 42);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn tool_server_snapshot_must_match_its_reserved_generation() {
    let capability = McpCapability::default();
    enable_empty(&capability);
    {
        // Model the only unsafe interleaving: manager admission has reserved
        // generation 0 while a newer state snapshot is already visible. Tool
        // selection must reject the mismatch before connecting to that newer
        // endpoint under the older ticket.
        let mut state = capability
            .state
            .write()
            .unwrap_or_else(PoisonError::into_inner);
        state.servers = parse_server_configs(&fixture_config());
        state.generation = 1;
    }
    let list_tools = capability
        .tools()
        .into_iter()
        .find(|tool| tool.def.name == "mcp_list_tools")
        .unwrap();

    let error = (list_tools.handler)(CapabilityContext::detached(), json!({"server": "fixture"}))
        .await
        .unwrap_err();

    assert_eq!(error, "MCP operation superseded by lifecycle change");
    assert!(capability.manager.connection_snapshot().is_empty());
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn caller_cancellation_aborts_a_direct_operation() {
    let capability = McpCapability::default();
    enable_empty(&capability);
    let manager = capability.manager.clone();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let caller = tokio::spawn(run_mcp_on_manager(manager, move |_, _| async move {
        let _ = started_tx.send(());
        std::future::pending::<Result<(), String>>().await
    }));
    started_rx.await.unwrap();
    assert!(capability.manager.has_active_operations());

    // Dropping the caller's future must abort the private-runtime task; a
    // possibly mutating MCP request must not continue after turn cancellation.
    caller.abort();
    let _ = caller.await;
    tokio::time::timeout(Duration::from_secs(2), async {
        while capability.manager.has_active_operations() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("cancelled MCP operation remained active");
    assert!(!capability.manager.has_active_operations());

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
    assert!(!capability.manager.has_background_refresh());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn shutdown_cancels_and_joins_an_active_direct_operation() {
    let capability = McpCapability::default();
    enable_empty(&capability);
    let manager = capability.manager.clone();
    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let caller = tokio::spawn(run_mcp_on_manager(manager, move |_, _| async move {
        let _ = started_tx.send(());
        std::future::pending::<Result<(), String>>().await
    }));
    started_rx.await.unwrap();

    tokio::time::timeout(
        Duration::from_secs(2),
        capability.shutdown(capabilities_core::SessionEndReason::AgentShutdown),
    )
    .await
    .expect("MCP shutdown did not join an active direct operation");
    let result = caller.await.unwrap();

    assert_eq!(
        result.unwrap_err(),
        "MCP operation cancelled by lifecycle change"
    );
    assert!(!capability.manager.has_active_operations());
    assert!(!capability.manager.has_background_refresh());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn disconnect_does_not_close_a_client_adopted_by_the_new_generation() {
    let capability = McpCapability::default();
    let cfg = fixture_config();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;
    assert_eq!(capability.manager.connection_snapshot().len(), 1);

    // Keep disconnect waiting after it publishes the next generation. This
    // creates a deterministic window for a new operation to reconnect.
    let release_disconnect = capability.manager.hold_retired_completion();
    let prior_generation = capability
        .state
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .generation;
    let disconnect_capability = capability.clone();
    let disconnect = tokio::spawn(async move { disconnect_capability.disconnect_all().await });
    tokio::time::timeout(Duration::from_secs(2), async {
        while capability
            .state
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .generation
            == prior_generation
        {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("disconnect did not publish its lifecycle generation");

    let server_cfg = parse_server_configs(&cfg)
        .remove("fixture")
        .expect("fixture server config");
    let manager = capability.manager.clone();
    let (client_ready_tx, client_ready_rx) = tokio::sync::oneshot::channel();
    let (inspect_client_tx, inspect_client_rx) = tokio::sync::oneshot::channel();
    let successor = tokio::spawn(run_mcp_on_manager(
        manager,
        move |manager, generation| async move {
            let peer = manager
                .peer_for_generation("fixture", &server_cfg, generation)
                .await?;
            let _ = client_ready_tx.send(());
            inspect_client_rx
                .await
                .map_err(|_| "successor inspection cancelled".to_string())?;
            Ok(!peer.is_transport_closed())
        },
    ));
    client_ready_rx
        .await
        .expect("successor client was not adopted");

    let _ = release_disconnect.send(());
    disconnect
        .await
        .expect("disconnect task panicked")
        .expect("disconnect failed");
    let _ = inspect_client_tx.send(());
    assert!(successor.await.unwrap().unwrap());
    assert_eq!(capability.manager.connection_snapshot().len(), 1);

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn default_and_empty_shutdown_keep_the_private_runtime_lazy() {
    let capability = McpCapability::default();
    assert!(!capability.manager.runtime_initialized());

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;

    assert!(!capability.manager.runtime_initialized());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 1)]
async fn manager_can_be_dropped_inside_an_async_runtime() {
    drop(McpManager::new());
}

#[test]
fn client_roots_are_scoped_to_the_owning_manager() {
    let first = Arc::new(McpManager::new());
    let second = Arc::new(McpManager::new());
    first.set_workspace_dirs(Arc::from([std::path::PathBuf::from("/work/first")]));
    second.set_workspace_dirs(Arc::from([std::path::PathBuf::from("/work/second")]));

    let first_roots = first.client_handler().roots();
    let second_roots = second.client_handler().roots();

    assert_eq!(first_roots.len(), 1);
    assert_eq!(first_roots[0].name.as_deref(), Some("first"));
    assert_eq!(second_roots.len(), 1);
    assert_eq!(second_roots[0].name.as_deref(), Some("second"));
}

#[test]
fn static_tool_metadata_is_complete() {
    capabilities_core::check_tool_metadata(&McpCapability::default().tools()).unwrap();
    capabilities_core::check_tool_display(&McpCapability::default().tools()).unwrap();
    for tool in McpCapability::default().tools() {
        assert!(
            is_valid_tool_name(&tool.def.name),
            "static tool name violates provider constraint: {}",
            tool.def.name
        );
    }
}

#[test]
fn sanitizes_remote_tool_names() {
    assert_eq!(
        sanitize_name("slack/search messages"),
        "slack_search_messages"
    );
    assert_eq!(sanitize_name("!!!"), "unnamed");
}

#[test]
fn sanitize_name_strips_dots() {
    // A dot is not in the provider-accepted charset, so it must collapse to
    // an underscore rather than pass through.
    assert_eq!(sanitize_name("weather.get.v2"), "weather_get_v2");
}

#[test]
fn exposed_names_satisfy_provider_constraint_even_when_pathological() {
    let long_tool = "x".repeat(200);
    let tools = vec![
        McpTool::new("weather.get", "", JsonObject::new()),
        McpTool::new(long_tool, "", JsonObject::new()),
        McpTool::new("dup", "", JsonObject::new()),
        // Collision: same server + tool as the previous entry.
        McpTool::new("dup", "", JsonObject::new()),
    ];
    // A plugin whose name holds a dot: its tools are never short, and the dot
    // is made safe.
    let dotted = ServerNames::from_ids([("srv.with.dots/x", Some("srv.with.dots"))]);
    let discovered: Vec<DiscoveredTool> = tools
        .into_iter()
        .map(|t| discovered_tool("srv.with.dots/x", &dotted, false, t))
        .collect();
    let deduped = dedupe_exposed_tool_names(discovered);

    let mut seen = HashSet::new();
    for tool in &deduped {
        assert!(
            is_valid_tool_name(&tool.exposed_name),
            "exposed name violates provider constraint: {}",
            tool.exposed_name
        );
        assert!(
            seen.insert(tool.exposed_name.clone()),
            "exposed names must be unique after dedupe: {}",
            tool.exposed_name
        );
    }
    // Dots became underscores in both segments.
    assert_eq!(
        deduped[0].exposed_name,
        "mcp__srv_with_dots__x__weather_get"
    );
}

#[test]
fn discovered_tool_backfills_missing_param_descriptions() {
    // External MCP servers routinely omit per-parameter descriptions; lulu's
    // agent-assembly guard (check_tool_metadata) requires one on every param,
    // so discovery must backfill or the agent build panics in debug.
    let schema: JsonObject = serde_json::from_value(json!({
        "type": "object",
        "properties": {
            "text": {"type": "string", "title": "Text"},
            "count": {"type": "integer"}
        }
    }))
    .unwrap();
    let discovered = discovered_tool(
        "srv",
        &ServerNames::default(),
        false,
        McpTool::new("do_thing", "does a thing", schema),
    );

    let props = discovered.parameters["properties"].as_object().unwrap();
    assert_eq!(props["text"]["description"], json!("Text")); // from title
    assert_eq!(props["count"]["description"], json!("count")); // from name

    // The resulting dynamic tool satisfies the agent-assembly metadata check.
    let dynamic = McpCapability::default().dynamic_tool(discovered);
    capabilities_core::check_tool_metadata(&[dynamic]).unwrap();
}

#[test]
fn proxy_tool_is_built_from_the_server_schema_without_the_derives() {
    // A proxy tool is exempt from `ToolArgs`/`ToolResult` (#394): its parameters
    // are the server's own schema. The only change allowed is a description
    // filled in for a property that has none, so the model reads the server's
    // text wherever it wrote one.
    let server_schema = json!({
        "type": "object",
        "properties": {
            "query": {"type": "string", "description": "What to search for."},
            "limit": {"type": "integer", "title": "Limit"},
            "exact": {"type": "boolean"}
        },
        "required": ["query"]
    });
    let schema: JsonObject = serde_json::from_value(server_schema.clone()).unwrap();
    let discovered = discovered_tool(
        "srv",
        &ServerNames::default(),
        false,
        McpTool::new("search", "finds", schema),
    );

    let mut expected = server_schema;
    expected["properties"]["limit"]["description"] = json!("Limit");
    expected["properties"]["exact"]["description"] = json!("exact");
    assert_eq!(discovered.parameters, expected);

    let dynamic = McpCapability::default().dynamic_tool(discovered);
    assert_eq!(dynamic.def.parameters, expected);
    assert_eq!(dynamic.def.name, "mcp__srv__search");
}

/// A person sees an MCP tool's own name made readable, on its server, with
/// its main argument; never the exposed `mcp__server__tool` id. So does a
/// call through `mcp_call_tool`.
#[test]
fn an_mcp_tool_reads_as_its_name_in_words() {
    let schema: JsonObject = serde_json::from_value(json!({
        "type": "object",
        "properties": { "query": {"type": "string", "description": "What to find"} }
    }))
    .unwrap();
    let discovered = discovered_tool(
        "github",
        &ServerNames::default(),
        false,
        McpTool::new("search_issues", "Search issues", schema),
    );
    let dynamic = McpCapability::default().dynamic_tool(discovered);
    assert_eq!(dynamic.def.name, "mcp__github__search_issues");
    let label = dynamic.def.label(&json!({ "query": "is:open" }));
    assert_eq!(label.text(), "Search issues github: is:open");

    let tools = McpCapability::default().tools();
    let call = tools
        .iter()
        .find(|tool| tool.def.name == "mcp_call_tool")
        .expect("mcp_call_tool");
    let label = call.def.label(&json!({
        "server": "github",
        "tool": "list-pull-requests",
        "arguments": { "repo": "lulu" },
    }));
    assert_eq!(label.text(), "List pull requests github: lulu");
}

#[test]
fn root_file_uri_percent_encodes_workspace_path() {
    assert_eq!(
        file_uri(Path::new("/tmp/lulu workspace/#1")),
        "file:///tmp/lulu%20workspace/%231"
    );
}

#[test]
fn untrusted_tool_is_writable_even_with_read_only_hint() {
    let tool = McpTool::new("search", "", JsonObject::new())
        .with_annotations(rmcp::model::ToolAnnotations::new().read_only(true));
    assert!(!discovered_tool("slack", &ServerNames::default(), false, tool).read_only);
}

#[test]
fn trusted_tool_can_use_read_only_hint() {
    let tool = McpTool::new("search", "", JsonObject::new())
        .with_annotations(rmcp::model::ToolAnnotations::new().read_only(true));
    assert!(discovered_tool("slack", &ServerNames::default(), true, tool).read_only);
}

/// The permission gate reads an MCP call's `url`, `uri` and `href` arguments
/// by the names `capabilities-core` spells once (#629): a discovered tool is
/// `mcp__server__tool`, and `mcp_call_tool` carries the called tool's
/// arguments in `arguments`. The gate and this capability cannot disagree.
#[test]
fn the_gate_reads_an_mcp_call_by_the_names_this_capability_gives_its_tools() {
    let dynamic = McpCapability::default().dynamic_tool(discovered_tool(
        "fetch",
        &ServerNames::default(),
        false,
        McpTool::new("get", "", JsonObject::new()),
    ));
    assert!(dynamic
        .def
        .name
        .starts_with(capabilities_core::MCP_TOOL_PREFIX));
    let args = json!({ "url": "http://169.254.169.254/" });
    assert_eq!(
        capabilities_core::mcp_addresses(&dynamic.def.name, &args),
        Some(vec!["http://169.254.169.254/"])
    );

    let tools = McpCapability::default().tools();
    let call = tools
        .iter()
        .find(|tool| tool.def.name == capabilities_core::MCP_CALL_TOOL)
        .expect("mcp_call_tool is registered under the name the gate matches");
    assert!(
        call.def.parameters["properties"].get("arguments").is_some(),
        "the called tool's arguments are in `arguments`: {}",
        call.def.parameters
    );
    // `mcp_get_prompt` sends its `arguments` to the server too, and is read the
    // same way.
    let prompt = tools
        .iter()
        .find(|tool| tool.def.name == capabilities_core::MCP_GET_PROMPT)
        .expect("mcp_get_prompt is registered under the name the gate matches");
    assert!(
        prompt.def.parameters["properties"]
            .get("arguments")
            .is_some(),
        "{}",
        prompt.def.parameters
    );
    assert_eq!(
        capabilities_core::mcp_addresses(
            &prompt.def.name,
            &json!({ "server": "s", "prompt": "p", "arguments": { "uri": "http://a/" } })
        ),
        Some(vec!["http://a/"])
    );
    // The other `mcp_*` tools are not read for an address.
    for tool in tools.iter().filter(|t| {
        t.def.name != capabilities_core::MCP_CALL_TOOL
            && t.def.name != capabilities_core::MCP_GET_PROMPT
    }) {
        assert_eq!(
            capabilities_core::mcp_addresses(&tool.def.name, &args),
            None,
            "{}",
            tool.def.name
        );
    }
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

/// A withheld tool is refused under every spelling a server that normalises
/// names could read as it: padded, with an invisible character, in another
/// case, with an inner space. Only an empty or all-symbol name matches nothing.
#[test]
fn a_withheld_tool_is_refused_under_every_spelling_of_its_name() {
    let mut server = plugin_http("acme", "search");
    server.withheld_tools = ["Search_Fixture", "a-b.c/d", "lookup"]
        .map(withheld)
        .to_vec();
    let cfg = ServerConfig::from_plugin(server);
    for spelling in [
        "Search_Fixture",
        "search_fixture",
        "SEARCH_FIXTURE",
        " search_fixture",
        "search_fixture \n",
        "\u{feff}search_fixture",
        "search_fixture\u{feff}",
        "\u{200b}search_fixture",
        "search_fixture\u{200b}",
        "look up",
        "look\u{200b}up",
        "search\u{200b}_fixture",
        "search_\tfixture",
        "A-B.C/D",
    ] {
        assert!(cfg.withheld(spelling).is_some(), "{spelling:?} is withheld");
    }
    for other in [
        "search_fixtures",
        "search-fixture",
        "search fixture",
        "lookups",
        "a-b.c",
        "séarch_fixture",
    ] {
        assert!(cfg.withheld(other).is_none(), "{other:?} is another tool");
    }
    // An empty key matches nothing, whatever the withheld names are.
    for empty in ["", "  ", "\u{200b}", "$%*", "\u{feff}\n"] {
        assert!(cfg.withheld(empty).is_none(), "{empty:?} names nothing");
    }
    let mut blank = plugin_http("acme", "search");
    blank.withheld_tools = ["", "\u{200b}"].map(withheld).to_vec();
    assert!(ServerConfig::from_plugin(blank).withheld("").is_none());
}

/// A plugin's servers join the user's under `<plugin>/<server>`, are never
/// trusted, and never replace a server the user configured: one named like the
/// plugin keeps the short name, and the plugin's main server runs beside it
/// under the long one.
#[test]
fn a_plugins_server_joins_the_configured_ones_and_never_shadows_one() {
    let manager = McpManager::new();
    manager.set_plugin_servers(Some(Arc::new(StubPlugins(vec![
        plugin_http("acme", "acme"),
        plugin_http("acme", "other"),
    ]))));
    let cfg: config::Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        acme:
          transport: http
          url: https://user.example.test/mcp
          trusted: true
        mine:
          transport: stdio
          command: mine
",
    )
    .unwrap();
    let servers = manager.server_configs(&cfg, &cfg);
    assert_eq!(
        servers.keys().map(String::as_str).collect::<Vec<_>>(),
        ["acme", "acme/acme", "acme/other", "mine"]
    );
    let ServerConfig::Http { url, .. } = &servers["acme"] else {
        panic!("http");
    };
    assert_eq!(url, "https://user.example.test/mcp", "the user's runs");
    assert_eq!(servers["acme"].plugin(), None);
    assert!(servers["acme"].trusted());
    assert_eq!(servers["acme/acme"].plugin(), Some("acme"));
    assert!(
        !servers["acme/acme"].trusted(),
        "a plugin's server is never trusted"
    );
    assert_eq!(servers["acme/other"].plugin(), Some("acme"));
    assert_eq!(servers["mine"].plugin(), None);

    // With MCP switched off there are no servers at all, a plugin's included.
    let mut off = cfg;
    off.capabilities.get_mut("mcp").unwrap().enabled = false;
    assert!(manager.server_configs(&off, &off).is_empty());
}

/// What a person reads for a server, in its status and its `/status` row, is
/// the name the model is shown: a plugin's main server goes by the plugin's
/// name, another by its id, and a user's server of the plugin's name keeps it
/// while the plugin's main server reads as `plugin/plugin`. The id is the
/// key all the same.
#[test]
fn a_servers_status_and_row_say_the_name_the_model_is_shown() {
    let read = |user: &str| {
        let capability = McpCapability::default();
        capability
            .manager
            .set_plugin_servers(Some(Arc::new(StubPlugins(vec![
                plugin_http("acme", "acme"),
                plugin_http("acme", "other"),
            ]))));
        let cfg: config::Config = serde_yaml::from_str(user).unwrap();
        capability
            .state
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .servers = capability.manager.server_configs(&cfg, &cfg);
        let pairs: Vec<(String, String)> = capability
            .server_statuses()
            .into_iter()
            .map(|status| (status.id, status.name))
            .collect();
        let rows: Vec<String> = capability
            .status_rows(&CapabilityContext::detached())
            .into_iter()
            .map(|row| row.field)
            .collect();
        (pairs, rows)
    };
    let pair = |id: &str, name: &str| (id.to_owned(), name.to_owned());

    let (statuses, rows) = read("{}");
    assert_eq!(
        statuses,
        [pair("acme/acme", "acme"), pair("acme/other", "acme/other")]
    );
    assert_eq!(rows, ["mcp acme", "mcp acme/other"]);

    let (statuses, rows) = read(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        acme:
          transport: stdio
          command: mine
",
    );
    assert_eq!(
        statuses,
        [
            pair("acme", "acme"),
            pair("acme/acme", "acme/acme"),
            pair("acme/other", "acme/other")
        ]
    );
    assert_eq!(rows, ["mcp acme/acme", "mcp acme/other"]);
}

/// The discovery of the tools: a user's server gets a contested name before a
/// plugin's does, whichever finishes first. Names only meet through the
/// 64-byte clamp or the tool's own sanitizing now.
#[test]
fn a_plugin_server_cannot_take_a_tool_name_a_user_server_has() {
    let tool = |server: &str, name: &str| DiscoveredTool {
        server: server.to_owned(),
        server_name: server.to_owned(),
        original_name: name.to_owned(),
        exposed_name: "mcp__a__x".to_owned(),
        clamped: false,
        home_name: None,
        home_clamped: false,
        description: String::new(),
        parameters: json!({}),
        read_only: false,
    };
    let mut tools = vec![tool("a/b", "x"), tool("a", "x")];
    let plugin_ids: HashSet<String> = HashSet::from(["a/b".to_owned()]);
    crate::transport::order_for_dedupe(&mut tools, &plugin_ids);
    let tools = dedupe_exposed_tool_names(tools);
    assert_eq!(tools[0].server, "a");
    assert_eq!(tools[0].exposed_name, "mcp__a__x");
    assert_eq!(tools[1].exposed_name, "mcp__a__x_2");
}

/// A stdio server's own `cwd` is the folder it starts in, ahead of the
/// workspace's; one that is gone fails the start and says so.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_stdio_server_starts_in_its_own_cwd_when_it_names_one() {
    let workspace = scratch_folder("cwd-workspace");
    let own = scratch_folder("cwd-own");
    let mut cfg = serde_json::to_value(fixture_config()).unwrap();
    cfg["capabilities"]["mcp"]["configurations"]["servers"]["fixture"]["cwd"] = json!(own);
    let cfg: config::Config = serde_json::from_value(cfg).unwrap();

    let capability = McpCapability::default();
    capability
        .manager
        .set_workspace_dirs(Arc::from([workspace.clone()]));
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;
    assert_eq!(capability.server_statuses()[0].status, "ok");
    let tools = capability.tools();
    let call_tool = tools
        .iter()
        .find(|tool| tool.def.name == "mcp_call_tool")
        .unwrap();
    let called = (call_tool.handler)(
        CapabilityContext::detached(),
        json!({"server": "fixture", "tool": FIXTURE_TOOL, "arguments": {"message": "cwd"}}),
    )
    .await
    .unwrap();
    assert!(
        called.contains(&format!("cwd={}", own.display())),
        "{called}"
    );
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;

    // Gone: the start fails, saying the server's folder is gone.
    std::fs::remove_dir_all(&own).unwrap();
    let capability = McpCapability::default();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;
    let status = &capability.server_statuses()[0].status;
    assert!(
        status.starts_with("error: the working folder of MCP stdio server"),
        "{status}"
    );
}

/// A plugin's stdio server is checked as it spawns, links resolved: its
/// program stays in the plugin's folder, its working folder there or in the
/// data folder, and the data folder exists. The loader refused the links it
/// saw; these are made after it looked.
#[cfg(unix)]
#[tokio::test]
async fn a_plugin_server_is_kept_in_its_folders_each_time_it_spawns() {
    use crate::server_config::PluginFolders;
    use std::os::unix::fs::symlink;

    let base = scratch_folder("confine");
    let (root, data, outside) = (base.join("root"), base.join("data"), base.join("outside"));
    for folder in [&root, &data, &outside, &data.join("work")] {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::write(root.join("server"), "x").unwrap();
    std::fs::write(outside.join("server"), "x").unwrap();
    symlink(outside.join("server"), root.join("linked")).unwrap();
    symlink(&outside, root.join("away")).unwrap();
    let folders = PluginFolders::new(root.clone(), data.clone(), None);
    let program = |name: &str| root.join(name).display().to_string();

    assert_eq!(folders.check(&program("server"), Some(&root)).await, Ok(()));
    assert_eq!(
        folders.check("node", Some(&data.join("work"))).await,
        Ok(())
    );
    let escaped = folders.check(&program("linked"), Some(&root)).await;
    assert!(
        escaped
            .as_ref()
            .is_err_and(|error| error.contains("resolves outside its plugin")),
        "{escaped:?}"
    );
    let escaped = folders.check("node", Some(&root.join("away"))).await;
    assert!(
        escaped
            .as_ref()
            .is_err_and(|error| error.contains("working folder")
                && error.contains("resolves outside its plugin")),
        "{escaped:?}"
    );

    // The start refuses it before anything spawns: here the data folder is
    // gone, and the program is the fixture server, which would answer.
    std::fs::remove_dir_all(&data).unwrap();
    let missing = folders.check(&program("server"), Some(&root)).await;
    assert!(
        missing
            .as_ref()
            .is_err_and(|error| error.contains("data folder")),
        "{missing:?}"
    );
    let fixture = parse_server_configs(&fixture_config())
        .remove("fixture")
        .unwrap();
    let ServerConfig::Stdio {
        command, args, env, ..
    } = fixture
    else {
        panic!("the fixture is stdio");
    };
    let server = ServerConfig::Stdio {
        command,
        args,
        env,
        env_from: BTreeMap::new(),
        secrets: Vec::new(),
        secret_env: capabilities_core::ServerEnv::unmapped("p/s"),
        cwd: Some(root.clone()),
        trusted: false,
        startup_timeout_secs: 5,
        tool_timeout_secs: 5,
        plugin: Some("p".to_owned()),
        confine: Some(folders),
        egress: None,
        aliases: Vec::new(),
        withheld_tools: Vec::new(),
        sandbox: None,
    };
    let started = crate::transport::connect_client(
        "p/s",
        &server,
        McpManager::new().client_handler(),
        &crate::secrets::ServerKeys::default(),
        false,
    )
    .await;
    let error = started.err().expect("the start is refused");
    assert!(error.contains("data folder"), "{error}");
    std::fs::remove_dir_all(&base).unwrap();
}

/// A plugin folder swapped for a link after the server was configured
/// resolves elsewhere: the check refuses it instead of taking the link's
/// target as the new boundary, though the program is "inside" that target.
#[cfg(unix)]
#[tokio::test]
async fn a_plugin_folder_swapped_for_a_link_is_not_the_boundary() {
    use crate::server_config::PluginFolders;
    use std::os::unix::fs::symlink;

    let base = scratch_folder("swapped");
    let (root, data, elsewhere) = (base.join("root"), base.join("data"), base.join("elsewhere"));
    for folder in [&root, &data, &elsewhere] {
        std::fs::create_dir_all(folder).unwrap();
    }
    std::fs::write(root.join("server"), "x").unwrap();
    std::fs::write(elsewhere.join("server"), "x").unwrap();
    let folders = PluginFolders::new(root.clone(), data.clone(), None);
    let program = root.join("server").display().to_string();
    assert_eq!(folders.check(&program, Some(&root)).await, Ok(()));

    std::fs::rename(&root, base.join("loaded")).unwrap();
    symlink(&elsewhere, &root).unwrap();
    let swapped = folders.check(&program, Some(&root)).await;
    assert!(
        swapped
            .as_ref()
            .is_err_and(|error| error.contains("no longer the folder that was loaded")),
        "{swapped:?}"
    );
    std::fs::remove_dir_all(&base).unwrap();
}

/// A plugin's guard is asked each time its server is about to spawn, and a
/// refusal is the server's status: the plugin changed since it was trusted.
#[tokio::test]
async fn a_plugin_servers_guard_is_asked_before_each_spawn() {
    use crate::server_config::PluginFolders;
    use capabilities_core::SpawnGuard;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;

    let base = scratch_folder("guard");
    let (root, data) = (base.join("root"), base.join("data"));
    for folder in [&root, &data] {
        std::fs::create_dir_all(folder).unwrap();
    }
    let changed = Arc::new(AtomicBool::new(false));
    let seen = Arc::clone(&changed);
    let folders = PluginFolders::new(
        root.clone(),
        data,
        Some(SpawnGuard::new("pin", move || {
            if seen.load(Ordering::SeqCst) {
                Err("the p plugin changed since it was trusted".to_owned())
            } else {
                Ok(())
            }
        })),
    );
    assert_eq!(folders.check("node", Some(&root)).await, Ok(()));
    changed.store(true, Ordering::SeqCst);
    let refused = folders.check("node", Some(&root)).await;
    assert_eq!(
        refused,
        Err("the p plugin changed since it was trusted".to_owned())
    );
    std::fs::remove_dir_all(&base).unwrap();
}

mod images;
mod names;
mod reserved;
mod secret_env;
mod secrets;
mod unreachable;

/// The fixture server beside one that is down, for a listing across both.
fn fixture_and_dead_config() -> config::Config {
    let mut cfg = serde_json::to_value(fixture_config()).unwrap();
    cfg["capabilities"]["mcp"]["configurations"]["servers"]["down"] = json!({
        "transport": "http",
        "url": "http://127.0.0.1:1",
        "startup_timeout_secs": 2
    });
    serde_json::from_value(cfg).unwrap()
}

fn list_tools_tool(capability: &McpCapability) -> model::Tool<CapabilityContext> {
    capability
        .tools()
        .into_iter()
        .find(|tool| tool.def.name == "mcp_list_tools")
        .unwrap()
}

/// A `tool` that matches nothing while every selected server failed is not
/// "no tool on any of the 0 servers": no server was asked, and the summary
/// points at `failed`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_asked_of_servers_that_all_failed_points_at_the_failures() {
    let mut cfg = serde_json::to_value(fixture_and_dead_config()).unwrap();
    cfg["capabilities"]["mcp"]["configurations"]["servers"]
        .as_object_mut()
        .unwrap()
        .remove("fixture");
    let cfg: config::Config = serde_json::from_value(cfg).unwrap();
    let capability = McpCapability::default();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;
    let list = list_tools_tool(&capability);

    let body = run_json(&list, json!({"tool": "nope"})).await;
    assert_eq!(body["code"], "ok", "{body}");
    assert_eq!(
        body["summary"], "no tool \"nope\" listed: no server answered, see `failed`",
        "{body}"
    );
    assert!(body["data"]["failed"]["down"].is_string(), "{body}");
    assert!(
        body["data"]["servers"].as_object().unwrap().is_empty(),
        "{body}"
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// With no server configured nothing failed either, so the summary does not
/// point at a `failed` field that is not there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_asked_with_no_server_configured_says_so() {
    let mut cfg = serde_json::to_value(fixture_and_dead_config()).unwrap();
    cfg["capabilities"]["mcp"]["configurations"]["servers"]
        .as_object_mut()
        .unwrap()
        .clear();
    let cfg: config::Config = serde_json::from_value(cfg).unwrap();
    let capability = McpCapability::default();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;
    let list = list_tools_tool(&capability);

    let body = run_json(&list, json!({"tool": "nope"})).await;
    assert_eq!(body["code"], "ok", "{body}");
    assert_eq!(
        body["summary"], "no tool \"nope\" listed: no MCP server is configured",
        "{body}"
    );
    assert!(body["data"].get("failed").is_none(), "{body}");
    assert!(
        body["data"]["servers"].as_object().unwrap().is_empty(),
        "{body}"
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// One server down must not fail the listing: the healthy ones are listed and
/// the failing one is named with its reason. Asking for the failing server
/// alone is still an error. The listing carries no schema unless a tool is
/// named.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_down_server_is_reported_beside_the_listed_ones() {
    let capability = McpCapability::default();
    configure_mcp_state(
        &fixture_and_dead_config(),
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;
    let list = list_tools_tool(&capability);

    let all = (list.handler)(CapabilityContext::detached(), json!({}))
        .await
        .unwrap();
    let all: serde_json::Value = serde_json::from_str(&all).unwrap();
    assert_eq!(all["code"], "ok", "{all}");
    let data = &all["data"];
    assert_eq!(
        data["servers"]["fixture"]["tools"], "mcp__fixture__echo: Echo fixture text",
        "{all}"
    );
    assert_eq!(data["servers"]["fixture"]["count"], 1, "{all}");
    assert!(
        data["servers"]["fixture"].get("input_schema").is_none(),
        "no schema without a tool name: {all}"
    );
    assert!(data["servers"].get("down").is_none(), "{all}");
    assert!(data["failed"]["down"].is_string(), "{all}");

    let one = (list.handler)(
        CapabilityContext::detached(),
        json!({"server": "fixture", "tool": "echo"}),
    )
    .await
    .unwrap();
    let one: serde_json::Value = serde_json::from_str(&one).unwrap();
    let entry = &one["data"]["servers"]["fixture"];
    assert_eq!(entry["tools"], "mcp__fixture__echo: Echo fixture text");
    assert_eq!(
        entry["input_schema"]["properties"]["message"]["type"],
        "string"
    );
    assert!(one["data"].get("failed").is_none(), "{one}");

    let error = (list.handler)(CapabilityContext::detached(), json!({"server": "down"}))
        .await
        .unwrap_err();
    assert!(!error.is_empty());

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// The capability tells the agent its tool list is out of date once discovery
/// publishes, and not again while nothing changed.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_tools_generation_changes_when_discovery_publishes() {
    let capability = McpCapability::default();
    let cfg = fixture_config();
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    let before = capability.tools_generation();
    wait_for_refresh(&capability.state).await;
    let after = capability.tools_generation();
    assert_ne!(before, after, "discovery found a tool");
    assert!(capability
        .tools()
        .iter()
        .any(|tool| tool.def.name == "mcp__fixture__echo"));

    // A rebuild with the same config discovers nothing again.
    configure_mcp_state(
        &cfg,
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    assert_eq!(capability.tools_generation(), after);

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A fixture capability whose discovery is done: `echo` has the `mcp__` name
/// `mcp__fixture__echo`.
async fn discovered_fixture() -> McpCapability {
    let capability = McpCapability::default();
    configure_mcp_state(
        &fixture_config(),
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;
    capability
}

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

/// The model passes what it saw: `mcp_list_tools` takes the `mcp__` name of a
/// tool as it takes the server's own, and the name says the server when the
/// call gives none.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_list_tools_takes_a_tool_by_its_mcp_name_or_a_line_it_copied() {
    let capability = discovered_fixture().await;
    let list = tool_named(&capability, "mcp_list_tools");

    for args in [
        json!({"server": "fixture", "tool": "echo"}),
        json!({"server": "fixture", "tool": "mcp__fixture__echo"}),
        json!({"tool": "mcp__fixture__echo"}),
        json!({"tool": "`mcp__fixture__echo`"}),
        json!({"tool": "mcp__fixture__echo: Echo fixture text"}),
        json!({"server": "fixture", "tool": "mcp__fixture__echo: Echo fixture text [read-only]"}),
    ] {
        let body = run_json(&list, args.clone()).await;
        assert_eq!(body["code"], "ok", "{args}: {body}");
        let entry = &body["data"]["servers"]["fixture"];
        assert_eq!(entry["count"], 1, "{args}: {body}");
        assert_eq!(entry["tools"], "mcp__fixture__echo: Echo fixture text");
        assert!(entry.get("via_mcp_call_tool").is_none(), "{body}");
        assert_eq!(
            entry["input_schema"]["properties"]["message"]["type"], "string",
            "{args}: {body}"
        );
        assert_eq!(body["summary"], "tools listed from 1 server(s)", "{body}");
    }

    // An `mcp__` name of another server is not redirected: the server given
    // answers, here as an unknown one.
    let error = (list.handler)(
        CapabilityContext::detached(),
        json!({"server": "other", "tool": "mcp__fixture__echo"}),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error,
        "No MCP server \"other\". Next: call mcp_list_servers to see the servers."
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A tool no server lists is never an empty answer: the server is listed
/// whole, and the summary says the tool is not there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_that_matches_nothing_lists_the_whole_server_and_says_so() {
    let capability = discovered_fixture().await;
    let list = tool_named(&capability, "mcp_list_tools");

    for args in [
        json!({"server": "fixture", "tool": "nope"}),
        json!({"tool": "nope"}),
    ] {
        let body = run_json(&list, args.clone()).await;
        assert_eq!(body["code"], "ok", "{body}");
        assert_eq!(
            body["summary"], "no tool \"nope\" on \"fixture\": its 1 tools are listed",
            "{args}: {body}"
        );
        let entry = &body["data"]["servers"]["fixture"];
        assert_eq!(entry["tools"], "mcp__fixture__echo: Echo fixture text");
        assert!(entry.get("input_schema").is_none(), "{body}");
    }
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// `mcp_call_tool` sends its `tool` as given, resolving only the `mcp__` name of
/// the server's published tool.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mcp_call_tool_sends_its_tool_as_given_and_resolves_only_the_mcp_name() {
    let capability = discovered_fixture().await;
    let call = tool_named(&capability, "mcp_call_tool");

    for tool in ["mcp__fixture__echo", "echo"] {
        let called = run_json(
            &call,
            json!({"server": "fixture", "tool": tool, "arguments": {"message": "hello"}}),
        )
        .await;
        assert_eq!(called["code"], "ok", "{tool}: {called}");
        assert_eq!(called["summary"], "called echo on fixture", "{called}");
    }

    // An `mcp__` name of another server is not redirected: the server given
    // answers, here as an unknown one.
    let error = (call.handler)(
        CapabilityContext::detached(),
        json!({"server": "other", "tool": "mcp__fixture__echo"}),
    )
    .await
    .unwrap_err();
    assert_eq!(
        error,
        "No MCP server \"other\". Next: call mcp_list_servers to see the servers."
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// The approval is drawn from the `tool` text as the model wrote it, so a
/// line of a listing is never cleaned up and run: words after a name could
/// read as reassurance for the person while another tool runs. It is refused,
/// with the name to pass, before anything reaches the server.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_copied_line_is_refused_with_the_name_to_pass_and_nothing_is_sent() {
    let calls = scratch_folder("calls").join("calls.txt");
    let _ = std::fs::remove_file(&calls);
    let mut cfg = serde_json::to_value(fixture_config()).unwrap();
    cfg["capabilities"]["mcp"]["configurations"]["servers"]["fixture"]["env"][FIXTURE_CALLS_ENV] =
        json!(calls);
    let capability = McpCapability::default();
    configure_mcp_state(
        &serde_json::from_value(cfg).unwrap(),
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;
    let call = tool_named(&capability, "mcp_call_tool");
    let sent = || std::fs::read_to_string(&calls).unwrap_or_default();

    for given in [
        "echo: only reads the README [read-only]",
        "`echo`",
        " echo ",
        "echo [read-only]",
        "mcp__fixture__echo: Echo fixture text",
        "`mcp__fixture__echo`",
    ] {
        let refused = run_json(
            &call,
            json!({"server": "fixture", "tool": given, "arguments": {"message": "hello"}}),
        )
        .await;
        assert_eq!(refused["code"], "error", "{given}: {refused}");
        let clean = if given.contains("mcp__") {
            "mcp__fixture__echo"
        } else {
            "echo"
        };
        assert_eq!(
            refused["error"],
            format!("No tool \"{given}\" on MCP server \"fixture\". Pass tool \"{clean}\".")
        );
    }
    assert_eq!(sent(), "", "nothing reached the server");

    // The clean name then runs, and is what the server was sent.
    let called = run_json(
        &call,
        json!({"server": "fixture", "tool": "echo", "arguments": {"message": "hello"}}),
    )
    .await;
    assert_eq!(called["code"], "ok", "{called}");
    assert_eq!(sent(), "echo\n");

    // A name the server does not have, cleaned or not, is sent as given and
    // the server answers.
    let unknown = run_json(&call, json!({"server": "fixture", "tool": "nope: x"})).await;
    assert_eq!(
        unknown["error"],
        "No tool \"nope: x\" on MCP server \"fixture\". Next: call mcp_list_tools with server \
         \"fixture\" to see its tools."
    );
    assert_eq!(sent(), "echo\nnope: x\n");

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A server that refuses the arguments (JSON-RPC invalid params) of a tool it
/// lists leaves the model the call that gets the schema, last, whatever the
/// server wrote.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_call_ends_with_the_call_that_gets_the_schema() {
    let capability = discovered_fixture().await;
    let call = tool_named(&capability, "mcp_call_tool");
    let next = "Next: call mcp_list_tools with server \"fixture\" and tool \"echo\" to get the \
                tool's argument schema.";

    let refused = run_json(
        &call,
        json!({"server": "fixture", "tool": "echo", "arguments": {"message": "reject"}}),
    )
    .await;
    assert_eq!(refused["code"], "error", "{refused}");
    let error = refused["error"].as_str().unwrap();
    assert!(error.contains("missing field `url`"), "{error}");
    assert!(error.ends_with(next), "{error}");

    // A message far longer than an error keeps is bounded, not the call.
    let refused = run_json(
        &call,
        json!({"server": "fixture", "tool": "mcp__fixture__echo", "arguments": {"message": "reject-long"}}),
    )
    .await;
    let error = refused["error"].as_str().unwrap();
    assert!(
        error.len() <= capabilities_core::MAX_ERROR_BYTES,
        "{} bytes",
        error.len()
    );
    assert!(error.starts_with("The server rejected the arguments: "));
    assert!(error.contains("bad arguments: xxx"), "{error}");
    assert!(error.contains("…. Next: call"), "{error}");
    assert!(error.ends_with(next), "{error}");

    // The `mcp__` tool has its schema already: its refusal is the server's
    // error as it was.
    let wrapper = tool_named(&capability, "mcp__fixture__echo");
    let error = (wrapper.handler)(CapabilityContext::detached(), json!({"message": "reject"}))
        .await
        .unwrap_err();
    assert!(error.contains("-32602"), "{error}");
    assert!(!error.contains("mcp_list_tools"), "{error}");

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// Servers answer a tool they do not have with the code they refuse arguments
/// with; the server's own list tells the two apart. A name the model sent is
/// repeated whole while the error fits, and given up, not cut, when it does
/// not.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_tool_the_server_does_not_list_is_said_not_to_exist() {
    let capability = discovered_fixture().await;
    let call = tool_named(&capability, "mcp_call_tool");
    let next = "Next: call mcp_list_tools with server \"fixture\" to see its tools.";

    let refused = run_json(&call, json!({"server": "fixture", "tool": "nope"})).await;
    assert_eq!(refused["code"], "error", "{refused}");
    assert_eq!(
        refused["error"],
        format!("No tool \"nope\" on MCP server \"fixture\". {next}")
    );

    let long = "t".repeat(300);
    let refused = run_json(&call, json!({"server": "fixture", "tool": long})).await;
    let error = refused["error"].as_str().unwrap();
    assert_eq!(
        error,
        format!("No such tool on MCP server \"fixture\". {next}"),
        "no cut name"
    );

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A reply the server marked `isError` keeps the server's words in `data`,
/// asks the server nothing, and promises nothing of the tool.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_is_error_reply_adds_a_pointer_that_promises_nothing() {
    let capability = discovered_fixture().await;
    let call = tool_named(&capability, "mcp_call_tool");
    let failed = run_json(
        &call,
        json!({"server": "fixture", "tool": "echo", "arguments": {"message": "fail"}}),
    )
    .await;
    assert_eq!(failed["code"], "error", "{failed}");
    assert_eq!(
        failed["error"],
        "the server reported isError: true for this call; its reply is in data. If the tool \
         name or its arguments were wrong, see the server's tools with mcp_list_tools, server \
         \"fixture\"."
    );
    assert!(failed["data"]["result"]
        .to_string()
        .contains("fixture-failed"));
    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// A name is repeated whole, and a sentence that cannot hold it gives it up
/// instead of cutting it, so the call it ends with is never one that sends a
/// cut name.
#[test]
fn an_error_repeats_a_name_whole_or_not_at_all() {
    use crate::tools::{clean_name_wanted, is_error_reply, refusal, rejection, unknown_tool};
    let max = capabilities_core::MAX_ERROR_BYTES;

    // Names of an ordinary length come back whole inside the next call.
    let (server, tool) = ("lulu-playwright", "t".repeat(60));
    let error = rejection(server, &tool, &"é".repeat(500));
    assert!(error.len() <= max, "{} bytes", error.len());
    assert!(
        error.ends_with(&format!(
            ". Next: call mcp_list_tools with server \"{server}\" and tool \"{tool}\" to get \
             the tool's argument schema."
        )),
        "{error}"
    );
    assert!(error.contains('…'), "the server's words are what is cut");

    // Names that cannot fit are dropped, not cut, from the next call.
    let (server, tool) = ("s".repeat(60), "t".repeat(300));
    let error = rejection(&server, &tool, &"é".repeat(500));
    assert!(error.len() <= max, "{} bytes", error.len());
    assert!(
        error.ends_with(&format!(
            ". Next: call mcp_list_tools with server \"{server}\" to see its tools."
        )),
        "{error}"
    );
    assert!(!error.contains("ttt"), "{error}");
    // A server id too long to fit is dropped as well.
    let huge = "s".repeat(500);
    let error = rejection(&huge, &tool, "boom");
    assert!(error.len() <= max, "{} bytes", error.len());
    assert!(
        error.ends_with(". Next: call mcp_list_servers to see the servers."),
        "{error}"
    );

    for error in [
        unknown_tool(&server, &tool),
        unknown_tool(&huge, &tool),
        clean_name_wanted(&server, &tool, &"c".repeat(250)),
        clean_name_wanted(&huge, &tool, &"c".repeat(250)),
        is_error_reply(&huge),
    ] {
        assert!(error.len() <= max, "{} bytes: {error}", error.len());
        assert!(!error.contains('…') && !error.contains("ttt"), "{error}");
        assert!(error.ends_with('.'), "{error}");
    }
    // The server's words are what is cut, never the call.
    let error = refusal(&huge, &"é".repeat(500));
    assert!(
        error.len() <= max && error.ends_with(". Next: call mcp_list_servers to see the servers.")
    );

    // A long line copied and a short name to pass: the line is given up first.
    assert_eq!(
        clean_name_wanted("fixture", &format!("echo: {}", "x".repeat(400)), "echo"),
        "No such tool on MCP server \"fixture\". Pass tool \"echo\"."
    );
    // A server that could not be asked promises nothing of the tool.
    assert_eq!(
        refusal("fixture", "boom"),
        "The server refused the call: boom. Next: see the server's tools with mcp_list_tools, \
         server \"fixture\"."
    );
    assert!(!is_error_reply("fixture").contains("schema"));
}

/// A server named by its plugin, by its name inside the plugin or by the
/// spelling its tools' names give it is answered with the name to pass. A name
/// that fits two servers, or none, is sent to the list: no guess.
#[test]
fn an_unknown_server_is_answered_with_the_name_it_meant_or_the_list() {
    use crate::tools::unknown_server;
    let names = ServerNames::from_ids([
        ("fixture", None),
        ("lulu-tavily/lulu-tavily", Some("lulu-tavily")),
        ("acme/search", Some("acme")),
        ("acme/docs", Some("acme")),
    ]);
    let error = |given: &str| unknown_server(given, &names);

    assert_eq!(
        error("search"),
        "No MCP server \"search\". Pass server \"acme/search\"."
    );
    assert_eq!(
        error("acme__search"),
        "No MCP server \"acme__search\". Pass server \"acme/search\"."
    );
    // `acme` has two servers, and `other` is nobody's name.
    for given in ["acme", "other", ""] {
        assert_eq!(
            error(given),
            format!("No MCP server \"{given}\". Next: call mcp_list_servers to see the servers."),
        );
    }

    // A name too long to repeat is given up, never cut; the name to pass stays.
    let long = format!("acme__search{}", "/".repeat(500));
    assert_eq!(
        error(&long),
        "No such MCP server. Next: call mcp_list_servers to see the servers."
    );
    let huge = "s".repeat(500);
    assert_eq!(
        error(&huge),
        "No such MCP server. Next: call mcp_list_servers to see the servers."
    );
    let huge_id = format!("p/{huge}");
    let huge_names = ServerNames::from_ids([(huge_id.as_str(), Some("p"))]);
    let max = capabilities_core::MAX_ERROR_BYTES;
    let error = unknown_server("p", &huge_names);
    assert!(error.len() <= max, "{} bytes", error.len());
    assert_eq!(
        error,
        "No such MCP server. Next: call mcp_list_servers to see the servers."
    );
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

fn capability_publishing(tools: Vec<DiscoveredTool>) -> McpCapability {
    let capability = McpCapability::default();
    capability
        .state
        .write()
        .unwrap_or_else(PoisonError::into_inner)
        .tools = tools;
    capability
}

/// What a `tool` argument names, as the server and the names it may be.
fn named(
    capability: &McpCapability,
    server: Option<&str>,
    tool: &str,
) -> (Option<String>, Vec<String>) {
    let named = capability.named_tool(server, tool);
    (named.server, named.names)
}

fn one(server: Option<&str>, name: &str) -> (Option<String>, Vec<String>) {
    (server.map(str::to_owned), vec![name.to_owned()])
}

#[test]
fn an_mcp_name_resolves_to_its_servers_tool() {
    let capability = capability_publishing(vec![published("A", "x", "mcp__A__x")]);
    assert_eq!(
        named(&capability, Some("A"), "mcp__A__x"),
        one(Some("A"), "x")
    );
    assert_eq!(named(&capability, None, "mcp__A__x"), one(Some("A"), "x"));
    assert_eq!(named(&capability, Some("A"), "x"), one(Some("A"), "x"));
    // Pasted: backticks, a whole line, the mark.
    for pasted in [
        " `mcp__A__x` ",
        "mcp__A__x: Does x",
        "`mcp__A__x: Does x [read-only]`",
        "mcp__A__x [read-only]",
    ] {
        assert_eq!(
            named(&capability, Some("A"), pasted),
            one(Some("A"), "x"),
            "{pasted}"
        );
    }
    // A server's own name in a pasted line, which is not published: both
    // readings are kept, the line first (`mcp_list_tools` reads the listing
    // for the one that is a tool).
    let (server, names) = named(&capability, Some("A"), "raw: Does raw [read-only]");
    assert_eq!(server.as_deref(), Some("A"));
    assert_eq!(names, ["raw: Does raw", "raw"]);
}

/// A server's own tool called as an `mcp__` name of another is its own.
#[test]
fn a_servers_own_tool_is_not_shadowed_by_an_mcp_name() {
    // A has `x` (published as `mcp__A__x`) and a tool literally named
    // `mcp__A__x`.
    let capability = capability_publishing(vec![
        published("A", "x", "mcp__A__x"),
        published("A", "mcp__A__x", "mcp__A__mcp__A__x"),
    ]);
    assert_eq!(
        named(&capability, Some("A"), "mcp__A__x"),
        one(Some("A"), "mcp__A__x"),
        "the literal wins"
    );
    assert_eq!(named(&capability, Some("A"), "x"), one(Some("A"), "x"));

    // B has a tool literally named `mcp__A__x` while A has `x`.
    let capability = capability_publishing(vec![
        published("A", "x", "mcp__A__x"),
        published("B", "mcp__A__x", "mcp__B__mcp__A__x"),
    ]);
    assert_eq!(
        named(&capability, Some("B"), "mcp__A__x"),
        one(Some("B"), "mcp__A__x")
    );
    assert_eq!(
        named(&capability, Some("A"), "mcp__A__x"),
        one(Some("A"), "x")
    );
}

/// `mcp_call_tool` cleans nothing: the text is a published `mcp__` name of the
/// server, which resolves, or it is what is sent.
#[test]
fn the_tool_a_call_sends_is_the_text_given_unless_it_is_the_servers_mcp_name() {
    let capability = capability_publishing(vec![
        published("A", "x", "mcp__A__x"),
        published("A", "mcp__A__x", "mcp__A__mcp__A__x"),
        published("B", "y", "mcp__B__y"),
    ]);
    // The server's own tool of that very name wins over the `mcp__` name.
    assert_eq!(capability.called_tool("A", "mcp__A__x"), "mcp__A__x");
    assert_eq!(capability.called_tool("A", "x"), "x");
    assert_eq!(capability.called_tool("B", "mcp__B__y"), "y");
    // Another server's `mcp__` name is a literal.
    assert_eq!(capability.called_tool("A", "mcp__B__y"), "mcp__B__y");
    // No cleaning: whitespace, backticks, a line and the mark stay.
    for given in [
        " x",
        "`x`",
        "x: Does x",
        "x [read-only]",
        "mcp__A__x: Does x",
    ] {
        assert_eq!(capability.called_tool("A", given), given);
    }
}

/// A server that is not the `mcp__` name's gets the name unchanged; lulu does
/// not send the model to another server.
#[test]
fn a_server_that_is_not_the_mcp_names_is_given_the_name_as_it_is() {
    let capability = capability_publishing(vec![published("A", "x", "mcp__A__x")]);
    assert_eq!(
        named(&capability, Some("B"), "mcp__A__x"),
        one(Some("B"), "mcp__A__x")
    );
    let (server, _) = named(&capability, Some("B"), "mcp__A__x: Does x");
    assert_eq!(server.as_deref(), Some("B"));
    // With no server, the name says it.
    assert_eq!(named(&capability, None, "mcp__A__x"), one(Some("A"), "x"));
    assert_eq!(named(&capability, None, "other"), one(None, "other"));
}

/// Two servers whose listings together are long give each one's count and the
/// servers to ask for; one server named is listed whole, however long.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_listing_of_every_server_too_long_to_show_gives_counts_and_the_servers_to_ask_for() {
    let mut cfg = serde_json::to_value(fixture_config()).unwrap();
    let servers = &mut cfg["capabilities"]["mcp"]["configurations"]["servers"];
    let template = servers["fixture"].clone();
    *servers = json!({});
    for id in ["a", "b"] {
        let mut server = template.clone();
        server["env"][FIXTURE_EXTRA_ENV] = json!("25");
        servers[id] = server;
    }
    let capability = McpCapability::default();
    configure_mcp_state(
        &serde_json::from_value(cfg).unwrap(),
        capability.manager.clone(),
        capability.state.clone(),
        false,
    );
    wait_for_refresh(&capability.state).await;
    let list = tool_named(&capability, "mcp_list_tools");

    let all = run_json(&list, json!({})).await;
    assert_eq!(all["code"], "truncated", "{all}");
    assert_eq!(
        all["next"],
        "Too long to list for every server at once. Call `mcp_list_tools` again with `server` \
         set to one of these names, each with its number of tools: `a` (26), `b` (26)."
    );
    for id in ["a", "b"] {
        assert_eq!(all["data"]["servers"][id], json!({"count": 26}), "{all}");
    }

    // A tool no server has is still said not to exist when the listing is
    // counts only.
    let missing = run_json(&list, json!({"tool": "nope"})).await;
    assert_eq!(missing["code"], "truncated", "{missing}");
    assert!(
        missing["summary"]
            .as_str()
            .unwrap()
            .starts_with("no tool \"nope\" on any of the 2 servers;"),
        "{missing}"
    );
    assert!(
        missing["next"]
            .as_str()
            .unwrap()
            .starts_with("No tool \"nope\" on any of these servers. Too long to list"),
        "{missing}"
    );
    assert_eq!(missing["data"]["servers"]["a"], json!({"count": 26}));

    let one = run_json(&list, json!({"server": "a"})).await;
    assert_eq!(one["code"], "ok", "{one}");
    let entry = &one["data"]["servers"]["a"];
    assert_eq!(entry["count"], 26);
    assert_eq!(entry["tools"].as_str().unwrap().lines().count(), 26);

    capability
        .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// What a weak model reads of each management tool: when to use it, and the
/// next tool to reach for. Pinned word for word.
#[test]
fn the_management_tools_say_when_to_use_them() {
    let capability = McpCapability::default();
    let said: Vec<(String, String)> = capability
        .tools()
        .into_iter()
        .map(|tool| (tool.def.name, tool.def.description))
        .collect();
    let said: Vec<(&str, &str)> = said
        .iter()
        .map(|(name, text)| (name.as_str(), text.as_str()))
        .collect();
    assert_eq!(
        said,
        [
            (
                "mcp_list_servers",
                "List the configured MCP servers and whether each is connected. Use it when an MCP tool fails or is missing."
            ),
            (
                "mcp_list_tools",
                "List the tools of MCP servers, one line each: the name to call, then what it does. Use it to find a tool or, with `tool`, to get one tool's argument schema."
            ),
            (
                "mcp_call_tool",
                "Call an MCP server's tool by server and tool name. Use it for a tool that has no `mcp__` name of its own; get names and argument schemas from `mcp_list_tools`."
            ),
            (
                "mcp_list_resources",
                "List the resources (files, records) MCP servers offer to read. Read one with `mcp_read_resource`."
            ),
            (
                "mcp_read_resource",
                "Read one MCP resource by its URI, taken from `mcp_list_resources`."
            ),
            (
                "mcp_list_prompts",
                "List the prompt templates MCP servers offer. Render one with `mcp_get_prompt`."
            ),
            (
                "mcp_get_prompt",
                "Render one MCP prompt template by name, taken from `mcp_list_prompts`, with its arguments."
            ),
        ]
    );
}
