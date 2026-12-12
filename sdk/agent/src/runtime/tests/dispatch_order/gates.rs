//! Dispatch tests of how the gate phases' verdicts combine.

use super::*;

#[tokio::test]
async fn gate_first_deny_wins_and_later_capabilities_are_not_asked() {
    use ToolGate::{Allow, Proceed};
    let (deny, _) = PhaseCap::arc(ToolGate::deny("first"), Proceed, Proceed);
    let (later, later_calls) = PhaseCap::arc(Allow, Allow, Allow);
    let outcome = gate(&CapabilitySet::from(vec![deny, later]), true).await;
    assert!(matches!(outcome, GateOutcome::Denied { reason, .. } if reason == "first"));
    assert_eq!(later_calls.load(HookOrdering::SeqCst), 0);
}

#[tokio::test]
async fn gate_egress_runs_after_authorization_and_can_still_deny() {
    use ToolGate::{Allow, Proceed};
    let (approver, _) = PhaseCap::arc(Proceed, Allow, Proceed);
    let (egress, egress_calls) = PhaseCap::arc(Proceed, Proceed, ToolGate::deny("egress"));
    let outcome = gate(&CapabilitySet::from(vec![approver, egress]), false).await;
    assert!(matches!(outcome, GateOutcome::Denied { reason, .. } if reason == "egress"));
    assert_eq!(
        egress_calls.load(HookOrdering::SeqCst),
        3,
        "the egress capability saw all three phases"
    );
}

#[tokio::test]
async fn gate_no_opinion_allows_read_only_and_denies_writable() {
    use ToolGate::Proceed;
    let (abstain, _) = PhaseCap::arc(Proceed, Proceed, Proceed);
    let set = CapabilitySet::from(vec![abstain]);
    assert!(matches!(gate(&set, true).await, GateOutcome::Allowed));
    assert!(matches!(
        gate(&set, false).await,
        GateOutcome::Denied { reason, .. } if reason.contains("fail-safe deny")
    ));
    assert!(matches!(
        gate(&CapabilitySet::default(), false).await,
        GateOutcome::Denied { .. }
    ));
}
