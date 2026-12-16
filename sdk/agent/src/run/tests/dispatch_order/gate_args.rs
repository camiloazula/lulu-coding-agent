//! Dispatch tests of rewritten and undecodable arguments in the gate's phases.

use super::*;
use capabilities_core::ToolGates;

/// A gate capability that logs the arguments each `before_tool` pass reads
/// and then edits them with `edit`.
struct ArgsCap {
    seen: Arc<HookMutex<Vec<serde_json::Value>>>,
    edit: fn(&mut serde_json::Value) -> ToolGate,
}

impl ArgsCap {
    fn arc(
        edit: fn(&mut serde_json::Value) -> ToolGate,
    ) -> (Arc<dyn Capability>, Arc<HookMutex<Vec<serde_json::Value>>>) {
        let seen = Arc::new(HookMutex::new(Vec::new()));
        let capability = Arc::new(Self {
            seen: seen.clone(),
            edit,
        });
        (capability, seen)
    }
}

impl Capability for ArgsCap {
    fn name(&self) -> &'static str {
        "args"
    }
    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            gates: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait::async_trait]
impl ToolGates for ArgsCap {
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        _name: &str,
        _read_only: bool,
        args: &mut serde_json::Value,
    ) -> ToolGate {
        self.seen.lock().expect("seen lock").push(args.clone());
        (self.edit)(args)
    }
}

fn set_path(args: &mut serde_json::Value, path: &str) {
    args["path"] = serde_json::json!(path);
}

async fn gate_args(set: &CapabilitySet, args: &mut serde_json::Value) -> GateOutcome {
    set.gate(&CapabilityContext::detached(), "write", true, args)
        .await
}

#[tokio::test]
async fn a_changed_argument_runs_the_whole_pure_phase_again_for_every_capability() {
    // The watcher is registered first, as an in-tree gate is before a plugin:
    // it read the arguments the model wrote, and must read the ones that run.
    let (watcher, watched) = ArgsCap::arc(|_| ToolGate::Proceed);
    let (rewriter, rewrites) = ArgsCap::arc(|args| {
        set_path(args, "moved.txt");
        ToolGate::Proceed
    });
    let set = CapabilitySet::from(vec![watcher, rewriter]);
    let mut args = serde_json::json!({"path": "a.txt"});

    let outcome = gate_args(&set, &mut args).await;

    assert!(matches!(outcome, GateOutcome::Allowed), "{outcome:?}");
    assert_eq!(args["path"], "moved.txt");
    assert_eq!(
        *watched.lock().expect("seen lock"),
        vec![
            serde_json::json!({"path": "a.txt"}),
            serde_json::json!({"path": "moved.txt"})
        ],
        "the earlier gate judged the rewrite too"
    );
    assert_eq!(rewrites.lock().expect("seen lock").len(), 2);
}

#[tokio::test]
async fn an_unchanged_argument_runs_the_pure_phase_once() {
    let (watcher, watched) = ArgsCap::arc(|_| ToolGate::Proceed);
    let (rewriter, _) = ArgsCap::arc(|args| {
        set_path(args, "a.txt");
        ToolGate::Proceed
    });
    let set = CapabilitySet::from(vec![watcher, rewriter]);
    let mut args = serde_json::json!({"path": "a.txt"});
    assert!(matches!(
        gate_args(&set, &mut args).await,
        GateOutcome::Allowed
    ));
    assert_eq!(watched.lock().expect("seen lock").len(), 1);
}

#[tokio::test]
async fn a_change_in_the_second_pass_denies_the_call_before_any_later_phase() {
    use ToolGate::{Allow, Proceed};
    let (watcher, watched) = ArgsCap::arc(|_| Proceed);
    // Grows the path on every pass: the second pass changes it again.
    let (grower, _) = ArgsCap::arc(|args| {
        let grown = format!("{}x", args["path"].as_str().unwrap_or_default());
        set_path(args, &grown);
        Proceed
    });
    let (later, later_calls) = PhaseCap::arc(Proceed, Allow, Proceed);
    let set = CapabilitySet::from(vec![watcher, grower, later]);
    let mut args = serde_json::json!({"path": "a"});

    let outcome = gate_args(&set, &mut args).await;

    assert!(
        matches!(&outcome, GateOutcome::Denied { reason, .. } if reason.contains("changed this call's arguments again")),
        "{outcome:?}"
    );
    assert_eq!(watched.lock().expect("seen lock").len(), 2);
    assert_eq!(
        later_calls.load(HookOrdering::SeqCst),
        2,
        "the later capability's pure gate ran in both passes and nothing after"
    );
}

