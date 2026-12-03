use schemars::JsonSchema;
use serde::de::DeserializeOwned;

use model::{Decision, Usage};

use tokio::sync::mpsc;

use super::capability_set::GateOutcome;
use super::{RunEvent, Runner};

impl<D, O> Runner<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// Authorize one tool call through the capability gate phases (see
    /// [`super::CapabilitySet`]'s `gate`). `decision` is the caller's answer
    /// for this call in a resumed run; it rides on the gate context as
    /// `call_decision` so the approval gate can honour it. Without a
    /// capability context no gate can run, so a writable call is denied
    /// (fail-safe) and a read-only one is allowed.
    #[allow(
        clippy::too_many_arguments,
        reason = "gate context is a single tool call with explicit security inputs"
    )]
    pub(super) async fn authorize_tool_call(
        &self,
        deps: &D,
        iteration: u32,
        usage: &Usage,
        call_id: &str,
        name: &str,
        read_only: bool,
        args: &mut serde_json::Value,
        run_id: &str,
        decision: Option<&Decision>,
        tx: &mpsc::Sender<RunEvent<O>>,
    ) -> GateOutcome {
        // A gate that rewrote the arguments: the frontend, which was shown
        // the model's on `ToolStart`, is shown the ones that would run before
        // anyone is asked about them. The question the gate may ask next
        // travels apart from the run's events and can overtake this one, so
        // it carries the label and the arguments itself
        // (`AgentEvent::ApprovalRequest`): the card is never stale.
        let announce = |settled: serde_json::Value| async move {
            let _ = tx
                .send(RunEvent::ToolArgsRewritten {
                    call_id: call_id.to_string(),
                    label: self.tool_label(name, &settled),
                    args: settled,
                })
                .await;
        };
        let outcome = match self.hook_ctx(deps, iteration, usage, run_id) {
            Some(mut context) => {
                context.tool_call_id = std::sync::Arc::from(call_id);
                context.call_decision = decision.cloned();
                // What the tool declared a guard reads in its arguments.
                context.call_guarded = self
                    .tools
                    .iter()
                    .find(|t| t.def.name.as_str() == name)
                    .map(|t| t.def.guarded.clone())
                    .unwrap_or_default();
                // What the tool belongs to: a session rule is bound to it.
                context.call_owner = self
                    .tools
                    .iter()
                    .find(|t| t.def.name.as_str() == name)
                    .and_then(|t| t.def.owner.clone());
                // Whether the arguments decode into the tool's argument type
                // is asked of the tool itself once the pure gates have
                // settled them: a call that can never run is not put to
                // anyone for approval.
                let tool = self.tools.iter().find(|t| t.def.name.as_str() == name);
                let decodes = |settled: &serde_json::Value| {
                    tool.map_or(Ok(()), |tool| tool.check_args(settled))
                };
                self.capabilities
                    .gate_announcing(&context, name, read_only, args, announce, decodes)
                    .await
            }
            None if read_only => GateOutcome::Allowed,
            None => GateOutcome::Denied(
                "no capability context available to authorize this writable tool \
                 (fail-safe deny)"
                    .to_string(),
                Vec::new(),
            ),
        };
        tracing::Span::current().record(
            "approval.decision",
            match &outcome {
                GateOutcome::Allowed => "allow",
                GateOutcome::Denied(..) => "deny",
                GateOutcome::Undecodable(_) => "undecodable",
                GateOutcome::Deferred(_) => "defer",
            },
        );
        if let GateOutcome::Denied(_, risks) = &outcome {
            let whole = providers::trace_payloads_enabled();
            if let Some((rules, findings)) = span_findings(risks, whole) {
                let span = tracing::Span::current();
                span.record("approval.rules", rules.as_str());
                if let Some(findings) = findings {
                    span.record("approval.findings", findings.as_str());
                }
            }
        }
        outcome
    }
}

/// What the `tool.call` span records of the findings in a call the gate
/// refused, whoever said no; `None` when the refusal came with none.
///
/// First the rule names, comma-separated (`approval.rules`): stable
/// identifiers that hold nothing of the call, so they are always recorded.
/// Then the findings whole, as JSON (`approval.findings`), only as a payload:
/// a finding quotes the call (its target), so it follows the rule of the
/// arguments ([`super::tool_calls::span_payload`]): recorded only when
/// `payloads` says payload capture is on, and then after the mandatory
/// redaction pass.
pub(super) fn span_findings(
    risks: &[model::RiskFinding],
    payloads: bool,
) -> Option<(String, Option<String>)> {
    if risks.is_empty() {
        return None;
    }
    let rules: Vec<&str> = risks.iter().map(|risk| risk.rule.as_str()).collect();
    let findings = payloads
        .then(|| serde_json::to_string(risks).ok())
        .flatten()
        .map(|mut findings| {
            redaction::scrub_text(&mut findings);
            findings
        });
    Some((rules.join(","), findings))
}
