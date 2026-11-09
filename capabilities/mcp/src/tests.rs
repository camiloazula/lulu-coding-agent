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
use crate::server_config::{file_uri, parse_server_configs};
use crate::transport::{http_transport_config, run_mcp_on_manager};
use crate::{DiscoveredTool, McpCapability, ServerConfig, MAX_TOOL_NAME_LEN};

const FIXTURE_ENV: &str = "LULU_MCP_TEST_FIXTURE";
const FIXTURE_TOOL: &str = "echo";
/// The file the fixture adds a line to each time it starts, when set.
const FIXTURE_STARTS_ENV: &str = "LULU_MCP_TEST_FIXTURE_STARTS";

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
        Ok(ListToolsResult::with_all_items(vec![McpTool::new(
            FIXTURE_TOOL,
            "Echo fixture text.",
            schema,
        )]))
    }

    // Not `async fn`: the body never awaits, and Rust 1.98's clippy
    // (`unused_async_trait_impl`) rejects an `async fn` that doesn't. This is
    // also how `rmcp` writes its own default `call_tool`.
    fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> impl Future<Output = Result<CallToolResponse, McpError>> + Send + '_ {
        assert_eq!(request.name.as_ref(), FIXTURE_TOOL);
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
        let result = if let Some(fixture) = images::fixture_reply(message) {
            fixture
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
/// stay loadable. With a server they are plain advertised tools.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn management_tools_are_deferred_and_unlisted_only_with_no_server() {
    let none = McpCapability::default();
    enable_empty(&none);
    let tools = none.tools();
    assert_eq!(tools.len(), 7, "the seven management tools");
    for tool in &tools {
        assert!(tool.def.deferred, "{} is deferred", tool.def.name);
        assert!(tool.def.unlisted, "{} is unlisted", tool.def.name);
    }

    let some = McpCapability::default();
    configure_mcp_state(
        &fixture_config(),
        some.manager.clone(),
        some.state.clone(),
        false,
    );
    for tool in some.tools() {
        assert!(!tool.def.deferred, "{} is advertised", tool.def.name);
        assert!(!tool.def.unlisted, "{} is listed", tool.def.name);
    }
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
            "error: the folder of this workspace is gone ({}); MCP stdio server `{}` was not started",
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
        error.starts_with("the folder of this workspace is gone"),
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
    let discovered: Vec<DiscoveredTool> = tools
        .into_iter()
        .map(|t| discovered_tool("srv.with.dots", false, t))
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
    assert_eq!(deduped[0].exposed_name, "mcp__srv_with_dots__weather_get");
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
    let discovered = discovered_tool("srv", false, McpTool::new("search", "finds", schema));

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
    assert!(!discovered_tool("slack", false, tool).read_only);
}

#[test]
fn trusted_tool_can_use_read_only_hint() {
    let tool = McpTool::new("search", "", JsonObject::new())
        .with_annotations(rmcp::model::ToolAnnotations::new().read_only(true));
    assert!(discovered_tool("slack", true, tool).read_only);
}

/// The permission gate reads an MCP call's `url`, `uri` and `href` arguments
/// by the names `capabilities-core` spells once (#629): a discovered tool is
/// `mcp__server__tool`, and `mcp_call_tool` carries the called tool's
/// arguments in `arguments`. The gate and this capability cannot disagree.
#[test]
fn the_gate_reads_an_mcp_call_by_the_names_this_capability_gives_its_tools() {
    let dynamic = McpCapability::default().dynamic_tool(discovered_tool(
        "fetch",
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

/// A plugin's servers join the user's under `<plugin>/<server>`, are never
/// trusted, and never replace a server the user configured under that name.
#[test]
fn a_plugins_server_joins_the_configured_ones_and_never_shadows_one() {
    let manager = McpManager::new();
    manager.set_plugin_servers(Some(Arc::new(StubPlugins(vec![
        plugin_http("acme", "search"),
        plugin_http("acme", "other"),
    ]))));
    let cfg: config::Config = serde_yaml::from_str(
        r"
capabilities:
  mcp:
    configurations:
      servers:
        acme/search:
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
        ["acme/other", "acme/search", "mine"]
    );
    let ServerConfig::Http { url, .. } = &servers["acme/search"] else {
        panic!("http");
    };
    assert_eq!(url, "https://user.example.test/mcp", "the user's wins");
    assert_eq!(servers["acme/search"].plugin(), None);
    assert!(servers["acme/search"].trusted());
    assert_eq!(servers["acme/other"].plugin(), Some("acme"));
    assert!(
        !servers["acme/other"].trusted(),
        "a plugin's server is never trusted"
    );
    assert_eq!(servers["mine"].plugin(), None);

    // With MCP switched off there are no servers at all, a plugin's included.
    let mut off = cfg;
    off.capabilities.get_mut("mcp").unwrap().enabled = false;
    assert!(manager.server_configs(&off, &off).is_empty());
}

/// The discovery of the tools: a user's server gets a contested name before a
/// plugin's does, whichever finishes first.
#[test]
fn a_plugin_server_cannot_take_a_tool_name_a_user_server_has() {
    let tool = |server: &str| DiscoveredTool {
        server: server.to_owned(),
        original_name: "x".to_owned(),
        exposed_name: "mcp__a_b__x".to_owned(),
        description: String::new(),
        parameters: json!({}),
        read_only: false,
    };
    // `a/b` (a plugin's) and `a_b` (the user's) sanitize to the same name.
    let mut tools = vec![tool("a/b"), tool("a_b")];
    let plugin_ids: HashSet<String> = HashSet::from(["a/b".to_owned()]);
    crate::transport::order_for_dedupe(&mut tools, &plugin_ids);
    let tools = dedupe_exposed_tool_names(tools);
    assert_eq!(tools[0].server, "a_b");
    assert_eq!(tools[0].exposed_name, "mcp__a_b__x");
    assert_eq!(tools[1].exposed_name, "mcp__a_b__x_2");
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
mod secrets;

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
    assert_eq!(data["servers"]["fixture"]["tools"][0]["name"], "echo");
    assert_eq!(
        data["servers"]["fixture"]["wrapper_prefix"],
        "mcp__fixture__"
    );
    assert!(
        data["servers"]["fixture"]["tools"][0]
            .get("input_schema")
            .is_none(),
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
    let tool = &one["data"]["servers"]["fixture"]["tools"][0];
    assert_eq!(tool["name"], "echo");
    assert_eq!(
        tool["input_schema"]["properties"]["message"]["type"],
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
