//! Web search through a real search plugin's declaration: lulu ships no search of its own, a search plugin offers
//! `web_search`, and the model must see the contract's tool. The plugin is
//! `lulu-tavily`, whose key is required: with none a call is refused before it
//! reaches the server, and with one it goes through.
//!
//! The test is **skipped** (it prints why and passes) unless
//! `LULU_LIVE_PLUGINS` names a checkout of the plugins repository whose
//! `index.json` and `lulu-tavily/` are committed. It needs no network and
//! never starts the plugin's own server (`node server/main.mjs`): the plugin
//! is installed by name from that checkout used as the registry (`file://`),
//! and then the installed copy's `mcp.json` is pointed at this repository's
//! own test MCP server, serving the search tool, under the name the plugin's
//! alias gives it, with `query` and `max_results`. Everything else is
//! the plugin's own: its `web_search` alias in `dev.lulu/hooks.json` is what
//! the bundle publishes.
//!
//! ```text
//! LULU_LIVE_PLUGINS=/path/to/lulu-coding-agents-plugins \
//!   cargo test -p capability-plugins --test parity_search_plugin -- --nocapture
//! ```
//!
//! It asserts, through the real bundle assembly: with no search plugin the
//! model's tools hold no `web_search`; with `lulu-tavily` installed the
//! tool is there, equal to the contract in `capabilities-core` (description,
//! schema, flags, display); a call with no key kept is refused with the key's
//! label and where to set it, and never reaches the server; and with the key
//! kept, a call with `query` and `max_results` reaches the server under the
//! arguments the plugin declares.
//!
//! Nothing here touches the developer's own folders: the Lulu home and the
//! workspace are temporary.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stderr,
    reason = "tests: a failed step should fail the test loudly, and a skip says why"
)]

mod agreed;
#[expect(dead_code, reason = "this test uses only some of the live helpers")]
mod live_support;
#[expect(dead_code, reason = "each test target uses its own part of it")]
mod support;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use agent::AgentBundle;
use capabilities_core::workspace_fs::slash_spelled;
use capabilities_core::{CanonicalTool, Capability as _, CapabilityContext, Lifecycle};
use capability_plugins::install;
use capability_plugins::{PluginsCapability, RootSpec, Roots, Scope, Source};
use config::credentials::{mcp_server_account, CredentialStore as _, MemoryStore, SecretString};
use config::{Config, Profile, StorageDirs};
use live_support::NoModel;
use model::Tool;
use serde_json::{json, Value};
use tempfile::TempDir;

/// The search plugin the test installs.
const PLUGIN: &str = "lulu-tavily";

/// The plugins checkout to use, or why the test is skipped.
fn checkout() -> Result<PathBuf, String> {
    let path = std::env::var_os("LULU_LIVE_PLUGINS")
        .map(PathBuf::from)
        .ok_or("LULU_LIVE_PLUGINS is not set")?;
    if !path.join("index.json").is_file() {
        return Err(format!("{} has no index.json", path.display()));
    }
    if !path.join(PLUGIN).join("dev.lulu/hooks.json").is_file() {
        return Err(format!("{} has no {PLUGIN}", path.display()));
    }
    Ok(path)
}

/// One assembly of the agent with MCP and plugins, as `lulu` registers them,
/// reading the servers' keys from `store`.
fn build(
    home: &TempDir,
    mcp: &Arc<capability_mcp::McpCapability>,
    plugins: &Arc<PluginsCapability>,
    store: &Arc<MemoryStore>,
) -> AgentBundle {
    let mut cfg = Config::default();
    cfg.set_profile(Profile::Off);
    agent::AgentBuilder::new()
        .config(cfg)
        .own_model(Arc::new(NoModel))
        .storage(StorageDirs::at(home.path()))
        .secret_store(store.clone())
        .capability_arc(mcp.clone())
        .capability_arc(plugins.clone())
        .build()
        .expect("the agent builds")
}

fn web_search_defs(bundle: &AgentBundle) -> Vec<model::ToolDef> {
    bundle
        .runner
        .tool_defs()
        .into_iter()
        .filter(|def| def.name == "web_search")
        .collect()
}

