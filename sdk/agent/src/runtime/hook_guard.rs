//! Capability hooks held to their fail-safe value: the panic guard around each
//! call, a panicking gate's verdict, and how gate verdicts fold. Each hook has
//! one function here that asks a capability: through the hook trait its
//! [`Capability::hooks`] names, else through the [`Capability`] method.

use std::future::Future;

use capabilities_core::plugin_wire::{SessionEndReason, SessionSource};
use capabilities_core::{
    Capability, CapabilityContext, OutputVerdict, RequestEdit, SlashCmd, SlashCommandSpec,
    SlashOutcome, ToolGate, TurnAbort,
};
use serde_json::Value;

use super::capability_set::GateOutcome;

/// `cap`'s `slash_commands`: its
/// [`SlashCommands`](capabilities_core::SlashCommands)' when
/// [`Capability::hooks`] names them, else [`Capability::slash_commands`]; none
/// if the call panics.
pub(super) fn static_slash_commands(cap: &dyn Capability) -> &[SlashCmd] {
    let listed = || match cap.hooks().slash {
        Some(slash) => slash.slash_commands(),
        None => cap.slash_commands(),
    };
    crate::panics::catch(listed).unwrap_or_else(|payload| {
        warn_listing_panic(cap, "slash_commands", payload.as_ref());
        &[]
    })
}

