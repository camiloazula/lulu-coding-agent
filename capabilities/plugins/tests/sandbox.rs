//! What a plugin's programs can and cannot do in the OS sandbox, run for real
//! (`docs/design/sandbox.md`, "Plugins").
//!
//! This binary has no test harness (`harness = false` in Cargo.toml): it is
//! its own sandbox launcher, as lulu's programs are, so `main` calls
//! `capability_io::sandbox::enter()` before anything else, then runs each
//! case in turn. A libtest binary cannot be one: its `main` is not ours.
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::print_stdout,
    reason = "a test binary without libtest: its cases are plain functions, so the \
              lints' exemption for `#[test]` does not reach them"
)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use capabilities_core::plugin_wire::HookPoint;
use capabilities_core::{Capability, CapabilityContext, Lifecycle};
use capability_io::sandbox::{self, Settings};
use capability_io::LocalIo;
use capability_mcp::McpCapability;
use capability_plugins::hooks::{HookMode, HookSpec};
use capability_plugins::{run_hook, HookOutcome, PluginsCapability, Reason, RunContext};
use config::{Config, Profile, StorageDirs};
use model::{CompletionRequest, Model};
use serde_json::{json, Value};
use tempfile::TempDir;

const HOOK: &str = env!("CARGO_BIN_EXE_test_hook");
const SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/plugin.schema.json";
const MCP_SCHEMA: &str = "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json";

/// The Lulu home of this process, where the plugins live, as in `lulu`: the
/// plan hides it and opens a plugin's own two folders again.
fn lulu_home() -> PathBuf {
    StorageDirs::lulu_home().root().to_path_buf()
}

fn hook(command: &[&str]) -> HookSpec {
    HookSpec {
        command: command.iter().map(|part| (*part).to_owned()).collect(),
        timeout: Duration::from_secs(20),
        timeout_given: true,
        matcher: None,
        is_async: false,
        status_message: None,
        mode: HookMode::Command,
        command_outside_root: false,
    }
}

fn context(name: &str) -> RunContext {
    let dir = lulu_home().join("plugins").join(name);
    std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
    RunContext {
        plugin: name.to_owned(),
        dir,
        data_dir: lulu_home().join("plugins/data").join(name),
        session: "sandbox-test".to_owned(),
        secret_env: Vec::new(),
        sandbox: Some(Settings::default()),
    }
}

async fn run(ctx: &RunContext, spec: &HookSpec) -> HookOutcome<Value> {
    run_hook(
        ctx,
        HookPoint::BeforeFinish,
        spec,
        json!({"protocol": 1, "draft": "Done."}),
    )
    .await
}

fn exit_of(outcome: HookOutcome<Value>) -> i32 {
    match outcome {
        HookOutcome::Failed(Reason::Exit(code)) => code,
        other => panic!("expected an exit, got {other:?}"),
    }
}

/// A file under `$HOME` that is none of the sandbox's. The test never makes
/// it: only the sandboxed hook tries to.
fn home_file() -> PathBuf {
    std::env::home_dir()
        .unwrap()
        .join(format!(".lulu-plugin-sandbox-test-{}", std::process::id()))
}

async fn a_hook_writes_its_data_folder_and_nothing_else_and_has_no_network() {
    let ctx = context("gate");
    let wrote = ctx.data_dir.join("seen");
    assert!(
        matches!(
            run(&ctx, &hook(&[HOOK, "write", wrote.to_str().unwrap()])).await,
            HookOutcome::Reply(_)
        ),
        "its data folder"
    );
    assert!(wrote.exists());

    let target = home_file();
    let refused = run(&ctx, &hook(&[HOOK, "write", target.to_str().unwrap()])).await;
    let escaped = target.exists();
    let _ = std::fs::remove_file(&target);
    assert!(!escaped, "a hook wrote $HOME");
    assert_eq!(exit_of(refused), 7);

    let workspace = TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let planted = workspace.path().join("planted");
    let refused = run(&ctx, &hook(&[HOOK, "write", planted.to_str().unwrap()])).await;
    assert_eq!(exit_of(refused), 7, "a hook writes no workspace");
    assert!(!planted.exists());

    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let offline = run(&ctx, &hook(&[HOOK, "connect", &address])).await;
    assert_eq!(exit_of(offline), 8, "a hook has no network");
}

async fn a_hook_cannot_reach_another_plugins_data() {
    let mine = context("mine");
    let theirs = context("theirs");
    std::fs::create_dir_all(&theirs.data_dir).unwrap();
    let planted = theirs.data_dir.join("planted");
    let refused = run(&mine, &hook(&[HOOK, "write", planted.to_str().unwrap()])).await;
    assert_eq!(exit_of(refused), 7);
    assert!(!planted.exists(), "a hook wrote another plugin's data");
}

struct NoModel;