/// Wait for the background discovery of the last build to finish.
fn settled(mcp: &capability_mcp::McpCapability) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while mcp
        .server_statuses()
        .iter()
        .any(|server| server.status == "discovering")
    {
        assert!(Instant::now() < deadline, "discovery never finished");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_search_plugin_serves_the_contract_and_without_one_there_is_none() {
    let registry = match checkout() {
        Ok(path) => path,
        Err(why) => {
            eprintln!("skipped: {why}");
            return;
        }
    };
    let home = TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    StorageDirs::set_lulu_home_override(home.path())
        .expect("nothing in this test process picked a Lulu home first");

    // No search plugin installed: lulu ships no search of its own, so the
    // request carries no `web_search`, before and after discovery.
    let mcp = capability_mcp::McpCapability::shared();
    let plugins = Arc::new(PluginsCapability::with_storage(StorageDirs::at(
        home.path(),
    )));
    let store = Arc::new(MemoryStore::new());
    let bare = build(&home, &mcp, &plugins, &store);
    settled(&mcp);
    assert!(web_search_defs(&bare).is_empty(), "before discovery");
    let bare = build(&home, &mcp, &plugins, &store);
    assert!(
        web_search_defs(&bare).is_empty(),
        "with no plugin that aliases web_search"
    );
    let (_, request_tools) = bare
        .runner
        .preview_request(&bare.session_context("preview"), &[])
        .await;
    assert!(
        request_tools.iter().all(|def| def.name != "web_search"),
        "the model's request carries none"
    );

    let installed = install_the_plugin(&registry, &home).await;

    let key = swap_in_the_test_server(&installed);

    // A fresh session: the plugin owns `web_search`, and once its server is
    // listed the tool is the contract's, whoever serves it.
    let mcp = capability_mcp::McpCapability::shared();
    // A test binary cannot be the sandbox's launcher.
    let plugins =
        Arc::new(PluginsCapability::with_storage(StorageDirs::at(home.path())).without_sandbox());
    let store = Arc::new(MemoryStore::new());
    let _first = build(&home, &mcp, &plugins, &store);
    settled(&mcp);
    the_server_goes_by_the_plugins_name(&mcp, &key.server);
    let bundle = build(&home, &mcp, &plugins, &store);
    web_search_is_the_contract(&bundle).await;

    let alias = without_a_key_the_call_is_refused(&mcp, &home, &key.label, &key.account).await;

    with_the_key_the_call_reaches_the_server(&alias, &store, &home, &key.account).await;
    mcp.shutdown(capabilities_core::SessionEndReason::AgentShutdown)
        .await;
}

/// What the plugin declares of its server's key: the server it is for, its
/// label, and the account the credential store keeps it under.
struct DeclaredKey {
    server: String,
    label: String,
    account: String,
}

/// `lulu plugin add` [`PLUGIN`] into `home`, with the checkout at `registry`
/// as the registry: the folder it is installed in.
async fn install_the_plugin(registry: &Path, home: &TempDir) -> PathBuf {
    // `lulu plugin add lulu-tavily`, with the checkout as the registry.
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
    // `file:///C:/…` on Windows.
    let root = if cfg!(windows) { "/" } else { "" };
    let address = format!("file://{root}{}", slash_spelled(registry));
    let report = agreed::install(install::PrepareRequest {
        source: &Source::Name {
            name: PLUGIN.to_owned(),
            tag: None,
        },
        registry: &address,
        roots: &roots,
        scope: Scope::Global,
        force: false,
        sandbox: None,
        pins: &std::collections::HashMap::new(),
    })
    .await
    .expect("the search plugin installs from the registry");
    assert!(!report.failed(), "{report:?}");
    let installed = home.path().join("plugins").join(PLUGIN);
    assert!(installed.join("plugin.json").is_file());
    installed
}

/// Swap the server of the plugin `installed` for the test server, and say
/// what the plugin declares of the server's key.
fn swap_in_the_test_server(installed: &Path) -> DeclaredKey {
    // The plugin's own server is swapped for the test server, which answers
    // as a search tool does, under the server and tool names the plugin's
    // alias gives.
    let hooks: Value = serde_json::from_str(
        &std::fs::read_to_string(installed.join("dev.lulu/hooks.json")).unwrap(),
    )
    .unwrap();
    let alias = &hooks["tools"]["web_search"];
    assert_eq!(
        alias["args"],
        json!({"query": "query", "max_results": "max_results"}),
        "the test server takes the contract's argument names"
    );
    let server = alias["server"].as_str().expect("the alias names a server");
    let tool = alias["tool"].as_str().expect("the alias names a tool");
    // The plugin's one server is named like the plugin, so it goes by the
    // plugin's name and its tools have no middle part.
    assert_eq!(server, PLUGIN);
    // The key is required: the stanza does not say `optional`.
    let secret = hooks["secrets"]
        .as_array()
        .and_then(|secrets| secrets.iter().find(|secret| secret["server"] == server))
        .expect("the plugin declares the server's key");
    assert!(
        secret["optional"].as_bool() != Some(true),
        "the key is required: {secret}"
    );
    let variable = secret["env"].as_str().expect("the key names a variable");
    let label = secret["label"].as_str().expect("the key has a label");
    let account = mcp_server_account(&format!("{PLUGIN}/{server}"), variable);
    let declared: Value =
        serde_json::from_str(&std::fs::read_to_string(installed.join("mcp.json")).unwrap())
            .unwrap();
    assert!(declared["mcpServers"][server].is_object(), "{declared}");
    std::fs::create_dir_all(installed.join("bin")).unwrap();
    support::place_program(
        env!("CARGO_BIN_EXE_test_mcp_server"),
        &installed.join("bin/server"),
    );
    let mut swapped = declared;
    swapped["mcpServers"][server]["command"] = json!("./bin/server");
    swapped["mcpServers"][server]["args"] = json!(["search", tool]);
    std::fs::write(installed.join("mcp.json"), swapped.to_string()).unwrap();
    DeclaredKey {
        server: server.to_owned(),
        label: label.to_owned(),
        account,
    }
}

/// `mcp` lists the plugin's one server, `server`, by the plugin's name.
fn the_server_goes_by_the_plugins_name(mcp: &capability_mcp::McpCapability, server: &str) {
    let statuses = mcp.server_statuses();
    assert_eq!(statuses.len(), 1, "{statuses:?}");
    assert_eq!(statuses[0].id, format!("{PLUGIN}/{server}"));
    assert_eq!(statuses[0].name, PLUGIN);
    assert_eq!(statuses[0].status, "ok", "{statuses:?}");
}

/// `bundle` offers the model one `web_search`, the contract's.
async fn web_search_is_the_contract(bundle: &AgentBundle) {
    let defs = web_search_defs(bundle);
    assert_eq!(defs.len(), 1, "exactly one web_search: {defs:?}");
    let contract = CanonicalTool::WebSearch.tool_def();
    assert_eq!(
        serde_json::to_value(&defs[0]).unwrap(),
        serde_json::to_value(&contract).unwrap(),
        "name, description, schema and deferral are the contract's"
    );
    assert_eq!(defs[0].display, contract.display);
    // And the model's request carries that one tool, as it does the others.
    let (_, request_tools) = bundle
        .runner
        .preview_request(&bundle.session_context("preview"), &[])
        .await;
    let in_request: Vec<&model::ToolDef> = request_tools
        .iter()
        .filter(|def| def.name == "web_search")
        .collect();
    assert_eq!(in_request.len(), 1, "{in_request:?}");
    assert_eq!(
        serde_json::to_value(in_request[0]).unwrap(),
        serde_json::to_value(&contract).unwrap(),
        "the request's web_search is the contract's"
    );
}

/// With no key kept, a call of the alias `mcp` publishes is refused before
/// it reaches the server, with the key's `label` and its `account`: the alias.
async fn without_a_key_the_call_is_refused(
    mcp: &capability_mcp::McpCapability,
    home: &TempDir,
    label: &str,
    account: &str,
) -> Tool<CapabilityContext> {
    // With no key kept the call is refused before it reaches the server, with
    // the label and where to set the key.
    let alias = mcp
        .tools()
        .into_iter()
        .find(|tool| tool.def.name == "web_search")
        .expect("the alias is published");
    let refused = (alias.handler)(
        CapabilityContext::detached(),
        json!({"query": "rust async", "max_results": 3}),
    )
    .await
    .unwrap_err()
    .to_string();
    assert!(
        refused.contains(&format!("{label} is not set")),
        "{refused}"
    );
    assert!(
        refused.contains(&format!("lulu keys set \"{account}\"")),
        "{refused}"
    );
    assert!(
        !home
            .path()
            .join("plugins/data")
            .join(PLUGIN)
            .join("args")
            .exists(),
        "the server never saw the call"
    );
    alias
}

/// With the key kept in `store` under `account`, a call of `alias` reaches
/// the server in `home` under the arguments the plugin declares.
async fn with_the_key_the_call_reaches_the_server(
    alias: &Tool<CapabilityContext>,
    store: &MemoryStore,
    home: &TempDir,
    account: &str,
) {
    // With the key kept, a call reaches the server under the arguments the
    // plugin declares.
    store
        .set(
            account,
            &SecretString::from("test-key-for-the-fixture".to_owned()),
        )
        .unwrap();
    let said = (alias.handler)(
        CapabilityContext::detached(),
        json!({"query": "rust async", "max_results": 3}),
    )
    .await
    .unwrap();
    let args = std::fs::read_to_string(home.path().join("plugins/data").join(PLUGIN).join("args"))
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(args.lines().next().unwrap()).unwrap(),
        json!({"query": "rust async", "max_results": 3}),
        "{said}"
    );
    assert!(said.contains("Search result for"), "{said}");
}
