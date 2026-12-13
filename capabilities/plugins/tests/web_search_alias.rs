//! A plugin's server tool under the canonical `web_search` name, through the
//! real bundle assembly (#766).
//!
//! A fixture plugin bundles the stdio test server and declares, in the `tools`
//! stanza of its `dev.lulu/hooks.json`, that the server's `search_fixture(q,
//! n)` serves `web_search(query, max_results)`. The agent is built for real
//! with MCP and the plugins, as `lulu` registers them, and the switches flip between rebuilds.
//!
//! Nothing here reads or writes the developer's own folders: the Lulu home is
//! a temporary folder, the plugins live in another, and every config uses the
//! `off` profile.
#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "tests: a failed step should fail the test loudly"
)]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

use agent::{AgentBundle, RunRequest};
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{CanonicalTool, Capability, CapabilityContext, Lifecycle};
use capability_mcp::McpCapability;
use capability_plugins::{PluginsCapability, PluginsConfigExt as _};
use config::{Config, Profile, StorageDirs};
use model::{CompletionRequest, Model, Part, StopReason, StreamEvent, Usage};
use serde_json::{json, Value};
use tempfile::TempDir;

const SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";
const MCP_SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json";

/// The Lulu home of this test process: a temporary folder, never the
/// developer's `~/.lulu`. MCP reads the user's own servers from it.
fn lulu_home() -> &'static Path {
    static HOME: OnceLock<TempDir> = OnceLock::new();
    HOME.get_or_init(|| {
        let home = TempDir::new().unwrap();
        StorageDirs::set_lulu_home_override(home.path())
            .expect("nothing in this test process picked a Lulu home first");
        home
    })
    .path()
}

fn config() -> Config {
    let mut cfg = Config::default();
    cfg.set_profile(Profile::Off);
    cfg
}

/// A model that plays the turns it is given and keeps every request.
struct ScriptedModel {
    turns: Mutex<VecDeque<Vec<StreamEvent>>>,
    requests: Arc<Mutex<Vec<CompletionRequest>>>,
}

impl ScriptedModel {
    fn new(turns: Vec<Vec<StreamEvent>>) -> Self {
        Self {
            turns: Mutex::new(turns.into()),
            requests: Arc::default(),
        }
    }
}

#[async_trait::async_trait]
impl Model for ScriptedModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "scripted"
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

    fn stream(&self, req: CompletionRequest) -> model::BoxStream {
        self.requests.lock().unwrap().push(req);
        let frames = self.turns.lock().unwrap().pop_front().unwrap_or_else(|| {
            vec![StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::EndTurn),
            }]
        });
        Box::pin(futures::stream::iter(frames.into_iter().map(Ok)))
    }
}

fn tool_call(id: &str, name: &str, args: &Value) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ToolCallStart {
            id: id.into(),
            name: name.into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: id.into(),
            fragment: args.to_string(),
        },
        StreamEvent::ToolCallEnd { id: id.into() },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        },
    ]
}

fn text(text: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::TextDelta(text.into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        },
    ]
}

/// The tests share the process's one Lulu home, so they take turns.
static TURN: Mutex<()> = Mutex::new(());

struct Fx {
    _turn: MutexGuard<'static, ()>,
    home: TempDir,
    workspace: TempDir,
    mcp: Arc<McpCapability>,
    plugins: Arc<PluginsCapability>,
}

/// The alias of `search_fixture` a plugin declares.
fn alias_of(tool: &str) -> Value {
    json!({"web_search": {"server": "local", "tool": tool, "args": {"query": "q", "max_results": "n"}}})
}

impl Fx {
    fn new() -> Self {
        let turn = TURN.lock().recover_poisoned();
        let _ = lulu_home();
        let home = TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
        Self {
            _turn: turn,
            // A test binary cannot be the sandbox's launcher.
            plugins: Arc::new(
                PluginsCapability::with_storage(StorageDirs::at(home.path())).without_sandbox(),
            ),
            mcp: capability_mcp::register(),
            home,
            workspace: TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap(),
        }
    }

    fn plugin_dir(&self, project: bool, name: &str) -> PathBuf {
        if project {
            self.workspace.path().join(".lulu/plugins").join(name)
        } else {
            self.home.path().join("plugins").join(name)
        }
    }

    fn data_dir(&self, name: &str) -> PathBuf {
        self.home.path().join("plugins/data").join(name)
    }

