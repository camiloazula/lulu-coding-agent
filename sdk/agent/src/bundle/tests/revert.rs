//! `AgentBundle::revert_change` against the real io and permission
//! capabilities: a revert is a write of the session's, so the permission gate
//! decides it as it decides a tool call, and the record keeps it.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use capabilities_core::{
    Capability, CapabilityContext, DeferredApproval, Provided, Registry, WorkingSet,
    WorkingSetError,
};
use capability_io::LocalIo;
use config::Config;
use model::{ApprovalDecision, ApprovalProvider, RiskFinding};
use serde_json::{json, Value};

use super::{build_agent, AgentBundle, BuildAgentError, BuildAgentOptions, RevertError};

/// An approval channel with a fixed answer that remembers what it was asked.
struct Answer {
    decision: ApprovalDecision,
    asked: Mutex<Vec<(String, Value)>>,
}

impl Answer {
    fn new(decision: ApprovalDecision) -> Arc<Self> {
        Arc::new(Self {
            decision,
            asked: Mutex::new(Vec::new()),
        })
    }

    fn asked(&self) -> Vec<(String, Value)> {
        self.asked.lock().unwrap().clone()
    }
}

#[async_trait]
impl ApprovalProvider for Answer {
    async fn approve(
        &self,
        tool: &str,
        args: &Value,
        _call: &str,
        _risks: &[RiskFinding],
    ) -> ApprovalDecision {
        self.asked.lock().unwrap().push((tool.into(), args.clone()));
        self.decision.clone()
    }
}

struct Session {
    dir: tempfile::TempDir,
    io: LocalIo,
    bundle: AgentBundle,
}

/// A config in the `manual` mode, which asks before a write (a fresh config
/// is in `auto`).
fn manual_config() -> Config {
    let mut cfg = Config::default();
    capability_permission::PermissionConfigExt::set_permission_mode(&mut cfg, "manual");
    cfg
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
        let shared = io.clone();
        capabilities_core::register_capability(&registry, move |_| {
            Arc::new(shared.clone()) as Arc<dyn Capability>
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
        Self { dir, io, bundle }
    }

    fn ctx(&self) -> CapabilityContext {
        self.bundle.session_context("s")
    }

    fn put(&self, name: &str, text: &str) {
        std::fs::write(self.dir.path().join(name), text).unwrap();
    }

    fn text(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.dir.path().join(name)).ok()
    }

    /// A tool call of the session, as the run loop would make it.
    async fn tool(&self, name: &str, args: Value) {
        let tools = self.io.tools();
        let tool = tools.iter().find(|tool| tool.def.name == name).unwrap();
        (tool.handler)(self.ctx(), args).await.unwrap();
    }

    async fn revert(
        &self,
        path: &str,
        approval: Arc<dyn ApprovalProvider>,
    ) -> Result<(), RevertError> {
        self.bundle
            .revert_change("s", path, "revert-1", approval)
            .await
    }

    /// `(path, writes)` of the session's changes.
    async fn changes(&self) -> Vec<(String, u32)> {
        self.bundle
            .working_set_changes("s")
            .await
            .into_iter()
            .map(|file| (file.path, file.writes))
            .collect()
    }
}

#[tokio::test]
async fn a_revert_the_gate_allows_restores_the_base_and_is_recorded() {
    let session = Session::new(true);
    session.put("a.txt", "base\n");
    session
        .tool(
            "edit",
            json!({"path": "a.txt", "old_str": "base", "new_str": "edited"}),
        )
        .await;
    assert_eq!(session.changes().await, [("a.txt".to_string(), 1)]);

    let channel = Answer::new(ApprovalDecision::Allow);
    session.revert("a.txt", channel.clone()).await.unwrap();
    assert_eq!(session.text("a.txt").as_deref(), Some("base\n"));
    assert!(session.changes().await.is_empty());
    assert_eq!(
        channel.asked(),
        [(
            "revert".to_string(),
            json!({"path": "a.txt", "action": "restore", "content": "base\n"})
        )],
        "the gate was asked about the revert, with what the file gets back"
    );

    // The revert counted as a write of the session's.
    session
        .tool("write", json!({"path": "a.txt", "content": "again\n"}))
        .await;
    assert_eq!(session.changes().await, [("a.txt".to_string(), 3)]);
    assert_eq!(
        session
            .bundle
            .file_sides("s", "a.txt")
            .await
            .unwrap()
            .base
            .as_deref(),
        Some(b"base\n".as_slice())
    );
}

#[tokio::test]
async fn removing_a_file_the_session_created_is_asked_as_a_removal() {
    let session = Session::new(true);
    session
        .tool("write", json!({"path": "new.txt", "content": "x\n"}))
        .await;
    let channel = Answer::new(ApprovalDecision::Allow);
    session.revert("new.txt", channel.clone()).await.unwrap();
    assert_eq!(session.text("new.txt"), None);
    assert_eq!(
        channel.asked(),
        [(
            "revert".to_string(),
            json!({"path": "new.txt", "action": "remove"})
        )],
        "not a write of empty content"
    );
}