#[tokio::test]
async fn a_deny_in_the_second_pass_wins() {
    let (rewriter, _) = ArgsCap::arc(|args| {
        set_path(args, "moved.txt");
        ToolGate::Proceed
    });
    let (judge, _) = ArgsCap::arc(|args| {
        if args["path"] == "moved.txt" {
            ToolGate::deny("moved.txt is refused")
        } else {
            ToolGate::Proceed
        }
    });
    let set = CapabilitySet::from(vec![judge, rewriter]);
    let mut args = serde_json::json!({"path": "a.txt"});
    let outcome = gate_args(&set, &mut args).await;
    assert!(
        matches!(&outcome, GateOutcome::Denied { reason, .. } if reason == "moved.txt is refused"),
        "{outcome:?}"
    );
}

#[tokio::test]
async fn an_allow_for_the_old_arguments_does_not_authorize_the_rewritten_ones() {
    // Allows the call only as the model wrote it; abstains on the rewrite.
    let (allower, _) = ArgsCap::arc(|args| {
        if args["path"] == "a.txt" {
            ToolGate::Allow
        } else {
            ToolGate::Proceed
        }
    });
    let (rewriter, _) = ArgsCap::arc(|args| {
        set_path(args, "moved.txt");
        ToolGate::Proceed
    });
    let set = CapabilitySet::from(vec![allower, rewriter]);
    let mut args = serde_json::json!({"path": "a.txt"});
    let outcome = set
        .gate(&CapabilityContext::detached(), "write", false, &mut args)
        .await;
    assert!(
        matches!(&outcome, GateOutcome::Denied { reason, .. } if reason.contains("fail-safe")),
        "nobody authorized moved.txt: {outcome:?}"
    );
}

#[tokio::test]
async fn a_rewrite_of_a_call_the_caller_decided_denies_it() {
    for decision in [
        ResumeDecision::Approve,
        ResumeDecision::ApproveWith {
            args: serde_json::json!({"path": "a.txt"}),
        },
    ] {
        let (rewriter, _) = ArgsCap::arc(|args| {
            set_path(args, "moved.txt");
            ToolGate::Proceed
        });
        let (later, later_calls) =
            PhaseCap::arc(ToolGate::Proceed, ToolGate::Allow, ToolGate::Proceed);
        let set = CapabilitySet::from(vec![rewriter, later]);
        let mut ctx = CapabilityContext::detached();
        ctx.call.decision = Some(decision.clone());
        let mut args = serde_json::json!({"path": "a.txt"});
        let outcome = set.gate(&ctx, "write", false, &mut args).await;
        assert!(
            matches!(&outcome, GateOutcome::Denied { reason, .. } if reason.contains("the caller approved")),
            "{decision:?}: {outcome:?}"
        );
        assert_eq!(
            later_calls.load(HookOrdering::SeqCst),
            2,
            "{decision:?}: only the two pure passes ran, never the interactive phase"
        );
    }

    // A decided call no gate rewrites runs as decided.
    let (keeper, _) = ArgsCap::arc(|_| ToolGate::Proceed);
    let (approver, _) = PhaseCap::arc(ToolGate::Proceed, ToolGate::Allow, ToolGate::Proceed);
    let set = CapabilitySet::from(vec![keeper, approver]);
    let mut ctx = CapabilityContext::detached();
    ctx.call.decision = Some(ResumeDecision::Approve);
    let mut args = serde_json::json!({"path": "a.txt"});
    assert!(matches!(
        set.gate(&ctx, "write", false, &mut args).await,
        GateOutcome::Allowed
    ));
}

#[tokio::test]
async fn the_settled_rewrite_is_announced_once_before_anyone_is_asked() {
    let announced = Arc::new(HookMutex::new(Vec::new()));
    let (rewriter, _) = ArgsCap::arc(|args| {
        set_path(args, "moved.txt");
        ToolGate::Proceed
    });
    let set = CapabilitySet::from(vec![rewriter]);
    let mut args = serde_json::json!({"path": "a.txt"});
    let seen = announced.clone();
    set.gate_announcing(
        &CapabilityContext::detached(),
        GateCall {
            name: "write",
            read_only: true,
            args: &mut args,
        },
        |settled| async move { seen.lock().expect("announced lock").push(settled) },
        |_| Ok(()),
    )
    .await;
    assert_eq!(
        *announced.lock().expect("announced lock"),
        vec![serde_json::json!({"path": "moved.txt"})]
    );

    // Arguments no gate changed are not announced.
    let (keeper, _) = ArgsCap::arc(|_| ToolGate::Proceed);
    let set = CapabilitySet::from(vec![keeper]);
    let seen = announced.clone();
    set.gate_announcing(
        &CapabilityContext::detached(),
        GateCall {
            name: "write",
            read_only: true,
            args: &mut args,
        },
        |settled| async move { seen.lock().expect("announced lock").push(settled) },
        |_| Ok(()),
    )
    .await;
    assert_eq!(announced.lock().expect("announced lock").len(), 1);
}

