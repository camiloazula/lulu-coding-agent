//! The `redact-paths` example plugin, installed and run.
//!
//! The example is a folder in the repository, and its hook is a Rust crate
//! whose binary only this crate's tests are handed (`CARGO_BIN_EXE_*`). So the
//! tests do what a user does: copy the folder, put the built binary at the
//! path `hooks.json` names (`dev.lulu/bin/hook`), and `lulu plugin add` it
//! (the SDK's `install::prepare` and `apply`, which validate the files against
//! the vendored schemas and probe both hooks). Then a scripted model plays a turn through
//! the real run loop, the real tools and the real dispatcher.
//!
//! Nothing here reads or writes the developer's own folders: the home and the
//! workspace are temporary folders.
#![cfg(unix)]
#![expect(
    clippy::unwrap_used,
    clippy::expect_used,
    reason = "tests: a failed step should fail the test loudly"
)]

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use agent::capabilities_core::{Capability, CapabilityContext, CapabilityResources};
use agent::model::{CompletionRequest, Model, Part, StopReason, StreamEvent, Usage};
use agent::{RunEnd, RunRequest, Runner, StorageDirs};
use capability_io::LocalIo;
use capability_plugins::check::HookCheck;
use capability_plugins::install::{self, Installed};
use capability_plugins::probe;
use capability_plugins::{discover, Discovered, PluginsCapability, RootSpec, Roots, Scope, Source};
use serde_json::{json, Value};
use tempfile::TempDir;

const HOOK: &str = env!("CARGO_BIN_EXE_redact-paths-hook");
const REGISTRY: &str = "unused: nothing here reads a registry";

/// The example plugin's folder: two levels up from this crate.
fn example_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}

struct Fx {
    tmp: TempDir,
    home: PathBuf,
    workspace: PathBuf,
    roots: Roots,
}

impl Fx {
    fn new() -> Self {
        let tmp = TempDir::new().unwrap();
        let home = tmp.path().join("home");
        let workspace = tmp.path().join("work");
        for dir in [&home, &workspace] {
            std::fs::create_dir_all(dir).unwrap();
        }
        let roots = Roots {
            roots: vec![
                RootSpec {
                    base: home.clone(),
                    relative: "plugins",
                    scope: Scope::Global,
                },
                RootSpec {
                    base: workspace.clone(),
                    relative: ".lulu/plugins",
                    scope: Scope::Project,
                },
            ],
            data_root: home.join("plugins").join("data"),
            checks_root: home.join("plugin-checks"),
            installs_root: home.join("plugin-installs"),
            trust_root: home.join("plugin-trust"),
        };
        Self {
            tmp,
            home,
            workspace,
            roots,
        }
    }

    /// The example with its binary in place, as a user has it after building.
    fn source(&self) -> PathBuf {
        let source = self.tmp.path().join("source").join("redact-paths");
        copy_tree(&example_dir(), &source);
        std::fs::create_dir_all(source.join("dev.lulu/bin")).unwrap();
        std::fs::copy(HOOK, source.join("dev.lulu/bin/hook")).unwrap();
        source
    }

    async fn add(&self) -> install::AddReport {
        let prepared = install::prepare(install::PrepareRequest {
            source: &Source::Path(self.source()),
            registry: REGISTRY,
            roots: &self.roots,
            scope: Scope::Global,
            force: false,
            sandbox: None,
            pins: &std::collections::HashMap::new(),
        })
        .await
        .unwrap();
        let consent = prepared.plan().agreed_by_answer();
        prepared.apply(consent, &[]).await.unwrap()
    }

    fn capability(&self) -> Arc<PluginsCapability> {
        let capability =
            PluginsCapability::with_storage(StorageDirs::at(&self.home)).without_sandbox();
        capability.bind_resources(
            &CapabilityResources::new(None).with_workspace_dirs(vec![self.workspace.clone()]),
        );
        capability.configure(&agent::Config::default());
        Arc::new(capability)
    }

    fn context(&self) -> CapabilityContext {
        let mut ctx = CapabilityContext::detached();
        ctx.session.id = Arc::from("example");
        ctx.session.workspace_dirs = Arc::from([self.workspace.clone()]);
        // The permission mode that lets every tool through to the gates: the
        // plugin is what is tested.
        ctx.session.state.set_live_setting(
            capability_permission::MODE_SETTING,
            capability_permission::Mode::Bypass.as_str(),
        );
        ctx
    }

