//! `AgentBundle::revert_change`: a revert is a write of the session's, so
//! the permission gate decides it exactly as it decides a `write` call.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use capabilities_core::{
    Capability, CapabilityContext, ChangedFile, FileSides, Registry, RevertPlan, ToolGate,
    WorkingSet, WorkingSetError,
};
use config::Config;
use model::{ApprovalDecision, ApprovalProvider};

use super::{build_agent, AgentBundle, BuildAgentOptions, RevertError};

/// A record with one changed file, `a.txt`, that logs the reverts it does.
#[derive(Default)]
struct FakeSet {
    reverted: Mutex<Vec<String>>,
}

#[async_trait]
impl WorkingSet for FakeSet {
    async fn changes(&self, _ctx: &CapabilityContext) -> Vec<ChangedFile> {
        Vec::new()
    }
    async fn sides(
        &self,
        _ctx: &CapabilityContext,
        path: &str,
    ) -> Result<FileSides, WorkingSetError> {
        Err(WorkingSetError::NotTracked(path.into()))
    }
    async fn revert_plan(
        &self,
        _ctx: &CapabilityContext,
        path: &str,
    ) -> Result<RevertPlan, WorkingSetError> {
        if path == "a.txt" {
            Ok(RevertPlan {
                path: path.into(),
                content: "base\n".into(),
            })
        } else {
            Err(WorkingSetError::NotTracked(path.into()))
        }
    }
    async fn revert(&self, _ctx: &CapabilityContext, path: &str) -> Result<(), WorkingSetError> {
        self.reverted.lock().unwrap().push(path.into());
        Ok(())
    }
}

/// The `(tool, arguments)` of each call the gate was asked about.
type GateLog = Arc<Mutex<Vec<(String, serde_json::Value)>>>;

/// Holds the record, and gates `write` by asking the context's approval
/// channel, the way the permission capability does.
struct Io {
    set: Arc<FakeSet>,
    gated: GateLog,
}

#[async_trait]
impl Capability for Io {
    fn name(&self) -> &'static str {
        "fake-io"
    }
    fn working_set(&self) -> Option<Arc<dyn WorkingSet>> {
        Some(self.set.clone())
    }
    async fn before_tool_interactive(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        read_only: bool,
        args: &mut serde_json::Value,
    ) -> ToolGate {
        if read_only {
            return ToolGate::Proceed;
        }
        self.gated.lock().unwrap().push((name.into(), args.clone()));
        match ctx.approval.approve(name, args, &ctx.tool_call_id).await {
            ApprovalDecision::Allow | ApprovalDecision::AllowForSession => ToolGate::Allow,
            ApprovalDecision::Deny(reason) => ToolGate::Deny(reason),
            ApprovalDecision::Defer => ToolGate::Defer,
        }
    }
}

struct Answer(ApprovalDecision);

#[async_trait]
impl ApprovalProvider for Answer {
    async fn approve(
        &self,
        _tool: &str,
        _args: &serde_json::Value,
        _call: &str,
    ) -> ApprovalDecision {
        self.0.clone()
    }
}

fn bundle() -> (AgentBundle, Arc<FakeSet>, GateLog) {
    let set = Arc::new(FakeSet::default());
    let gated = Arc::new(Mutex::new(Vec::new()));
    let registry = Arc::new(Registry::new());
    let (cap_set, cap_gated) = (set.clone(), gated.clone());
    capabilities_core::register_capability(&registry, move |_| {
        Arc::new(Io {
            set: cap_set.clone(),
            gated: cap_gated.clone(),
        }) as Arc<dyn Capability>
    });
    let bundle = build_agent(BuildAgentOptions {
        model: None,
        config: Some(Config::default()),
        registry: Some(registry),
        existing_capabilities: None,
        ..BuildAgentOptions::default()
    })
    .expect("valid bundle");
    (bundle, set, gated)
}

#[tokio::test]
async fn a_revert_the_gate_allows_is_a_write_of_the_session() {
    let (bundle, set, gated) = bundle();
    bundle
        .revert_change("s", "a.txt", Arc::new(Answer(ApprovalDecision::Allow)))
        .await
        .unwrap();
    assert_eq!(*set.reverted.lock().unwrap(), ["a.txt"]);
    assert_eq!(
        *gated.lock().unwrap(),
        [(
            "write".to_string(),
            serde_json::json!({"path": "a.txt", "content": "base\n"})
        )],
        "the gate judged a `write` of the file with the content it gets back"
    );
}

#[tokio::test]
async fn a_revert_the_gate_refuses_or_defers_writes_nothing() {
    let (bundle, set, _) = bundle();
    let denied = bundle
        .revert_change(
            "s",
            "a.txt",
            Arc::new(Answer(ApprovalDecision::Deny("no".into()))),
        )
        .await;
    assert_eq!(denied, Err(RevertError::Denied("no".into())));
    let deferred = bundle
        .revert_change("s", "a.txt", Arc::new(Answer(ApprovalDecision::Defer)))
        .await;
    assert_eq!(deferred, Err(RevertError::Deferred));
    // The default channel of a context defers, so nothing runs unasked.
    let unasked = bundle
        .revert_change("s", "a.txt", Arc::new(capabilities_core::DeferredApproval))
        .await;
    assert_eq!(unasked, Err(RevertError::Deferred));
    assert!(set.reverted.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_revert_with_nothing_to_revert_is_not_asked_about() {
    let (bundle, set, gated) = bundle();
    let missing = bundle
        .revert_change("s", "other.txt", Arc::new(Answer(ApprovalDecision::Allow)))
        .await;
    assert_eq!(
        missing,
        Err(RevertError::Failed(WorkingSetError::NotTracked(
            "other.txt".into()
        )))
    );
    assert!(gated.lock().unwrap().is_empty() && set.reverted.lock().unwrap().is_empty());

    let bare = build_agent(BuildAgentOptions {
        model: None,
        config: Some(Config::default()),
        registry: Some(Arc::new(Registry::new())),
        existing_capabilities: None,
        ..BuildAgentOptions::default()
    })
    .expect("valid bundle");
    assert_eq!(
        bare.revert_change("s", "a.txt", Arc::new(Answer(ApprovalDecision::Allow)))
            .await,
        Err(RevertError::NoWorkingSet)
    );
}