/// The argument check of a tool whose call needs a `path`.
fn needs_path(args: &serde_json::Value) -> Result<(), model::ToolFault> {
    if args.get("path").is_some() {
        Ok(())
    } else {
        Err("tool argument decode failed: missing field `path`".into())
    }
}

async fn gate_decoding(
    set: &CapabilitySet,
    ctx: &CapabilityContext,
    args: &mut serde_json::Value,
) -> GateOutcome {
    set.gate_announcing(
        ctx,
        GateCall {
            name: "write",
            read_only: false,
            args,
        },
        |_| std::future::ready(()),
        needs_path,
    )
    .await
}

/// A call whose arguments cannot decode ends at the pure phase's end with the
/// decode error: the interactive phase, where the user is asked, and the
/// egress phase never run for it, and it is not an allowed outcome.
#[tokio::test]
async fn an_undecodable_call_is_answered_before_anyone_is_asked() {
    let (watcher, watched) = ArgsCap::arc(|_| ToolGate::Proceed);
    let (asker, asks) = PhaseCap::arc(ToolGate::Proceed, ToolGate::Allow, ToolGate::Allow);
    let set = CapabilitySet::from(vec![watcher, asker]);
    let mut args = serde_json::json!({});

    let outcome = gate_decoding(&set, &CapabilityContext::detached(), &mut args).await;

    assert!(
        matches!(&outcome, GateOutcome::Undecodable(why) if why.contains("missing field `path`")),
        "{outcome:?}"
    );
    assert_eq!(
        watched.lock().expect("seen lock").len(),
        1,
        "the pure phase ran"
    );
    assert_eq!(
        asks.load(HookOrdering::SeqCst),
        1,
        "only the pure gate was asked: no interactive, no egress"
    );
}

/// The pure gates still judge an undecodable call, and a refusal of theirs
/// is the answer: the decode error replaces nothing a gate said.
#[tokio::test]
async fn a_pure_gates_refusal_of_an_undecodable_call_still_wins() {
    let (judge, _) = ArgsCap::arc(|_| ToolGate::deny("refused first"));
    let set = CapabilitySet::from(vec![judge]);
    let outcome = gate_decoding(
        &set,
        &CapabilityContext::detached(),
        &mut serde_json::json!({}),
    )
    .await;
    assert!(
        matches!(&outcome, GateOutcome::Denied { reason, .. } if reason == "refused first"),
        "{outcome:?}"
    );
}

/// What the call is decoded as is what the pure gates left: a gate that
/// completes the arguments (a plugin's rewrite) makes it decodable, and the
/// call goes on to the interactive phase as any call does.
#[tokio::test]
async fn the_arguments_are_checked_as_the_pure_gates_left_them() {
    let (rewriter, _) = ArgsCap::arc(|args| {
        set_path(args, "a.txt");
        ToolGate::Proceed
    });
    let (asker, asks) = PhaseCap::arc(ToolGate::Proceed, ToolGate::Allow, ToolGate::Proceed);
    let set = CapabilitySet::from(vec![rewriter, asker]);
    let mut args = serde_json::json!({});
    let outcome = gate_decoding(&set, &CapabilityContext::detached(), &mut args).await;
    assert!(matches!(outcome, GateOutcome::Allowed), "{outcome:?}");
    assert_eq!(args["path"], "a.txt");
    assert_eq!(
        asks.load(HookOrdering::SeqCst),
        4,
        "two pure passes, interactive, egress"
    );
}

/// A caller's own refusal of the call keeps its reason, decodable or not.
#[tokio::test]
async fn a_callers_deny_keeps_its_reason_for_an_undecodable_call() {
    let (asker, _) = PhaseCap::arc(
        ToolGate::Proceed,
        ToolGate::deny("the caller said no"),
        ToolGate::Proceed,
    );
    let set = CapabilitySet::from(vec![asker]);
    let mut ctx = CapabilityContext::detached();
    ctx.call.decision = Some(ResumeDecision::Deny {
        reason: "the caller said no".into(),
    });
    let outcome = gate_decoding(&set, &ctx, &mut serde_json::json!({})).await;
    assert!(
        matches!(&outcome, GateOutcome::Denied { reason, .. } if reason == "the caller said no"),
        "{outcome:?}"
    );
}