    fn runner(
        &self,
        model: ScriptedModel,
        plugins: &Arc<PluginsCapability>,
    ) -> Arc<Runner<CapabilityContext, String>> {
        let io = LocalIo::with_workspace(vec![self.workspace.clone()])
            .expect("a workspace root")
            .without_sandbox();
        let mut builder = Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_iterations(20);
        for tool in io.tools() {
            builder = builder.tool(tool);
        }
        // The real tools, the permission gate, then the plugins last: the
        // order lulu registers them in.
        let capabilities: Vec<Arc<dyn Capability>> = vec![
            Arc::new(io),
            Arc::new(capability_permission::PermissionCapability::default()),
            plugins.clone(),
        ];
        Arc::new(
            builder
                .capabilities(capabilities)
                .build()
                .expect("the agent has a model"),
        )
    }
}

// ---------------------------------------------------------------------------
// The scripted model.
// ---------------------------------------------------------------------------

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
        "scripted-mock"
    }

    async fn complete(
        &self,
        _request: CompletionRequest,
    ) -> Result<agent::model::CompletionResponse, agent::model::ModelError> {
        Err(agent::model::ModelError::stream(
            agent::model::StreamErrorKind::Provider,
            "unused in this test",
            false,
        ))
    }

    fn stream(&self, request: CompletionRequest) -> agent::model::BoxStream {
        self.requests.lock().unwrap().push(request);
        let frames = self.turns.lock().unwrap().pop_front().unwrap_or_else(|| {
            vec![StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::EndTurn),
            }]
        });
        Box::pin(futures::stream::iter(frames.into_iter().map(Ok)))
    }
}

fn call(id: &str, name: &str, args: &Value) -> Vec<StreamEvent> {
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

/// Every tool result the model was sent, in order of first appearance.
fn tool_results(requests: &[CompletionRequest]) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    let mut results = Vec::new();
    for part in requests
        .iter()
        .flat_map(|request| &request.messages)
        .flat_map(|message| &message.parts)
    {
        if let Part::ToolResult { call_id, content } = part {
            if seen.insert(call_id.clone()) {
                results.push(content.to_string());
            }
        }
    }
    results
}

// ---------------------------------------------------------------------------
// The tests.
// ---------------------------------------------------------------------------

#[tokio::test]
async fn the_example_installs_validates_and_passes_its_probe() {
    let fixture = Fx::new();
    let report = fixture.add().await;

    assert_eq!(report.installed, Installed::New);
    assert_eq!(report.version.as_deref(), Some("0.1.0"));
    assert!(!report.failed(), "{:?}", report.check.lines());
    // The files validate against the vendored schemas with nothing ignored.
    assert!(
        report.check.findings.is_empty(),
        "{:?}",
        report.check.findings
    );
    assert_eq!(report.skills, ["path-hygiene"]);
    assert!(report.servers.is_empty(), "{:?}", report.servers);
    assert_eq!(report.hooks.len(), 2, "{:?}", report.hooks);

    // The probe sent `plugin/describe`, then each hook's fixture input.
    assert!(report.check.probed);
    let points: Vec<&str> = report
        .check
        .hooks
        .iter()
        .map(|(point, _)| point.as_str())
        .collect();
    assert_eq!(points, ["before_tool", "after_tool"]);
    for (point, check) in &report.check.hooks {
        assert!(
            matches!(check, HookCheck::Passed { .. }),
            "{}",
            probe::hook_line(*point, check)
        );
    }

    // And the loader reads the installed folder the same way.
    let found = discover(&fixture.roots);
    assert_eq!(found.len(), 1);
    let Discovered::Loaded(plugin) = &found[0].discovered else {
        panic!("the example did not load: {:?}", found[0].discovered);
    };
    assert_eq!(plugin.name, "redact-paths");
}

