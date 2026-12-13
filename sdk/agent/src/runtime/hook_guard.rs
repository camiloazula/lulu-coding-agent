//! Capability hooks held to their fail-safe value: the panic guard around each
//! call, a panicking gate's verdict, and how gate verdicts fold.

use std::future::Future;

use capabilities_core::{Capability, CapabilityContext, SlashCmd, SlashCommandSpec, ToolGate};

use super::capability_set::GateOutcome;

/// `cap`'s [`Capability::slash_commands`], or none if the call panics.
pub(super) fn static_slash_commands(cap: &dyn Capability) -> &[SlashCmd] {
    crate::panics::catch(|| cap.slash_commands()).unwrap_or_else(|payload| {
        warn_listing_panic(cap, "slash_commands", payload.as_ref());
        &[]
    })
}

/// `cap`'s [`Capability::dynamic_slash_commands`], or none if the call
/// panics.
pub(super) fn dynamic_slash_commands(
    cap: &dyn Capability,
    ctx: &CapabilityContext,
) -> Vec<SlashCommandSpec> {
    crate::panics::catch(|| cap.dynamic_slash_commands(ctx)).unwrap_or_else(|payload| {
        warn_listing_panic(cap, "dynamic_slash_commands", payload.as_ref());
        Vec::new()
    })
}

fn warn_listing_panic(cap: &dyn Capability, hook: &str, payload: &(dyn std::any::Any + Send)) {
    tracing::warn!(
        capability = cap.name(),
        hook,
        panic = %panic_message(payload),
        "capability slash listing panicked; dropping its commands"
    );
}

/// What a gate hook that panicked counts as: a refusal that says the gate
/// failed. A panic in a gate is never an abstention (`Proceed`), which would
/// let a read-only call run although the permission gate never judged it, and
/// is not an authorization either.
pub(super) fn gate_failed(cap_name: &str, hook: &str) -> ToolGate {
    ToolGate::deny(format!(
        "the {cap_name} gate failed ({hook} panicked) and did not clear this call, \
         so it was not run"
    ))
}

/// Add the refusal `more` (of kind `more_held`) to the one the walk holds
/// (`reason`, `held`): one text, the guide's first, and the kind of the guide
/// hold when there is one, since its notice names what was not read.
pub(super) fn merge_reads(
    reason: &mut String,
    held: &mut crate::Held,
    more: String,
    more_held: crate::Held,
) {
    if matches!(more_held, crate::Held::GuideFirst(_)) {
        *reason = format!("{more} Also, {reason}");
        *held = more_held;
    } else {
        reason.push_str(" Also, ");
        reason.push_str(&more);
    }
}

/// Fold one gate verdict into the walk. `Deny` and `Defer` end it (the
/// returned outcome); `Allow` marks the call authorized; `Proceed` abstains.
pub(super) fn apply_verdict(gate: ToolGate, authorized: &mut bool) -> Option<GateOutcome> {
    match gate {
        ToolGate::Deny {
            reason,
            risks,
            held,
        } => Some(GateOutcome::Denied {
            reason,
            risks,
            held,
        }),
        ToolGate::Defer(risks) => Some(GateOutcome::Deferred(risks)),
        ToolGate::Allow => {
            *authorized = true;
            None
        }
        ToolGate::Proceed => None,
    }
}

/// Run a capability lifecycle-hook future, isolating a panic. The hooks run
/// outside [`super::Runner`]'s tool-call `catch_unwind`, so without this a
/// panicking hook would unwind the run-loop task, drop the event channel, and
/// surface as a *clean* end-of-turn with no error. Here a panic is
/// warn-logged and the hook treated as a no-op: `Some(output)` on success,
/// `None` on panic. Each dispatch method picks the fail-safe default for
/// `None` (a gate denies, a validator accepts, a `before_turn` aborts).
pub(super) async fn catch_hook<T>(
    fut: impl Future<Output = T>,
    cap_name: &str,
    hook: &str,
) -> Option<T> {
    match crate::panics::catch_async(fut).await {
        Ok(output) => Some(output),
        Err(payload) => {
            tracing::warn!(
                capability = cap_name,
                hook,
                panic = %panic_message(&*payload),
                "capability hook panicked; its fail-safe value applies"
            );
            None
        }
    }
}

/// The text a caught panic carried ([`crate::panics::message`]); a payload
/// with no text is reported opaquely.
pub(super) fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    crate::panics::message(payload).unwrap_or_else(|| "non-string panic payload".to_string())
}
