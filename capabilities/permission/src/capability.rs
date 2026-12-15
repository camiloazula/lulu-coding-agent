//! The permission capability: its type, `impl Capability`, its gate, and how an answer the
//! user gave becomes the call's verdict.

use std::sync::RwLock;

use async_trait::async_trait;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{
    Capability, CapabilityContext, CapabilityKind, Hooks, LiveSetting, ToolGate, ToolGates,
};
use model::{ApprovalDecision, ResumeDecision, RiskFinding};
use serde_json::Value;

use crate::{auto, policy, session_rules, Mode, PermissionConfigExt, ID};

/// The name of the permission mode's live setting.
pub const MODE_SETTING: &str = "mode";

/// The approval-gate capability. It keeps only the configured default mode;
/// each session's own mode is a live setting in its `SessionState`, and the
/// interactive channel arrives per call on the context.
pub struct PermissionCapability {
    default_mode: RwLock<Mode>,
}

/// A gate no config reached yet asks the most: it starts in [`Mode::Manual`].
/// [`Capability::configure`] then sets the configured default, which is
/// [`Mode::Auto`] when the config names none.
impl Default for PermissionCapability {
    fn default() -> Self {
        Self {
            default_mode: RwLock::new(Mode::Manual),
        }
    }
}

impl PermissionCapability {
    /// The mode a session starts in: the one the last applied config names.
    #[must_use]
    pub fn default_mode(&self) -> Mode {
        *self.default_mode.read().recover_poisoned()
    }

    /// The mode `ctx`'s session runs in right now. A turn reads it on every
    /// tool call, so a change mid-turn applies from the next call.
    #[must_use]
    pub fn mode(&self, ctx: &CapabilityContext) -> Mode {
        Mode::from_config_str(self.mode_setting().current(&ctx.session.state))
    }

    fn mode_setting(&self) -> LiveSetting {
        LiveSetting::new(
            MODE_SETTING,
            Mode::ALL.into_iter().map(Mode::as_str).collect(),
            self.default_mode().as_str(),
        )
    }
}

impl Capability for PermissionCapability {
    fn name(&self) -> &'static str {
        ID
    }

    /// Mutually-exclusive `approval` slot: exactly one approval gate per
    /// session. Being a slot (not an `Open` toggle) is what makes it mandatory.
    fn kind(&self) -> CapabilityKind {
        CapabilityKind::Slot("approval")
    }

    fn description(&self) -> &'static str {
        "Approval gate"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Core
    }

    fn locked(&self) -> bool {
        true
    }

    /// Seed the default mode from config. A session that chose its own mode
    /// keeps it; the others follow the new default.
    fn configure(&self, cfg: &config::Config) {
        *self.default_mode.write().recover_poisoned() = cfg.default_permission_mode();
    }

    /// Default config: the starting permission mode. Materialized into
    /// `capabilities.permission.configurations.mode` at boot.
    fn default_config(&self) -> serde_json::Map<String, Value> {
        let mut defaults = serde_json::Map::new();
        defaults.insert(
            MODE_SETTING.to_string(),
            Value::String(Mode::default().as_str().to_string()),
        );
        defaults
    }

    fn live_settings(&self) -> Vec<LiveSetting> {
        vec![self.mode_setting()]
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            gates: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait]
impl ToolGates for PermissionCapability {
    async fn before_tool_interactive(
        &self,
        ctx: &CapabilityContext,
        tool_name: &str,
        read_only: bool,
        args: &mut Value,
    ) -> ToolGate {
        // The caller already answered this exact call (a resumed run): honour
        // it in every mode, before anything else. An approval of the model's
        // own call is final. An approval with edited arguments is not: the
        // edit is the caller's own words, which no guard has read, so it is
        // judged like a call the model made, and only a finding asks again.
        match &ctx.call.decision {
            Some(ResumeDecision::Approve) => {
                // What the user approved, the sandbox lets this run write.
                let mode = self.mode(ctx);
                let risks = policy::judge(ctx, mode, tool_name, read_only, args)
                    .as_ref()
                    .map(policy::Judged::risks)
                    .unwrap_or_default();
                grant_approved(ctx, tool_name, args, &risks);
                return ToolGate::Allow;
            }
            Some(ResumeDecision::ApproveWith { .. }) => {
                return self.judge_edited(ctx, tool_name, read_only, args).await;
            }
            // The caller said no to a call it was shown with its findings:
            // the refusal carries them, as a deny at the prompt does.
            Some(ResumeDecision::Deny { reason }) => {
                let mode = self.mode(ctx);
                let risks = policy::judge(ctx, mode, tool_name, read_only, args)
                    .as_ref()
                    .map(policy::Judged::risks)
                    .unwrap_or_default();
                return ToolGate::Deny {
                    reason: reason.clone(),
                    risks,
                    held: None,
                };
            }
            None => {}
        }
        // A guard reads a call before anything else decides, the read-only
        // shortcut included: a fetch of a local or metadata address is a
        // read-only call too, and asks (`policy`). A risky shell line is
        // never cleared by the classifier and in `Bypass` may be denied.
        let mode = self.mode(ctx);
        let judged = policy::judge(ctx, mode, tool_name, read_only, args);
        // Read-only tools run without confirmation, in any mode, where no
        // guard has a finding.
        if read_only && judged.is_none() {
            return ToolGate::Allow;
        }
        let stance = policy::stance(mode, judged.as_ref());
        let risks = judged
            .as_ref()
            .map(policy::Judged::risks)
            .unwrap_or_default();
        match stance {
            policy::Stance::Run => return ToolGate::Allow,
            policy::Stance::Deny(reason) => {
                return ToolGate::Deny {
                    reason,
                    risks,
                    held: None,
                }
            }
            policy::Stance::Ask | policy::Stance::Classify => {}
        }
        // A call the user allowed for this session runs without asking, and
        // without the auto-mode classifier's request. A risky call has no
        // rule, bar a file call beyond the workspace (`SessionRule::for_asked`).
        if session_rules::allows(ctx, tool_name, args, &risks) {
            return ToolGate::Allow;
        }
        // A separate classifier call decides; anything short of a positive
        // ALLOW — including a context with no model — falls back to the
        // interactive ask `Manual` uses. The classifier can convert an ask
        // into an allow, never a deny: the user stays the deny authority, at
        // the prompt.
        if stance == policy::Stance::Classify {
            if let Some(model) = &ctx.model.handle {
                if auto::classify(model, tool_name, args).await == auto::Verdict::Allow {
                    return ToolGate::Allow;
                }
            }
        }
        // Ask the user via the interactive channel on the context. The
        // channel denies (fail-safe) if no real handler was injected.
        ask_user(ctx, tool_name, args, &risks).await
    }
}

