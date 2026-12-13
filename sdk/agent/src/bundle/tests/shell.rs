//! `AgentBundle::run_shell` against the real io and permission capabilities:
//! a frontend's command is gated as a `bash` call, and nothing runs unless the
//! gate allows it.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use capabilities_core::{Capability, DeferredApproval, Provided, Registry, Shell};
use capability_io::LocalIo;
use config::Config;
use model::{ApprovalDecision, ApprovalProvider, RiskFinding};
use serde_json::{json, Value};

use super::{build_agent, AgentBundle, BuildAgentError, BuildAgentOptions, ShellError};

/// An approval channel with a fixed answer that remembers what it was asked.
struct Answer {
    decision: ApprovalDecision,
    asked: Mutex<Vec<(String, Value)>>,
    /// The call id each question carried.
    calls: Mutex<Vec<String>>,
}

impl Answer {
    fn new(decision: ApprovalDecision) -> Arc<Self> {
        Arc::new(Self {
            decision,
            asked: Mutex::new(Vec::new()),
            calls: Mutex::new(Vec::new()),
        })
    }

    fn asked(&self) -> Vec<(String, Value)> {
        self.asked.lock().unwrap().clone()
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl ApprovalProvider for Answer {
    async fn approve(
        &self,
        tool: &str,
        args: &Value,
        call: &str,
        _risks: &[RiskFinding],
    ) -> ApprovalDecision {
        self.asked.lock().unwrap().push((tool.into(), args.clone()));
        self.calls.lock().unwrap().push(call.into());
        self.decision.clone()
    }
}

/// The id a frontend gives its step for the run.
const CALL: &str = "shell-3";

/// A config in the `manual` mode: the one that asks before a command that
/// changes the machine (a fresh config is in `auto`).
fn manual_config() -> Config {
    let mut cfg = Config::default();
    capability_permission::PermissionConfigExt::set_permission_mode(&mut cfg, "manual");
    cfg
}

struct Session {
    dir: tempfile::TempDir,
    bundle: AgentBundle,
}

impl Session {
    /// A bundle of the real io capability and, unless `gated` is false, the
    /// real permission capability.
    fn new(gated: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
            .unwrap()
            .without_sandbox();
        let registry = Arc::new(Registry::new());
        capabilities_core::register_capability(&registry, move |_| {
            Arc::new(io.clone()) as Arc<dyn Capability>
        });
        if gated {
            capabilities_core::register_capability(&registry, |_| {
                capability_permission::register()
            });
        }
        let bundle = build_agent(BuildAgentOptions {
            model: None,
            config: Some(manual_config()),
            registry: Some(registry),
            existing_capabilities: None,
            ..BuildAgentOptions::default()
        })
        .expect("valid bundle");
        Self { dir, bundle }
    }

    fn bypass(&self) {
        self.bundle
            .set_session_setting("s", capability_permission::MODE_SETTING, "bypass")
            .unwrap();
    }

    fn marker(&self) -> std::path::PathBuf {
        self.dir.path().join("ran")
    }

    async fn run(
        &self,
        command: &str,
        approval: Arc<dyn ApprovalProvider>,
    ) -> Result<String, ShellError> {
        self.bundle
            .run_shell("s", command, 30, CALL, approval)
            .await
    }
}

#[tokio::test]
async fn bypass_runs_the_command_without_asking_and_answers_as_the_tool_does() {
    let session = Session::new(true);
    session.bypass();
    let channel = Answer::new(ApprovalDecision::Deny("never asked".into()));
    let answer = session.run("printf hi", channel.clone()).await.unwrap();
    let value: Value = serde_json::from_str(&answer).unwrap();
    assert_eq!(value["code"], "ok");
    assert_eq!(value["data"]["output"], "hi");
    assert!(channel.asked().is_empty());
}

#[tokio::test]
async fn the_manual_mode_asks_as_for_a_bash_call_and_runs_when_allowed() {
    let session = Session::new(true);
    let channel = Answer::new(ApprovalDecision::Allow);
    let answer = session.run("touch ran", channel.clone()).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&answer).unwrap()["code"],
        "ok"
    );
    assert!(session.marker().exists());
    assert_eq!(
        channel.asked(),
        [(
            "bash".to_string(),
            json!({"command": "touch ran", "timeout": 30})
        )]
    );
}

#[tokio::test]
async fn a_command_the_user_denies_does_not_run() {
    let session = Session::new(true);
    let result = session
        .run(
            "touch ran",
            Answer::new(ApprovalDecision::Deny("no".into())),
        )
        .await;
    assert_eq!(result, Err(ShellError::Denied("no".into())));
    assert!(!session.marker().exists(), "a denied command must not run");
}