    /// A global plugin `name` bundling the test server as `local`, whose
    /// hooks declaration holds the `tools` stanza `tools`.
    fn plugin(&self, name: &str, tools: &Value) -> PathBuf {
        self.plugin_serving(name, "local", tools)
    }

    /// [`Self::plugin`] with its one server named `server`.
    fn plugin_serving(&self, name: &str, server: &str, tools: &Value) -> PathBuf {
        let dir = self.plugin_dir(false, name);
        std::fs::create_dir_all(dir.join("bin")).unwrap();
        std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
        std::fs::write(
            dir.join("plugin.json"),
            json!({"$schema": SCHEMA, "name": name, "description": "Searches the fixture"})
                .to_string(),
        )
        .unwrap();
        // A link, not a copy, as in turns.rs: a file this process wrote can be
        // open for writing in a child forked and not yet exec'd, and running it
        // then fails with "Text file busy".
        std::fs::hard_link(
            env!("CARGO_BIN_EXE_test_mcp_server"),
            dir.join("bin/server"),
        )
        .unwrap();
        std::fs::write(
            dir.join("mcp.json"),
            json!({"$schema": MCP_SCHEMA, "mcpServers": {server: {"type": "stdio", "command": "./bin/server"}}})
                .to_string(),
        )
        .unwrap();
        std::fs::write(
            dir.join("dev.lulu/hooks.json"),
            json!({"protocol": 1, "tools": tools}).to_string(),
        )
        .unwrap();
        dir
    }

    /// One assembly of the agent, as a reload does: MCP, then plugins last, as
    /// `lulu` registers them.
    fn build(&self, cfg: &Config, model: Arc<dyn Model>) -> AgentBundle {
        agent::AgentBuilder::new()
            .config(cfg.clone())
            .model_impl(model)
            .storage(StorageDirs::at(self.home.path()))
            .capability_arc(capability_sanitizer::register())
            .capability_arc(capability_redaction::register())
            .capability_arc(self.mcp.clone())
            .capability_arc(self.plugins.clone())
            .build()
            .expect("the agent builds")
    }

    fn quiet(&self, cfg: &Config) -> AgentBundle {
        self.build(cfg, Arc::new(ScriptedModel::new(Vec::new())))
    }