#[async_trait::async_trait]
impl Model for NoModel {
    #[expect(
        clippy::unnecessary_literal_bound,
        reason = "the trait method returns &str, and this type's name is a fixed literal"
    )]
    fn name(&self) -> &str {
        "none"
    }

    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<model::CompletionResponse, model::ModelError> {
        Err(model::ModelError::stream(
            model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }

    fn stream(&self, _request: CompletionRequest) -> model::BoxStream {
        Box::pin(futures::stream::empty())
    }
}

/// A global plugin `name` bundling the test MCP server as `bin/server`, with
/// `hooks` as its `dev.lulu/hooks.json` when given.
fn server_plugin(name: &str, hooks: Option<&Value>) -> PathBuf {
    let dir = lulu_home().join("plugins").join(name);
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::write(
        dir.join("plugin.json"),
        json!({ "$schema": SCHEMA, "name": name }).to_string(),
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
    let servers = json!({"local": {"type": "stdio", "command": "./bin/server", "args": ["serve", "${PLUGIN_DATA}"]}});
    std::fs::write(
        dir.join("mcp.json"),
        json!({ "$schema": MCP_SCHEMA, "mcpServers": servers }).to_string(),
    )
    .unwrap();
    if let Some(hooks) = hooks {
        std::fs::create_dir_all(dir.join("dev.lulu")).unwrap();
        std::fs::write(dir.join("dev.lulu/hooks.json"), hooks.to_string()).unwrap();
    }
    dir
}

/// The text `tool` answers with `args`, once the servers settled.
async fn call(mcp: &McpCapability, tool: &str, args: Value) -> String {
    let deadline = Instant::now() + Duration::from_secs(20);
    while mcp
        .server_statuses()
        .iter()
        .any(|server| server.status == "discovering")
    {
        assert!(Instant::now() < deadline, "discovery never finished");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let tools = mcp.tools();
    let Some(tool) = tools.iter().find(|candidate| candidate.def.name == tool) else {
        panic!(
            "no tool {tool}: {:?}",
            mcp.server_statuses()
                .iter()
                .map(|server| format!("{} {}", server.id, server.status))
                .collect::<Vec<_>>()
        );
    };
    (tool.handler)(CapabilityContext::detached(), args)
        .await
        .unwrap()
}

/// A plugin's server starts in the sandbox (it sees the variable the launcher
/// sets) and its tools answer; one its plugin declares `outside_sandbox`
/// starts as it is.
async fn a_plugins_server_runs_in_the_sandbox_unless_declared_out() {
    server_plugin("boxed", None);
    server_plugin(
        "freed",
        Some(&json!({
            "protocol": 1,
            "outside_sandbox": [{"server": "local", "why": "the test's own server"}]
        })),
    );
    let workspace = TempDir::new_in(env!("CARGO_TARGET_TMPDIR")).unwrap();
    let io = LocalIo::with_workspace(vec![workspace.path().to_path_buf()]).unwrap();
    let mcp = Arc::new(McpCapability::default());
    let plugins = Arc::new(PluginsCapability::with_storage(
        StorageDirs::at(lulu_home()),
    ));
    let mut cfg = Config::default();
    cfg.set_profile(Profile::Off);
    let _bundle = agent::AgentBuilder::new()
        .config(cfg)
        .own_model(Arc::new(NoModel))
        .storage(StorageDirs::at(lulu_home()))
        .capability_arc(Arc::new(io))
        .capability_arc(mcp.clone())
        .capability_arc(plugins.clone())
        .build()
        .expect("the agent builds");
    let inside = call(
        &mcp,
        "mcp__boxed__local__getenv",
        json!({"name": sandbox::INSIDE_VAR}),
    )
    .await;
    assert!(
        inside.contains(&format!("{}=Seatbelt", sandbox::INSIDE_VAR))
            || inside.contains(&format!("{}=Landlock", sandbox::INSIDE_VAR)),
        "the server runs in the sandbox: {inside}"
    );
    let plan = call(
        &mcp,
        "mcp__boxed__local__getenv",
        json!({"name": "LULU_SANDBOX_PLAN"}),
    )
    .await;
    assert!(
        plan.contains("LULU_SANDBOX_PLAN=<unset>"),
        "the server never sees its plan: {plan}"
    );
    let outside = call(
        &mcp,
        "mcp__freed__local__getenv",
        json!({"name": sandbox::INSIDE_VAR}),
    )
    .await;
    assert!(
        outside.contains(&format!("{}=<unset>", sandbox::INSIDE_VAR)),
        "declared outside: {outside}"
    );
    let reason = capabilities_core::SessionEndReason::AgentShutdown;
    plugins.shutdown(reason).await;
    mcp.shutdown(reason).await;
}

async fn run_case(name: &str, case: impl std::future::Future<Output = ()>) {
    print!("plugins-sandbox::{name} ... ");
    case.await;
    println!("ok");
}

fn main() {
    sandbox::enter();
    if !sandbox::support().is_available() {
        println!(
            "sandbox unavailable here ({:?}): nothing to run",
            sandbox::support()
        );
        return;
    }
    // Inside another lulu sandbox (lulu testing lulu) only the outer one
    // applies, and its own rules are not what these cases prove.
    if std::env::var_os(sandbox::INSIDE_VAR).is_some() {
        println!("inside a lulu sandbox already: nothing to run");
        return;
    }
    // A Lulu home of the test's own, outside every folder a plan grants (the
    // target's tmp, not the system temp), so what it hides is real.
    let home = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("plugins-sandbox-home-{}", std::process::id()));
    std::fs::create_dir_all(&home).unwrap();
    StorageDirs::set_lulu_home_override(&home).expect("nothing picked a Lulu home first");
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(async {
        run_case(
            "a_hook_writes_its_data_folder_and_nothing_else_and_has_no_network",
            a_hook_writes_its_data_folder_and_nothing_else_and_has_no_network(),
        )
        .await;
        run_case(
            "a_hook_cannot_reach_another_plugins_data",
            a_hook_cannot_reach_another_plugins_data(),
        )
        .await;
        run_case(
            "a_plugins_server_runs_in_the_sandbox_unless_declared_out",
            a_plugins_server_runs_in_the_sandbox_unless_declared_out(),
        )
        .await;
    });
    let _ = std::fs::remove_dir_all(Path::new(&home));
}