#[tokio::test]
async fn a_revert_is_never_written_unasked() {
    let session = Session::new(true);
    session.put("a.txt", "base\n");
    session
        .tool("write", json!({"path": "a.txt", "content": "edited\n"}))
        .await;

    // A channel that defers (the default of a context) and one that denies.
    assert_eq!(
        session.revert("a.txt", Arc::new(DeferredApproval)).await,
        Err(RevertError::Deferred)
    );
    assert_eq!(
        session
            .revert("a.txt", Answer::new(ApprovalDecision::Deny("no".into())))
            .await,
        Err(RevertError::Denied("no".into()))
    );
    assert_eq!(session.text("a.txt").as_deref(), Some("edited\n"));

    // Without a permission capability nothing authorizes the write.
    let ungated = Session::new(false);
    ungated.put("a.txt", "base\n");
    ungated
        .tool("write", json!({"path": "a.txt", "content": "edited\n"}))
        .await;
    let result = ungated
        .revert("a.txt", Answer::new(ApprovalDecision::Allow))
        .await;
    assert!(matches!(result, Err(RevertError::Denied(_))), "{result:?}");
    assert_eq!(ungated.text("a.txt").as_deref(), Some("edited\n"));
}

#[tokio::test]
async fn bypass_runs_a_revert_without_asking() {
    let session = Session::new(true);
    session.put("a.txt", "base\n");
    session
        .tool("write", json!({"path": "a.txt", "content": "edited\n"}))
        .await;
    session
        .bundle
        .set_session_setting("s", capability_permission::MODE_SETTING, "bypass")
        .unwrap();
    let channel = Answer::new(ApprovalDecision::Deny("never asked".into()));
    session.revert("a.txt", channel.clone()).await.unwrap();
    assert_eq!(session.text("a.txt").as_deref(), Some("base\n"));
    assert!(channel.asked().is_empty());
}

#[tokio::test]
async fn a_revert_is_asked_every_time_and_a_stale_allow_for_the_session_keeps_nothing() {
    let session = Session::new(true);
    session.put("a.txt", "base\n");
    session.put("b.txt", "base\n");
    session
        .tool("write", json!({"path": "a.txt", "content": "edited\n"}))
        .await;
    session
        .tool("write", json!({"path": "b.txt", "content": "edited\n"}))
        .await;

    // No rule covers a revert (each puts back a different file), so a frontend
    // that still answers "allow for this session" allows this one revert...
    session
        .revert("a.txt", Answer::new(ApprovalDecision::AllowForSession))
        .await
        .unwrap();
    // ...and the next is asked again.
    let channel = Answer::new(ApprovalDecision::Deny("asked".into()));
    assert_eq!(
        session.revert("b.txt", channel.clone()).await,
        Err(RevertError::Denied("asked".into()))
    );
    assert_eq!(channel.asked().len(), 1, "the second revert asks");
    assert_eq!(session.text("b.txt").as_deref(), Some("edited\n"));
    // A `write` still has to ask.
    let mut ctx = session.ctx();
    ctx.run.approval = Arc::new(DeferredApproval);
    let outcome = session
        .bundle
        .runner
        .capability_set()
        .gate(
            &ctx,
            "write",
            false,
            &mut json!({"path": "a.txt", "content": "x"}),
        )
        .await;
    assert!(
        matches!(outcome, crate::runtime::GateOutcome::Deferred(_)),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn a_revert_with_nothing_to_revert_is_not_asked_about() {
    let session = Session::new(true);
    session.put("a.txt", "same\n");
    // Written, then written back to what it was.
    for content in ["other\n", "same\n"] {
        session
            .tool("write", json!({"path": "a.txt", "content": content}))
            .await;
    }
    let channel = Answer::new(ApprovalDecision::Allow);
    assert_eq!(
        session.revert("a.txt", channel.clone()).await,
        Err(RevertError::Failed(WorkingSetError::Unchanged(
            "a.txt".into()
        )))
    );
    assert_eq!(
        session.revert("other.txt", channel.clone()).await,
        Err(RevertError::Failed(WorkingSetError::NotTracked(
            "other.txt".into()
        )))
    );
    assert!(channel.asked().is_empty());

    let bare = build_agent(BuildAgentOptions {
        model: None,
        config: Some(Config::default()),
        registry: Some(Arc::new(Registry::new())),
        existing_capabilities: None,
        ..BuildAgentOptions::default()
    })
    .expect("valid bundle");
    assert_eq!(
        bare.revert_change(
            "s",
            "a.txt",
            "revert-1",
            Answer::new(ApprovalDecision::Allow)
        )
        .await,
        Err(RevertError::Failed(WorkingSetError::NoRecord))
    );
    assert!(bare.working_set_changes("s").await.is_empty());
}

/// A second record of the session's writes is refused at assembly, as a
/// second code-intelligence or memory provider is.
#[test]
fn two_working_set_providers_are_refused() {
    struct Records(&'static str, Arc<dyn WorkingSet>);
    impl Capability for Records {
        fn name(&self) -> &'static str {
            self.0
        }
        fn provide(&self, out: &mut Provided) {
            out.provide::<dyn WorkingSet>(self.1.clone());
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let io = LocalIo::with_workspace(vec![dir.path().to_path_buf()])
        .unwrap()
        .without_sandbox();
    let set = Provided::of(&io).take::<dyn WorkingSet>().unwrap();
    let registry = Arc::new(Registry::new());
    for name in ["records-a", "records-b"] {
        let set = set.clone();
        capabilities_core::register_capability(&registry, move |_| {
            Arc::new(Records(name, set.clone())) as Arc<dyn Capability>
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
            resource: "working_set",
            ..
        }
    ));
}