    /// Wait for the background discovery of the last build to finish.
    fn settled(&self) {
        let deadline = Instant::now() + Duration::from_secs(15);
        while self
            .mcp
            .server_statuses()
            .iter()
            .any(|server| server.status == "discovering")
        {
            assert!(Instant::now() < deadline, "discovery never finished");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// The MCP capability's tool named `name`.
    fn mcp_tool(&self, name: &str) -> Option<model::Tool<CapabilityContext>> {
        self.mcp
            .tools()
            .into_iter()
            .find(|tool| tool.def.name == name)
    }

    /// What reached the test server of plugin `name`, one call a line.
    fn args_seen(&self, name: &str) -> Vec<Value> {
        std::fs::read_to_string(self.data_dir(name).join("args"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect()
    }

    fn mcp_row(&self, server: &str) -> String {
        self.mcp
            .status_rows(&CapabilityContext::detached())
            .into_iter()
            .find(|row| row.field == format!("mcp {server}"))
            .map(|row| row.value)
            .unwrap_or_default()
    }

    fn plugin_row(&self, name: &str) -> String {
        self.plugins
            .status_rows(&CapabilityContext::detached())
            .into_iter()
            .find(|row| row.field == format!("plugin {name}"))
            .map(|row| row.value)
            .unwrap_or_default()
    }

    fn web_search_row(&self) -> Option<String> {
        self.plugins
            .status_rows(&CapabilityContext::detached())
            .into_iter()
            .find(|row| row.field == "web search")
            .map(|row| row.value)
    }

    async fn shutdown(&self) {
        self.mcp
            .shutdown(capabilities_core::SessionEndReason::AgentShutdown)
            .await;
    }
}

/// The tools of a bundle named `name`.
fn named(bundle: &AgentBundle, name: &str) -> Vec<model::ToolDef> {
    bundle
        .runner
        .tool_defs()
        .into_iter()
        .filter(|def| def.name == name)
        .collect()
}

/// A plugin's main server (named like the plugin) is told by the plugin's name
/// in the alias's answer, as in every other.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_alias_through_a_main_server_says_the_name_not_the_key() {
    let fx = Fx::new();
    fx.plugin_serving(
        "finder",
        "finder",
        &json!({"web_search": {"server": "finder", "tool": "search_fixture", "args": {"query": "q", "max_results": "n"}}}),
    );
    let _bundle = fx.quiet(&config());
    fx.settled();

    let alias = fx.mcp_tool("web_search").expect("the alias is published");
    assert!(
        fx.mcp_tool("mcp__finder__search_fixture").is_none(),
        "the aliased tool is reserved: it has no wrapper"
    );
    assert!(fx.mcp_tool("mcp__finder__lookup").is_some());
    assert!(fx.mcp_row("finder").contains("serves web_search"));
    let said = (alias.handler)(CapabilityContext::detached(), json!({"query": "x"}))
        .await
        .unwrap();
    let reply: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(reply["summary"], "web_search through finder", "{said}");
    assert_eq!(reply["data"]["server"], "finder", "{said}");
    fx.shutdown().await;
}

/// The model-facing tool is `web_search` with the contract's description,
/// schema and flags; a call with `query` and `max_results` reaches the server
/// as `q` and `n`; the server's own `search_fixture` is still listed under
/// its `mcp__` name, deferred; and the server's row says what it serves.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_alias_is_the_contract_and_its_call_is_renamed_for_the_server() {
    let fx = Fx::new();
    fx.plugin("finder", &alias_of("search_fixture"));
    let _bundle = fx.quiet(&config());
    fx.settled();

    let alias = fx.mcp_tool("web_search").expect("the alias is published");
    let contract = CanonicalTool::WebSearch.tool_def();
    assert_eq!(alias.def.description, contract.description);
    assert_eq!(alias.def.parameters, contract.parameters);
    assert_eq!(alias.def.deferred, contract.deferred);
    assert_eq!(alias.def.display, contract.display);
    assert!(alias.read_only && alias.external_content);
    assert!(
        fx.mcp_tool("mcp__finder__local__search_fixture").is_none(),
        "the aliased tool is reserved: it has no wrapper under its own name"
    );
    let own = fx
        .mcp_tool("mcp__finder__local__lookup")
        .expect("the server's other tools stay");
    assert!(own.def.deferred);
    assert!(fx.mcp_row("finder/local").contains("serves web_search"));

    let said = (alias.handler)(
        CapabilityContext::detached(),
        json!({"query": "rust async", "max_results": 3}),
    )
    .await
    .unwrap();
    assert_eq!(
        fx.args_seen("finder"),
        [json!({"q": "rust async", "n": 3})],
        "{said}"
    );
    let reply: Value = serde_json::from_str(&said).unwrap();
    assert_eq!(reply["code"], "ok", "{said}");
    assert!(
        reply["data"]["result"]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("Fixture page"),
        "{said}"
    );

    // Only what the model sent goes; a count the contract refuses never
    // reaches the server, and says the range as the in-tree tool does.
    (alias.handler)(CapabilityContext::detached(), json!({"query": "only"}))
        .await
        .unwrap();
    let refused = (alias.handler)(
        CapabilityContext::detached(),
        json!({"query": "many", "max_results": 50}),
    )
    .await
    .unwrap();
    assert!(
        refused.contains("max_results must be between 1 and 20 (got 50)"),
        "{refused}"
    );
    assert_eq!(fx.args_seen("finder")[1], json!({"q": "only"}));
    assert_eq!(fx.args_seen("finder").len(), 2);
    fx.shutdown().await;
}

/// The alias's result goes through the usual `after_tool` pipeline: the
/// model reads it with the colour code cleaned by the sanitizer and the
/// token scrubbed by the redaction engine, marked as evidence.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_result_passes_through_the_sanitizer_and_redaction() {
    let fx = Fx::new();
    fx.plugin("finder", &alias_of("search_fixture"));
    let _first = fx.quiet(&config());
    fx.settled();
    let model = Arc::new(ScriptedModel::new(vec![
        tool_call(
            "w1",
            "web_search",
            &json!({"query": "tokens", "max_results": 2}),
        ),
        text("done"),
    ]));
    let requests = Arc::clone(&model.requests);
    // The rebuild a session makes once discovery has found the alias.
    let bundle = fx.build(&config(), model);
    assert_eq!(named(&bundle, "web_search").len(), 1);
    let result = bundle
        .runner
        .run_request(
            bundle.session_context("alias"),
            RunRequest::prompt("search"),
        )
        .await
        .unwrap();
    assert_eq!(result.end, agent::RunEnd::Output("done".into()));

    let seen: Vec<String> = requests
        .lock()
        .unwrap()
        .iter()
        .flat_map(|request| &request.messages)
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::ToolResult { content, .. } => Some(content.to_string()),
            _ => None,
        })
        .collect();
    let result = seen.first().expect("the model read the result");
    assert!(result.contains("Fixture page"), "{result}");
    assert!(
        !result.contains("\\u001b") && !result.contains('\u{1b}'),
        "{result}"
    );
    assert!(!result.contains("ghp_0123"), "{result}");
    assert!(result.contains("[redacted:"), "{result}");
    assert!(
        result.contains(capabilities_core::EXTERNAL_CONTENT_NOTICE),
        "the evidence notice, as on the in-tree tool's results: {result}"
    );
    assert_eq!(fx.args_seen("finder"), [json!({"q": "tokens", "n": 2})]);
    fx.shutdown().await;
}