/// `cap`'s `dynamic_slash_commands`, as [`static_slash_commands`] asks it;
/// none if the call panics.
pub(super) fn dynamic_slash_commands(
    cap: &dyn Capability,
    ctx: &CapabilityContext,
) -> Vec<SlashCommandSpec> {
    let listed = || match cap.hooks().slash {
        Some(slash) => slash.dynamic_slash_commands(ctx),
        None => cap.dynamic_slash_commands(ctx),
    };
    crate::panics::catch(listed).unwrap_or_else(|payload| {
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
async fn catch_hook<T>(fut: impl Future<Output = T>, cap_name: &str, hook: &str) -> Option<T> {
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

/// `cap`'s `before_turn`, through [`catch_hook`]: its
/// [`TurnHooks`](capabilities_core::TurnHooks)' when [`Capability::hooks`]
/// names them, else [`Capability::before_turn`]. `None` is a panic, one in
/// `hooks` too.
pub(super) async fn before_turn(
    cap: &dyn Capability,
    ctx: &CapabilityContext,
) -> Option<Result<(), TurnAbort>> {
    let hook = async {
        match cap.hooks().turn {
            Some(turn) => turn.before_turn(ctx).await,
            None => cap.before_turn(ctx).await.map_err(TurnAbort::from),
        }
    };
    catch_hook(hook, cap.name(), "before_turn").await
}

/// `cap`'s `after_turn`, as [`before_turn`] asks it; a panic is logged
/// under `label`.
pub(super) async fn after_turn(cap: &dyn Capability, ctx: &CapabilityContext, label: &str) {
    let hook = async {
        match cap.hooks().turn {
            Some(turn) => turn.after_turn(ctx).await,
            None => cap.after_turn(ctx).await,
        }
    };
    catch_hook(hook, cap.name(), label).await;
}

/// `cap`'s `before_request`, through [`catch_hook`]: its
/// [`RequestHooks`](capabilities_core::RequestHooks)' when named, else
/// [`Capability::before_request`].
pub(super) async fn before_request(
    cap: &dyn Capability,
    ctx: &CapabilityContext,
    edit: &mut RequestEdit<'_>,
) {
    let hook = async {
        match cap.hooks().request {
            Some(request) => request.before_request(ctx, edit).await,
            None => cap.before_request(ctx, edit).await,
        }
    };
    catch_hook(hook, cap.name(), "before_request").await;
}

/// `cap`'s `before_tool`, through [`catch_hook`]: its
/// [`ToolGates`](capabilities_core::ToolGates)' when named, else
/// [`Capability::before_tool`]. `None` is a panic.
pub(super) async fn before_tool(
    cap: &dyn Capability,
    ctx: &CapabilityContext,
    name: &str,
    read_only: bool,
    args: &mut Value,
) -> Option<ToolGate> {
    let hook = async {
        match cap.hooks().gates {
            Some(gates) => gates.before_tool(ctx, name, read_only, args).await,
            None => cap.before_tool(ctx, name, read_only, args).await,
        }
    };
    catch_hook(hook, cap.name(), "before_tool").await
}

/// `cap`'s `before_tool_interactive`, as [`before_tool`] asks it.
pub(super) async fn before_tool_interactive(
    cap: &dyn Capability,
    ctx: &CapabilityContext,
    name: &str,
    read_only: bool,
    args: &mut Value,
) -> Option<ToolGate> {
    let hook = async {
        match cap.hooks().gates {
            Some(gates) => {
                gates
                    .before_tool_interactive(ctx, name, read_only, args)
                    .await
            }
            None => {
                cap.before_tool_interactive(ctx, name, read_only, args)
                    .await
            }
        }
    };
    catch_hook(hook, cap.name(), "before_tool_interactive").await
}

/// `cap`'s `before_tool_egress`, as [`before_tool`] asks it.
pub(super) async fn before_tool_egress(
    cap: &dyn Capability,
    ctx: &CapabilityContext,
    name: &str,
    read_only: bool,
    args: &mut Value,
) -> Option<ToolGate> {
    let hook = async {
        match cap.hooks().gates {
            Some(gates) => gates.before_tool_egress(ctx, name, read_only, args).await,
            None => cap.before_tool_egress(ctx, name, read_only, args).await,
        }
    };
    catch_hook(hook, cap.name(), "before_tool_egress").await
}

/// `cap`'s `tool_hooks_skip`, as [`before_tool`] asks it.
pub(super) async fn tool_hooks_skip(
    cap: &dyn Capability,
    ctx: &CapabilityContext,
    from: &str,
    to: &str,
) -> Option<bool> {
    let hook = async {
        match cap.hooks().gates {
            Some(gates) => gates.tool_hooks_skip(ctx, from, to).await,
            None => cap.tool_hooks_skip(ctx, from, to).await,
        }
    };
    catch_hook(hook, cap.name(), "tool_hooks_skip").await
}

/// `cap`'s `after_tool`, through [`catch_hook`]: its
/// [`ToolResultHooks`](capabilities_core::ToolResultHooks)' when named, else
/// [`Capability::after_tool`].
pub(super) async fn after_tool(
    cap: &dyn Capability,
    ctx: &CapabilityContext,
    name: &str,
    args: &Value,
    result: &mut String,
) {
    let hook = async {
        match cap.hooks().results {
            Some(results) => results.after_tool(ctx, name, args, result).await,
            None => cap.after_tool(ctx, name, args, result).await,
        }
    };
    catch_hook(hook, cap.name(), "after_tool").await;
}

/// `cap`'s `before_finish`, through [`catch_hook`]: its
/// [`FinishHooks`](capabilities_core::FinishHooks)' when named, else
/// [`Capability::before_finish`]. `None` is a panic.
pub(super) async fn before_finish(
    cap: &dyn Capability,
    ctx: &CapabilityContext,
    output: &str,
) -> Option<OutputVerdict> {
    let hook = async {
        match cap.hooks().finish {
            Some(finish) => finish.before_finish(ctx, output).await,
            None => cap.before_finish(ctx, output).await,
        }
    };
    catch_hook(hook, cap.name(), "before_finish").await
}

/// `cap`'s `after_finish`, as [`before_finish`] asks it.
pub(super) async fn after_finish(
    cap: &dyn Capability,
    ctx: &CapabilityContext,
    answer: &mut String,
) {
    let hook = async {
        match cap.hooks().finish {
            Some(finish) => finish.after_finish(ctx, answer).await,
            None => cap.after_finish(ctx, answer).await,
        }
    };
    catch_hook(hook, cap.name(), "after_finish").await;
}

/// `cap`'s `finish_note`, as [`before_finish`] asks it.
pub(super) async fn finish_note(
    cap: &dyn Capability,
    ctx: &CapabilityContext,
    answer: &str,
) -> Option<Option<String>> {
    let hook = async {
        match cap.hooks().finish {
            Some(finish) => finish.finish_note(ctx, answer).await,
            None => cap.finish_note(ctx, answer).await,
        }
    };
    catch_hook(hook, cap.name(), "finish_note").await
}

/// `cap`'s `handle_slash`, as [`static_slash_commands`] asks it, through
/// [`catch_hook`]. `None` is a panic.
pub(super) async fn handle_slash(
    cap: &dyn Capability,
    verb: &str,
    arg: &str,
    ctx: &CapabilityContext,
) -> Option<SlashOutcome> {
    let hook = async {
        match cap.hooks().slash {
            Some(slash) => slash.handle_slash(verb, arg, ctx).await,
            None => cap.handle_slash(verb, arg, ctx).await,
        }
    };
    catch_hook(hook, cap.name(), "handle_slash").await
}

/// `cap`'s `reset_session`: its [`Lifecycle`](capabilities_core::Lifecycle)'s
/// when named, else [`Capability::reset_session`]. Unguarded: the caller
/// holds it to its deadline and catches its panic.
pub(super) async fn reset_session(cap: &dyn Capability, source: SessionSource) {
    match cap.hooks().lifecycle {
        Some(lifecycle) => lifecycle.reset_session(source).await,
        None => cap.reset_session(source).await,
    }
}

/// `cap`'s `shutdown`, as [`reset_session`] asks it.
pub(super) async fn shutdown(cap: &dyn Capability, reason: SessionEndReason) {
    match cap.hooks().lifecycle {
        Some(lifecycle) => lifecycle.shutdown(reason).await,
        None => cap.shutdown(reason).await,
    }
}