impl PermissionCapability {
    /// The gate for a call the caller approved with edited arguments
    /// (`ResumeDecision::ApproveWith`): `args` are the edited ones. The edit is
    /// judged by the same guards, in the same mode, as a call the model made,
    /// and a finding in it asks again, with that finding on the question, or
    /// in `Bypass` is denied for the seven rules `Bypass` denies. An edit with
    /// no finding runs: the caller chose it, and a guard has nothing to say.
    ///
    /// This cannot loop: an allow once from the ask runs the call, and the
    /// call is not judged a second time. With nobody to ask (a channel that
    /// can only defer) the edit is denied, not deferred: a deferral would hand
    /// the caller the same question on the same edit, and the only decision
    /// that would run it, `Approve`, runs the model's own arguments, not the
    /// edit.
    async fn judge_edited(
        &self,
        ctx: &CapabilityContext,
        tool_name: &str,
        read_only: bool,
        args: &Value,
    ) -> ToolGate {
        let mode = self.mode(ctx);
        let judged = policy::judge(ctx, mode, tool_name, read_only, args)
            .filter(|judged| !judged.risks().is_empty());
        let Some(judged) = judged else {
            return ToolGate::Allow;
        };
        let risks = judged.risks();
        match policy::stance(mode, Some(&judged)) {
            policy::Stance::Run => return ToolGate::Allow,
            policy::Stance::Deny(reason) => {
                return ToolGate::Deny {
                    reason,
                    risks,
                    held: None,
                }
            }
            policy::Stance::Ask | policy::Stance::Classify => {}
        }
        if session_rules::allows(ctx, tool_name, args, &risks) {
            return ToolGate::Allow;
        }
        match ask_user(ctx, tool_name, args, &risks).await {
            ToolGate::Defer(risks) => {
                let reason = format!(
                    "the edited arguments need approval ({}) and nobody could be asked; \
                     run them in a session that can ask, or edit them",
                    risks
                        .iter()
                        .map(|risk| match &risk.instead {
                            Some(instead) => format!("{}; instead, {instead}", risk.reason),
                            None => risk.reason.clone(),
                        })
                        .collect::<Vec<_>>()
                        .join("; ")
                );
                ToolGate::Deny {
                    reason,
                    risks,
                    held: None,
                }
            }
            gate => gate,
        }
    }
}

/// The interactive ask, shared by every mode that asks. With no interactive
/// handler injected the channel defers, and the call waits for the caller's
/// decision on a follow-up run. An allow for the session keeps the rule that
/// covers the call (`session_rules`); a call with risks has none, bar a
/// file call beyond the workspace, and is allowed once only.
async fn ask_user(
    ctx: &CapabilityContext,
    tool_name: &str,
    args: &Value,
    risks: &[RiskFinding],
) -> ToolGate {
    match ctx
        .run
        .approval
        .approve(tool_name, args, &ctx.call.id, risks)
        .await
    {
        ApprovalDecision::Allow => {
            grant_approved(ctx, tool_name, args, risks);
            ToolGate::Allow
        }
        ApprovalDecision::AllowForSession => {
            session_rules::keep(ctx, tool_name, args, risks);
            grant_approved(ctx, tool_name, args, risks);
            ToolGate::Allow
        }
        // The refusal carries what the guard found, whoever said no, so the
        // run's records can name the rule.
        ApprovalDecision::Deny(reason) => ToolGate::Deny {
            reason,
            risks: risks.to_vec(),
            held: None,
        },
        ApprovalDecision::Defer => ToolGate::Defer(risks.to_vec()),
    }
}

/// A `bash` call the user allowed writes the paths its findings name (a
/// write or a delete beyond the workspace): the OS sandbox lets that one run
/// write them, or the approval would mean nothing and the kernel would refuse
/// what the user just allowed (`docs/design/sandbox.md`).
fn grant_approved(ctx: &CapabilityContext, tool_name: &str, args: &Value, risks: &[RiskFinding]) {
    if tool_name != "bash" {
        return;
    }
    let cwd = capabilities_core::shell_cwd_now(ctx)
        .or_else(|| ctx.session.workspace_dirs.first().cloned())
        .unwrap_or_default();
    let home = std::env::home_dir();
    let paths = capabilities_core::sandbox::approved_paths(risks, &cwd, home.as_deref());
    let command = args
        .get("command")
        .and_then(Value::as_str)
        .unwrap_or_default();
    capabilities_core::sandbox::grant(ctx, &ctx.call.id, command, paths);
}