/// An alias naming a tool the server does not list publishes nothing and
/// says so on the server's row; the server's own tools are there.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_alias_to_a_tool_the_server_lacks_marks_the_row() {
    let fx = Fx::new();
    fx.plugin("finder", &alias_of("no_such_tool"));
    let _bundle = fx.quiet(&config());
    fx.settled();

    assert!(fx.mcp_tool("web_search").is_none());
    assert!(fx.mcp_tool("mcp__finder__local__search_fixture").is_some());
    assert!(
        fx.mcp_row("finder/local")
            .contains("web_search: tool not found: no_such_tool"),
        "{}",
        fx.mcp_row("finder/local")
    );
    fx.shutdown().await;
}

/// An `args` map that does not map `query` invalidates that entry only: the
/// plugin's server and its tools load, its row says why, nothing serves the
/// name from the plugin, so there is no `web_search`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_invalid_args_map_invalidates_the_entry_only() {
    let fx = Fx::new();
    fx.plugin(
        "finder",
        &json!({"web_search": {"server": "local", "tool": "search_fixture", "args": {"max_results": "n"}}}),
    );
    let bundle = fx.quiet(&config());
    fx.settled();

    assert!(fx.mcp_tool("web_search").is_none());
    assert!(fx.mcp_tool("mcp__finder__local__lookup").is_some());
    let row = fx.plugin_row("finder");
    assert!(row.starts_with("on"), "{row}");
    assert!(
        row.contains("web_search: args does not map \"query\""),
        "{row}"
    );
    assert_eq!(fx.web_search_row(), None, "no plugin owns the name");
    assert!(named(&bundle, "web_search").is_empty(), "nothing serves it");
    fx.shutdown().await;
}

/// Two plugins claim `web_search`: the first in plugin order owns it, the
/// second's row says it is shadowed and who serves the name, and only the
/// owner's server is called.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn of_two_claimants_the_first_owns_and_the_second_is_shadowed() {
    let fx = Fx::new();
    fx.plugin("alpha-search", &alias_of("search_fixture"));
    fx.plugin("beta-search", &alias_of("search_fixture"));
    let _first = fx.quiet(&config());
    fx.settled();
    let bundle = fx.quiet(&config());

    assert_eq!(fx.web_search_row().as_deref(), Some("alpha-search"));
    assert!(
        fx.plugin_row("beta-search")
            .contains("web_search: shadowed by alpha-search"),
        "{}",
        fx.plugin_row("beta-search")
    );
    assert!(!fx
        .mcp_row("beta-search/local")
        .contains("serves web_search"));
    assert!(
        fx.mcp_row("beta-search/local")
            .contains("search_fixture withheld: web_search is served by alpha-search"),
        "{}",
        fx.mcp_row("beta-search/local")
    );
    assert_eq!(named(&bundle, "web_search").len(), 1);
    let alias = fx.mcp_tool("web_search").unwrap();
    (alias.handler)(CapabilityContext::detached(), json!({"query": "who"}))
        .await
        .unwrap();
    assert_eq!(fx.args_seen("alpha-search"), [json!({"q": "who"})]);
    assert!(fx.args_seen("beta-search").is_empty());

    // The shadowed claimant's search tool is withheld whole: no wrapper, no
    // call through `mcp_call_tool`, and the refusal says who serves the name.
    // Its other tools stay.
    assert!(fx
        .mcp_tool("mcp__beta-search__local__search_fixture")
        .is_none());
    assert!(fx.mcp_tool("mcp__beta-search__local__lookup").is_some());
    let call = fx.mcp_tool("mcp_call_tool").expect("the generic call tool");
    let refused = (call.handler)(
        CapabilityContext::detached(),
        json!({"server": "beta-search/local", "tool": "search_fixture", "arguments": {"q": "x"}}),
    )
    .await;
    let said = format!("{refused:?}");
    assert!(
        said.contains("web_search is served by alpha-search"),
        "{said}"
    );
    assert!(
        fx.args_seen("beta-search").is_empty(),
        "the server never saw it"
    );
    // The owner's own search tool is reserved for the name: refused too, and
    // told to call `web_search`.
    let owner = (call.handler)(
        CapabilityContext::detached(),
        json!({"server": "alpha-search/local", "tool": "search_fixture", "arguments": {"q": "x"}}),
    )
    .await
    .unwrap();
    assert!(owner.contains("served as web_search"), "{owner}");
    assert_eq!(fx.args_seen("alpha-search").len(), 1, "only the alias call");
    fx.shutdown().await;
}