#[tokio::test]
async fn a_channel_that_defers_does_not_run_the_command() {
    let session = Session::new(true);
    let result = session.run("touch ran", Arc::new(DeferredApproval)).await;
    assert_eq!(result, Err(ShellError::Deferred));
    assert!(!session.marker().exists());
}

#[tokio::test]
async fn allowing_for_the_session_covers_the_models_bash_calls_too() {
    // The run is a `bash` call: a rule the user keeps for it is the model's
    // rule (here for the call `touch ran`) as well, by design.
    let session = Session::new(true);
    session
        .run("touch ran", Answer::new(ApprovalDecision::AllowForSession))
        .await
        .unwrap();
    std::fs::remove_file(session.marker()).unwrap();
    let channel = Answer::new(ApprovalDecision::Deny("not asked".into()));
    session.run("touch ran", channel.clone()).await.unwrap();
    assert!(channel.asked().is_empty());
    assert!(session.marker().exists());
}

/// The guard judges a frontend's run as it judges the model's call: `auto`
/// runs a safe line without asking, with no model to screen it.
#[tokio::test]
async fn auto_runs_a_safe_line_without_asking() {
    let session = Session::new(true);
    session
        .bundle
        .set_session_setting("s", capability_permission::MODE_SETTING, "auto")
        .unwrap();
    let channel = Answer::new(ApprovalDecision::Deny("never asked".into()));
    session.run("touch ran", channel.clone()).await.unwrap();
    assert!(session.marker().exists());
    assert!(channel.asked().is_empty());
}

/// `bypass` never asks, but a line that deletes beyond the workspace is
/// denied with its reason and the guard's way out, and none of it runs.
#[tokio::test]
async fn bypass_denies_a_run_that_deletes_beyond_the_workspace() {
    let session = Session::new(true);
    session.bypass();
    let channel = Answer::new(ApprovalDecision::Allow);
    let result = session
        .run(
            "touch ran && rm -rf /lulu-no-such-folder/x",
            channel.clone(),
        )
        .await;
    let Err(ShellError::Denied(reason)) = result else {
        panic!("denied, got {result:?}");
    };
    assert!(
        reason.contains("(/lulu-no-such-folder/x); instead, "),
        "{reason}"
    );
    assert!(!session.marker().exists(), "nothing ran");
    assert!(channel.asked().is_empty(), "bypass never asks");
}

#[tokio::test]
async fn without_a_permission_capability_nothing_authorizes_the_run() {
    let session = Session::new(false);
    let result = session
        .run("touch ran", Answer::new(ApprovalDecision::Allow))
        .await;
    assert!(matches!(result, Err(ShellError::Denied(_))), "{result:?}");
    assert!(!session.marker().exists());
}

#[tokio::test]
async fn a_bundle_with_no_shell_says_so() {
    let bare = build_agent(BuildAgentOptions {
        model: None,
        config: Some(Config::default()),
        registry: Some(Arc::new(Registry::new())),
        existing_capabilities: None,
        ..BuildAgentOptions::default()
    })
    .expect("valid bundle");
    assert_eq!(
        bare.run_shell("s", "true", 30, CALL, Answer::new(ApprovalDecision::Allow))
            .await,
        Err(ShellError::NoShell)
    );
}

/// A second shell is refused at assembly, as a second working-set provider is.
#[test]
fn two_shell_providers_are_refused() {
    struct Shells(&'static str, Arc<dyn Shell>);
    impl Capability for Shells {
        fn name(&self) -> &'static str {
            self.0
        }
        fn provide(&self, out: &mut Provided) {
            out.provide::<dyn Shell>(self.1.clone());
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
        .unwrap()
        .without_sandbox();
    let shell = Provided::of(&io).take::<dyn Shell>().unwrap();
    let registry = Arc::new(Registry::new());
    for name in ["shell-a", "shell-b"] {
        let shell = shell.clone();
        capabilities_core::register_capability(&registry, move |_| {
            Arc::new(Shells(name, shell.clone())) as Arc<dyn Capability>
        });
    }
    let error = build_agent(BuildAgentOptions {
        model: None,
        config: Some(Config::default()),
        registry: Some(registry),
        existing_capabilities: None,
        ..BuildAgentOptions::default()
    })
    .err()
    .expect("two providers must fail assembly");
    assert!(matches!(
        error,
        BuildAgentError::SingletonResourceCollision {
            resource: "shell",
            ..
        }
    ));
}

/// The question carries the id of the frontend's step, so a frontend's card
/// names the step and a denial settles it.
#[tokio::test]
async fn the_question_carries_the_frontends_call_id() {
    let session = Session::new(true);
    let channel = Answer::new(ApprovalDecision::Deny("no".into()));
    let _ = session.run("touch ran", channel.clone()).await;
    assert_eq!(channel.calls(), [CALL.to_string()]);
}
