use super::tool_dispatch::{tool_label, PreparedCall};
use crate::run::api::context::bind_tool;
use crate::run::hooks::{GateCall, GateOutcome};
use crate::run::open::open_run::OpenRun;
use crate::run::{Deps, RunEvent};

/// Authorize one tool call through the capability gate phases (see
/// [`crate::run::CapabilitySet`]'s `gate`). `decision` is the caller's answer
/// for this call in a resumed run; it rides on the gate context as
/// `call.decision` so the approval gate can honour it. Without a
/// capability context no gate can run, so a writable call is denied
/// (fail-safe) and a read-only one is allowed.
pub(super) async fn authorize_tool_call<D: Deps>(
    run: &OpenRun<'_, D>,
    call: &mut PreparedCall<'_>,
    read_only: bool,
) -> GateOutcome {
    // The call's parts, under the names the body uses.
    let runner = run.runner;
    let call_id = call.id;
    let name = call.name;
    let decision = call.decision;
    // A gate that rewrote the arguments: the frontend, which was shown
    // the model's on `ToolStart`, is shown the ones that would run before
    // anyone is asked about them. The question the gate may ask next comes
    // after this one, and carries the label and the arguments itself
    // (`AgentEvent::ApprovalRequest`): the card is never stale.
    let announce = |settled: serde_json::Value| async move {
        run.events
            .send(RunEvent::ToolArgsRewritten {
                call_id: call_id.to_string(),
                label: tool_label(runner, name, &settled),
                args: settled,
            })
            .await;
    };
    let outcome = match run.hook_ctx() {
        Some(mut context) => {
            context.call.id = std::sync::Arc::from(call_id);
            context.call.decision = decision.cloned();
            // What the tool declared a guard reads in its arguments.
            context.call.guarded = runner
                .tools
                .iter()
                .find(|registered| registered.def.name.as_str() == name)
                .map(|registered| registered.def.guarded.clone())
                .unwrap_or_default();
            // What the tool belongs to, and the name it has at home.
            bind_tool(runner, &mut context, name);
            // Whether the arguments decode into the tool's argument type
            // is asked of the tool itself once the pure gates have
            // settled them: a call that can never run is not put to
            // anyone for approval.
            let tool = runner
                .tools
                .iter()
                .find(|registered| registered.def.name.as_str() == name);
            let decodes =
                |settled: &serde_json::Value| tool.map_or(Ok(()), |tool| tool.check_args(settled));
            runner
                .capabilities
                .gate_announcing(
                    &context,
                    GateCall {
                        name,
                        read_only,
                        args: &mut call.args,
                    },
                    announce,
                    decodes,
                )
                .await
        }
        None if read_only => GateOutcome::Allowed,
        None => GateOutcome::Denied {
            reason: "no capability context available to authorize this writable tool \
                     (fail-safe deny)"
                .to_string(),
            risks: Vec::new(),
            held: None,
        },
    };
    tracing::Span::current().record(
        "approval.decision",
        match &outcome {
            GateOutcome::Allowed => "allow",
            GateOutcome::Denied { .. } => "deny",
            GateOutcome::Undecodable(_) => "undecodable",
            GateOutcome::Deferred(_) => "defer",
        },
    );
    if let GateOutcome::Denied { risks, .. } = &outcome {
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
pub(in crate::run) fn span_findings(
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