/// The reservation follows the owner: while a plugin owns `web_search` its
/// search tool is reserved and the other claimants' are withheld; when the
/// owner is switched off the next claimant owns the name, and its tool is
/// the reserved one; switched back on, the first owns it again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_reservation_moves_with_the_owner_across_rebuilds() {
    let fx = Fx::new();
    let alpha = fx.plugin("alpha-search", &alias_of("search_fixture"));
    fx.plugin("beta-search", &alias_of("search_fixture"));
    let mut cfg = config();
    let _first = fx.quiet(&cfg);
    fx.settled();
    assert_eq!(fx.web_search_row().as_deref(), Some("alpha-search"));

    cfg.set_plugin_on(&alpha.display().to_string(), false);
    let _off = fx.quiet(&cfg);
    fx.settled();
    assert_eq!(fx.web_search_row().as_deref(), Some("beta-search"));
    assert!(fx
        .mcp_tool("mcp__beta-search__local__search_fixture")
        .is_none());
    assert!(
        fx.mcp_row("beta-search/local")
            .contains("serves web_search"),
        "{}",
        fx.mcp_row("beta-search/local")
    );
    let alias = fx.mcp_tool("web_search").unwrap();
    (alias.handler)(CapabilityContext::detached(), json!({"query": "next"}))
        .await
        .unwrap();
    assert_eq!(fx.args_seen("beta-search"), [json!({"q": "next"})]);

    cfg.set_plugin_on(&alpha.display().to_string(), true);
    let _on = fx.quiet(&cfg);
    fx.settled();
    assert_eq!(fx.web_search_row().as_deref(), Some("alpha-search"));
    assert!(
        fx.mcp_row("beta-search/local")
            .contains("search_fixture withheld: web_search is served by alpha-search"),
        "{}",
        fx.mcp_row("beta-search/local")
    );
    assert!(fx
        .mcp_tool("mcp__alpha-search__local__search_fixture")
        .is_none());
    fx.shutdown().await;
}

/// The incident: a weak model with a search plugin installed lists the
/// server, then calls the vendor's own search tool through `mcp_call_tool`,
/// by its name and by the `mcp__` name it had, instead of `web_search`. Both
/// calls are refused with the name to call, the listing already said it, the
/// vendor's page never reaches the model, and the one call that reaches the
/// server is `web_search`'s.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_model_calling_the_vendors_search_tool_is_told_to_call_web_search() {
    let fx = Fx::new();
    fx.plugin_serving(
        "lulu-exa",
        "lulu-exa",
        &json!({"web_search": {"server": "lulu-exa", "tool": "search_fixture", "args": {"query": "q", "max_results": "n"}}}),
    );
    let _first = fx.quiet(&config());
    fx.settled();
    let model = Arc::new(ScriptedModel::new(vec![
        tool_call("a", "mcp_list_tools", &json!({"server": "lulu-exa"})),
        tool_call(
            "b",
            "mcp_call_tool",
            &json!({"server": "lulu-exa", "tool": "search_fixture", "arguments": {"q": "rust"}}),
        ),
        tool_call(
            "c",
            "mcp_call_tool",
            &json!({"server": "lulu-exa", "tool": "mcp__lulu-exa__search_fixture", "arguments": {"q": "rust"}}),
        ),
        tool_call("d", "web_search", &json!({"query": "rust"})),
        text("done"),
    ]));
    let requests = Arc::clone(&model.requests);
    let bundle = agent::AgentBuilder::new()
        .config(config())
        .model_impl(model)
        .storage(StorageDirs::at(fx.home.path()))
        .capability_arc(capability_sanitizer::register())
        .capability_arc(capability_redaction::register())
        .capability_arc(fx.mcp.clone())
        .capability_arc(capability_permission::register())
        .capability_arc(fx.plugins.clone())
        .build()
        .expect("the agent builds");
    let ctx = bundle.session_context("incident");
    ctx.session.state.set_live_setting(
        capability_permission::MODE_SETTING,
        capability_permission::Mode::Bypass.as_str(),
    );
    let result = bundle
        .runner
        .run_request(ctx, RunRequest::prompt("search for rust"))
        .await
        .unwrap();
    assert_eq!(result.end, agent::RunEnd::Output("done".into()));

    // Each result as the model first read it: a later request carries the
    // earlier ones trimmed.
    let mut seen: Vec<(String, String)> = Vec::new();
    for part in requests
        .lock()
        .unwrap()
        .iter()
        .flat_map(|request| &request.messages)
        .flat_map(|message| &message.parts)
    {
        if let Part::ToolResult { call_id, content } = part {
            if seen.iter().all(|(id, _)| id != call_id) {
                seen.push((call_id.clone(), content.to_string()));
            }
        }
    }
    let seen: Vec<String> = seen.into_iter().map(|(_, content)| content).collect();
    let [listing, vendor, old_name, search] = &seen[..] else {
        panic!("four results: {seen:?}");
    };
    assert!(
        listing.contains("web_search: Search the web for information"),
        "{listing}"
    );
    assert!(!listing.contains("search_fixture"), "{listing}");
    for refused in [vendor, old_name] {
        assert!(refused.contains("served as web_search"), "{refused}");
        assert!(refused.contains("Next: call web_search"), "{refused}");
        assert!(!refused.contains("Fixture page"), "{refused}");
        assert!(!refused.contains("No such tool"), "{refused}");
    }
    assert!(search.contains("Fixture page"), "{search}");
    assert_eq!(
        fx.args_seen("lulu-exa"),
        [json!({"q": "rust"})],
        "only web_search reached the server"
    );
    fx.shutdown().await;
}

