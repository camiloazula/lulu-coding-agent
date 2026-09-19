use schemars::JsonSchema;
use serde::de::DeserializeOwned;

use capabilities_core::ToolGate;
use model::Usage;

use super::lifecycle::catch_hook;
use super::Agent;

pub(super) enum GateOutcome {
    Allowed,
    Denied(String),
}

impl<D, O> Agent<D, O>
where
    D: Clone + Send + Sync + 'static,
    O: DeserializeOwned + JsonSchema + Clone + Send + Sync + 'static,
{
    /// Run the control-flow-enforced pure, interactive, then egress phases.
    /// Any denial wins; writable calls require an explicit authorization.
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
    ) -> GateOutcome {
        let mut gate_ran = false;
        let mut verdict: Option<bool> = None;
        let mut deny_reason = String::new();

        if let Some(mut context) = self.hook_ctx(deps, iteration, usage, run_id) {
            context.tool_call_id = std::sync::Arc::from(call_id);
            gate_ran = true;

            for capability in self.capabilities.iter() {
                let gate = catch_hook(
                    capability.before_tool(&context, name, read_only, args),
                    capability.name(),
                    "before_tool",
                )
                .await
                .unwrap_or(ToolGate::Proceed);
                apply_verdict(gate, &mut verdict, &mut deny_reason);
                if verdict == Some(false) {
                    break;
                }
            }

            if verdict != Some(false) {
                for capability in self.capabilities.iter() {
                    let gate = catch_hook(
                        capability.before_tool_interactive(&context, name, read_only, args),
                        capability.name(),
                        "before_tool_interactive",
                    )
                    .await
                    .unwrap_or(ToolGate::Proceed);
                    apply_verdict(gate, &mut verdict, &mut deny_reason);
                    if verdict == Some(false) {
                        break;
                    }
                }
            }

            if verdict != Some(false) && (read_only || verdict == Some(true)) {
                for capability in self.capabilities.iter() {
                    let gate = catch_hook(
                        capability.before_tool_egress(&context, name, read_only, args),
                        capability.name(),
                        "before_tool_egress",
                    )
                    .await
                    .unwrap_or(ToolGate::Proceed);
                    apply_verdict(gate, &mut verdict, &mut deny_reason);
                    if verdict == Some(false) {
                        break;
                    }
                }
            }
        }

        let outcome = match verdict {
            Some(false) => GateOutcome::Denied(deny_reason),
            Some(true) => GateOutcome::Allowed,
            None if read_only => GateOutcome::Allowed,
            None if !gate_ran => GateOutcome::Denied(
                "no capability context available to authorize this writable tool \
                 (fail-safe deny)"
                    .to_string(),
            ),
            None => GateOutcome::Denied(
                "no approval gate authorized this writable tool (fail-safe deny)".to_string(),
            ),
        };
        tracing::Span::current().record(
            "approval.decision",
            match &outcome {
                GateOutcome::Allowed => "allow",
                GateOutcome::Denied(_) => "deny",
            },
        );
        outcome
    }
}

fn apply_verdict(gate: ToolGate, verdict: &mut Option<bool>, deny_reason: &mut String) {
    match gate {
        ToolGate::Deny(reason) => {
            *verdict = Some(false);
            *deny_reason = reason;
        }
        ToolGate::Allow => *verdict = Some(true),
        ToolGate::Proceed => {}
    }
}