#[tokio::test]
async fn the_gate_denies_rm_rf_and_the_redaction_hides_the_home() {
    let fixture = Fx::new();
    assert!(!fixture.add().await.failed());

    std::fs::create_dir(fixture.workspace.join("build")).unwrap();
    std::fs::write(fixture.workspace.join("build/out.o"), "object").unwrap();
    // The hook inherits lulu's environment, so its home is this process's.
    let home = std::env::home_dir().expect("a home folder");
    let home = home.to_str().expect("a UTF-8 home").trim_end_matches('/');
    assert!(home.len() > 1, "the test needs a home other than /: {home}");
    std::fs::write(
        fixture.workspace.join("note.txt"),
        format!("saved in {home}/projects/app and /home/someone-else/tmp\n"),
    )
    .unwrap();

    let model = ScriptedModel::new(vec![
        call("c1", "bash", &json!({"command": "rm -rf build"})),
        call("c2", "bash", &json!({"command": "ls"})),
        call("c3", "bash", &json!({"command": "cat note.txt"})),
        text("done"),
    ]);
    let requests = model.requests.clone();

    let result = fixture
        .runner(model, &fixture.capability())
        .run_request(fixture.context(), RunRequest::prompt("clean up"))
        .await
        .unwrap();

    assert_eq!(result.end, RunEnd::Output("done".into()));
    let results = tool_results(&requests.lock().unwrap());
    assert_eq!(results.len(), 3, "{results:?}");

    // The gate refused `rm -rf`, the model was shown why, and nothing ran.
    assert!(
        results[0].contains("denied") && results[0].contains("rm with -r and -f is refused"),
        "{}",
        results[0]
    );
    assert!(fixture.workspace.join("build/out.o").exists(), "rm ran");

    // A harmless command went through, and `build` is still listed.
    assert!(
        !results[1].contains("denied") && results[1].contains("build"),
        "{}",
        results[1]
    );

    // The result lost the home folder on the way to the model; another
    // user's folder is not `~` and stays as written.
    assert!(
        results[2].contains("saved in ~/projects/app and /home/someone-else/tmp"),
        "{}",
        results[2]
    );
    assert!(!results[2].contains(&format!("{home}/")), "{}", results[2]);
}

/// Whatever line it is handed, the program writes exactly one line and exits
/// 0: a JSON-RPC error for what it does not answer, never a crash.
#[test]
fn every_line_gets_exactly_one_line_back() {
    use std::io::Write as _;
    use std::process::{Command, Stdio};

    for input in [
        b"".as_slice(),
        b"not json\n",
        b"\xff\xfe\n",
        br#"{"jsonrpc":"2.0","id":1,"method":"hook/after_turn","params":{"protocol":1}}"#,
        br#"{"jsonrpc":"2.0","id":1,"method":"plugin/describe","params":{"protocol":1}}
{"jsonrpc":"2.0","id":1,"method":"plugin/describe","params":{"protocol":1}}
"#,
    ] {
        let mut child = Command::new(HOOK)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let output = child.wait_with_output().unwrap();
        let shown = String::from_utf8_lossy(input);
        assert!(output.status.success(), "{shown}");
        let stdout = String::from_utf8(output.stdout).unwrap();
        assert_eq!(stdout.matches('\n').count(), 1, "{shown}: {stdout}");
        let reply: Value = serde_json::from_str(&stdout).unwrap();
        assert_eq!(reply["jsonrpc"], "2.0", "{shown}");
        assert!(
            reply.get("error").is_some() != reply.get("result").is_some(),
            "{shown}: {stdout}"
        );
    }
}

#[tokio::test]
async fn the_gate_only_looks_at_bash() {
    let fixture = Fx::new();
    assert!(!fixture.add().await.failed());
    std::fs::write(
        fixture.workspace.join("a.txt"),
        "rm -rf build is in this file\n",
    )
    .unwrap();

    let model = ScriptedModel::new(vec![
        call("c1", "read", &json!({"path": "a.txt"})),
        text("done"),
    ]);
    let requests = model.requests.clone();
    fixture
        .runner(model, &fixture.capability())
        .run_request(fixture.context(), RunRequest::prompt("read it"))
        .await
        .unwrap();

    let results = tool_results(&requests.lock().unwrap());
    assert!(
        results[0].contains("rm -rf build is in this file"),
        "{}",
        results[0]
    );
}