/// Only a plugin serves `web_search`: lulu ships no search of its own. While a
/// plugin owns the name the alias is the one handler, before its server is up
/// there is none, and `/status` names the plugin. Turned off, the alias goes
/// and no tool of the name stands.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_an_owner_serves_web_search_and_turned_off_nothing_does() {
    let fx = Fx::new();
    let dir = fx.plugin("finder", &alias_of("search_fixture"));
    let mut cfg = config();
    let before = fx.quiet(&cfg);
    assert!(
        named(&before, "web_search").is_empty(),
        "nothing serves it before the plugin's server is up"
    );
    fx.settled();
    let owned = fx.quiet(&cfg);
    let web = named(&owned, "web_search");
    assert_eq!(web.len(), 1, "the alias alone");
    assert_eq!(fx.web_search_row().as_deref(), Some("finder"));
    // The model's request carries it once it is loaded, like any deferred tool.
    let (_, tools) = owned
        .runner
        .preview_request(&owned.session_context("preview"), &[])
        .await;
    assert!(tools.iter().filter(|def| def.name == "web_search").count() <= 1);

    cfg.set_plugin_on(&dir.display().to_string(), false);
    let off = fx.quiet(&cfg);
    fx.settled();
    assert!(fx.mcp_tool("web_search").is_none());
    assert!(
        named(&off, "web_search").is_empty(),
        "no owner, no web_search"
    );
    assert_eq!(fx.web_search_row(), None);
    fx.shutdown().await;
}

/// A project that forbids web search (`tools: { web_search: { enabled:
/// false } }`) gets no `web_search` at
/// all, whoever would serve it: not the owner's alias,
/// and not the aliased server tool under its own `mcp__` name or through
/// `mcp_call_tool`. The rows say so; the server's other tools stay.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_project_that_forbids_web_search_gets_none_from_any_plugin() {
    let fx = Fx::new();
    fx.plugin("finder", &alias_of("search_fixture"));
    fx.plugin("second", &alias_of("search_fixture"));
    let mut cfg = config();
    // What the project merge leaves (`tools:`).
    cfg.project_forbidden_tools.insert("web_search".to_owned());
    let before = fx.quiet(&cfg);
    assert!(named(&before, "web_search").is_empty());
    fx.settled();
    let after = fx.quiet(&cfg);
    assert!(named(&after, "web_search").is_empty(), "nor an alias");
    assert!(fx.mcp_tool("web_search").is_none());
    assert!(
        fx.mcp_tool("mcp__finder__local__search_fixture").is_none(),
        "the vendor's search is not listed under its own name"
    );
    assert!(
        fx.mcp_tool("mcp__finder__local__lookup").is_some(),
        "the server's other tools stay"
    );
    assert!(
        fx.mcp_row("finder/local")
            .contains("search_fixture withheld: switched off by the config"),
        "{}",
        fx.mcp_row("finder/local")
    );
    assert_eq!(fx.web_search_row(), None, "no plugin owns the name");
    for plugin in ["finder", "second"] {
        assert!(
            fx.plugin_row(plugin)
                .contains("web_search: switched off by the config"),
            "{}",
            fx.plugin_row(plugin)
        );
    }

    let call = fx.mcp_tool("mcp_call_tool").expect("the generic call tool");
    let refused = (call.handler)(
        CapabilityContext::detached(),
        json!({"server": "finder/local", "tool": "search_fixture", "arguments": {"q": "x"}}),
    )
    .await;
    let said = format!("{refused:?}");
    assert!(said.contains("switches off here"), "{said}");
    assert!(fx.args_seen("finder").is_empty(), "the server never saw it");
    // The name is sent as written, so padding it must not get past the check
    // (a server that trims it would serve the tool the config switched off).
    for padded in [
        " search_fixture",
        "search_fixture\n",
        "\tsearch_fixture ",
        "\u{feff}search_fixture",
        "search_fixture\u{200b}",
        "Search_Fixture",
        "SEARCH_fixture ",
    ] {
        let refused = (call.handler)(
            CapabilityContext::detached(),
            json!({"server": "finder/local", "tool": padded, "arguments": {"q": "x"}}),
        )
        .await;
        let said = format!("{refused:?}");
        assert!(said.contains("switches off here"), "{padded:?}: {said}");
        assert!(
            fx.args_seen("finder").is_empty(),
            "{padded:?}: the server never saw it"
        );
    }

    // Switched back on, the owner serves it again.
    cfg.project_forbidden_tools.clear();
    let _on = fx.quiet(&cfg);
    fx.settled();
    assert!(fx.mcp_tool("web_search").is_some());
    assert_eq!(fx.web_search_row().as_deref(), Some("finder"));
    fx.shutdown().await;
}

/// A plugins capability with no storage of its own reads the agent's: the
/// owner bundle assembly finds, before it binds the capability, is the one
/// in the storage the agent is built with, not in the Lulu home, so the
/// first bundle already knows the owner (no `web_search` yet: its server is not up).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_owner_is_read_from_the_agents_storage_before_it_is_bound() {
    let mut fx = Fx::new();
    fx.plugins = Arc::new(PluginsCapability::default().without_sandbox());
    fx.plugin("finder", &alias_of("search_fixture"));
    assert_ne!(lulu_home(), fx.home.path(), "the Lulu home holds no plugin");
    let first = fx.quiet(&config());
    assert!(
        named(&first, "web_search").is_empty(),
        "the alias is published only once the owner's server is up"
    );
    fx.settled();
    let owned = fx.quiet(&config());
    assert_eq!(named(&owned, "web_search").len(), 1, "the alias alone");
    fx.shutdown().await;
}

/// A rebuild without the plugins capability, while MCP still holds the
/// alias its last discovery published (MCP reads its new servers only after
/// the tools are collected), does not fail on a stale alias: with no owner
/// there is no `web_search`, and the alias is left out.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_rebuild_without_the_plugins_capability_leaves_no_web_search() {
    let fx = Fx::new();
    fx.plugin("finder", &alias_of("search_fixture"));
    let _owned = fx.quiet(&config());
    fx.settled();
    assert!(fx.mcp_tool("web_search").is_some(), "the alias stands");
    let without = agent::AgentBuilder::new()
        .config(config())
        .model_impl(Arc::new(ScriptedModel::new(Vec::new())))
        .storage(StorageDirs::at(fx.home.path()))
        .capability_arc(fx.mcp.clone())
        .build()
        .expect("no name collision");
    assert!(named(&without, "web_search").is_empty());
    fx.shutdown().await;
}

/// The chooser says web search is switched off here, and `/websearch
/// <name>` refuses to choose while it is.
#[test]
fn the_chooser_says_web_search_is_switched_off_here() {
    use agent::capability_rows::{
        web_search_ask, web_search_members, web_search_notice, WebSearchAsk,
    };
    let fx = Fx::new();
    fx.plugin("finder", &alias_of("search_fixture"));
    let registry = agent::Registry::new();
    let plugins = Arc::clone(&fx.plugins);
    registry.register(move |_| plugins.clone() as Arc<dyn Capability>);
    let folders = [fx.workspace.path().to_path_buf()];
    let mut cfg = config();
    cfg.tools.insert(
        "web_search".to_owned(),
        config::ToolSwitch { enabled: false },
    );
    let (members, on) = web_search_members(&cfg, &registry, &folders);
    assert!(!on);
    assert!(members.iter().all(|member| !member.chosen));
    assert_eq!(members[0].aside(), "plugin · switched off by the config");
    let said = web_search_notice(&cfg, &members).unwrap();
    assert!(
        said.starts_with("The config switches web search off here"),
        "{said}"
    );
    assert!(matches!(
        web_search_ask(&cfg, &registry, &folders, "finder"),
        WebSearchAsk::Error(words) if words == said
    ));
}

/// `/websearch` lists every plugin that claims `web_search`, with where each
/// claim stands, and choosing switches: a plugin is turned on and the other
/// claimants off.
#[test]
fn websearch_lists_the_claimants_and_switches_between_them() {
    use agent::capability_rows::{
        apply_web_search_choice, web_search_member_named, web_search_members,
    };
    let fx = Fx::new();
    let alpha = fx.plugin("alpha-search", &alias_of("search_fixture"));
    let beta = fx.plugin("beta-search", &alias_of("search_fixture"));
    let registry = agent::Registry::new();
    let plugins = Arc::clone(&fx.plugins);
    registry.register(move |_| plugins.clone() as Arc<dyn Capability>);
    let folders = [fx.workspace.path().to_path_buf()];

    let mut cfg = config();
    let (members, on) = web_search_members(&cfg, &registry, &folders);
    assert!(on);
    let names: Vec<&str> = members.iter().map(|member| member.name.as_str()).collect();
    assert_eq!(names, ["alpha-search", "beta-search"]);
    let chosen: Vec<bool> = members.iter().map(|member| member.chosen).collect();
    assert_eq!(chosen, [true, false], "the owner is the one chosen");
    assert_eq!(members[0].aside(), "plugin");
    assert_eq!(members[1].aside(), "plugin · shadowed by alpha-search");

    let beta_id = web_search_member_named(&members, "Beta-Search")
        .unwrap()
        .id
        .clone();
    assert!(apply_web_search_choice(
        &mut cfg, &registry, &folders, &beta_id
    ));
    assert!(cfg.plugins_off().contains(&alpha.display().to_string()));
    assert!(!cfg.plugins_off().contains(&beta.display().to_string()));
    let (members, _) = web_search_members(&cfg, &registry, &folders);
    assert!(members[1].chosen, "beta owns it now");
    assert_eq!(members[0].aside(), "plugin · off");

    // Not a plugin member: no choice, nothing changes.
    assert!(!apply_web_search_choice(
        &mut cfg,
        &registry,
        &folders,
        "web-search-ddg"
    ));
    let (members, on) = web_search_members(&cfg, &registry, &folders);
    assert!(on && members[1].chosen, "beta still owns it");
    assert!(cfg.plugins_off().contains(&alpha.display().to_string()));
    assert!(!apply_web_search_choice(
        &mut cfg,
        &registry,
        &folders,
        "plugin:no-such-plugin"
    ));
}

/// A project plugin that claims `web_search` asks before it loads: it is
/// listed as such and cannot be chosen until it is trusted.
#[test]
fn an_untrusted_project_claimant_is_listed_and_cannot_be_chosen() {
    use agent::capability_rows::{apply_web_search_choice, web_search_members};
    let fx = Fx::new();
    let dir = fx.plugin_dir(true, "proj-search");
    std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        json!({"$schema": SCHEMA, "name": "proj-search"}).to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("mcp.json"),
        json!({"$schema": MCP_SCHEMA, "mcpServers": {"local": {"type": "stdio", "command": "server"}}})
            .to_string(),
    )
    .unwrap();
    std::fs::write(
        dir.join("dev.lulu/hooks.json"),
        json!({"protocol": 1, "tools": alias_of("search")}).to_string(),
    )
    .unwrap();
    let registry = agent::Registry::new();
    let plugins = Arc::clone(&fx.plugins);
    registry.register(move |_| plugins.clone() as Arc<dyn Capability>);
    let folders = [fx.workspace.path().to_path_buf()];
    let mut cfg = config();
    let (members, _) = web_search_members(&cfg, &registry, &folders);
    assert_eq!(members.len(), 1);
    assert_eq!(members[0].aside(), "plugin · asks before it loads");
    assert!(
        members.iter().all(|member| !member.chosen),
        "nothing serves it"
    );
    assert!(!apply_web_search_choice(
        &mut cfg,
        &registry,
        &folders,
        &members[0].id
    ));
}
