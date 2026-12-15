//! Capability hooks held to their fail-safe value: the panic guard around each
//! call, a panicking gate's verdict, and how gate verdicts fold. Each hook has
//! one function here that asks a capability through the hook trait its
//! [`Capability::hooks`] names, and answers that trait's default when it
//! names none. The two plain methods a running agent asks between builds,
//! [`Capability::tools_generation`] and [`Capability::provide`], are guarded
//! here the same way.

use std::{future::Future, sync::Arc};

use capabilities_core::{
    Capability, CapabilityContext, OutputVerdict, Provided, RequestEdit, Resource,
    SessionEndReason, SessionSource, SlashCmd, SlashCommandSpec, SlashOutcome, ToolGate, TurnAbort,
};
use serde_json::Value;

use super::GateOutcome;

/// `capability`'s `slash_commands`: its
/// [`SlashCommands`](capabilities_core::SlashCommands)' when
/// [`Capability::hooks`] names them, else none; none if the call panics.
pub(super) fn static_slash_commands(capability: &dyn Capability) -> &[SlashCmd] {
    let listed = || match capability.hooks().slash {
        Some(slash) => slash.slash_commands(),
        None => &[],
    };
    crate::panics::catch(listed).unwrap_or_else(|payload| {
        warn_listing_panic(capability, "slash_commands", payload.as_ref());
        &[]
    })
}

/// `capability`'s `dynamic_slash_commands`, as [`static_slash_commands`] asks it;
/// none if the call panics.
pub(super) fn dynamic_slash_commands(
    capability: &dyn Capability,
    ctx: &CapabilityContext,
) -> Vec<SlashCommandSpec> {
    let listed = || match capability.hooks().slash {
        Some(slash) => slash.dynamic_slash_commands(ctx),
        None => Vec::new(),
    };
    crate::panics::catch(listed).unwrap_or_else(|payload| {
        warn_listing_panic(capability, "dynamic_slash_commands", payload.as_ref());
        Vec::new()
    })
}

/// `capability`'s [`Capability::tools_generation`]; `None` if the call panics: an
/// unreadable generation is not a new one, so a broken capability neither
/// ends the session nor sets off a rebuild.
pub(super) fn tools_generation(capability: &dyn Capability) -> Option<u64> {
    crate::panics::catch(|| capability.tools_generation())
        .map_err(|payload| warn_call_panic(capability, "tools_generation", payload.as_ref()))
        .ok()
}

/// What `capability` offers ([`Capability::provide`]); `None` if the call panics.
pub(super) fn provided(capability: &dyn Capability) -> Option<Provided> {
    crate::panics::catch(|| Provided::of(capability))
        .map_err(|payload| warn_call_panic(capability, "provide", payload.as_ref()))
        .ok()
}

/// The handle of `R` the first of `capabilities` offers, asked in order. It fails
/// closed: the first capability whose `provide` panics ends the search with
/// `None`, so a later capability's handle never stands in for one a broken
/// capability may have meant to offer.
pub(super) fn first_provided<R: Resource + ?Sized>(
    capabilities: &[Arc<dyn Capability>],
) -> Option<R::Handle> {
    for capability in capabilities {
        if let Some(handle) = provided(capability.as_ref())?.take::<R>() {
            return Some(handle);
        }
    }
    None
}

fn warn_call_panic(capability: &dyn Capability, call: &str, payload: &(dyn std::any::Any + Send)) {
    tracing::warn!(
        capability = capability.name(),
        hook = call,
        panic = %panic_message(payload),
        "capability call panicked; its fail-safe value applies"
    );
}

fn warn_listing_panic(
    capability: &dyn Capability,
    hook: &str,
    payload: &(dyn std::any::Any + Send),
) {
    tracing::warn!(
        capability = capability.name(),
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
/// outside [`crate::run::Runner`]'s tool-call `catch_unwind`, so without this a
/// panicking hook would unwind the run-loop task, drop the event channel, and
/// surface as a *clean* end-of-turn with no error. Here a panic is
/// warn-logged and the hook treated as a no-op: `Some(output)` on success,
/// `None` on panic. Each dispatch method picks the fail-safe default for
/// `None` (a gate denies, a validator accepts, a `before_turn` aborts).
async fn catch_hook<T>(future: impl Future<Output = T>, cap_name: &str, hook: &str) -> Option<T> {
    match crate::panics::catch_async(future).await {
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
pub(in crate::run) fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    crate::panics::message(payload).unwrap_or_else(|| "non-string panic payload".to_string())
}

/// `capability`'s `before_turn`, through [`catch_hook`]: its
/// [`TurnHooks`](capabilities_core::TurnHooks)' when [`Capability::hooks`]
/// names them, else `Ok`. `None` is a panic, one in `hooks` too.
pub(super) async fn before_turn(
    capability: &dyn Capability,
    ctx: &CapabilityContext,
) -> Option<Result<(), TurnAbort>> {
    let hook = async {
        match capability.hooks().turn {
            Some(turn) => turn.before_turn(ctx).await,
            None => Ok(()),
        }
    };
    catch_hook(hook, capability.name(), "before_turn").await
}

/// `capability`'s `after_turn`, as [`before_turn`] asks it; a panic is logged
/// under `label`.
pub(super) async fn after_turn(capability: &dyn Capability, ctx: &CapabilityContext, label: &str) {
    let hook = async {
        if let Some(turn) = capability.hooks().turn {
            turn.after_turn(ctx).await;
        }
    };
    catch_hook(hook, capability.name(), label).await;
}

/// `capability`'s `before_request`, through [`catch_hook`]: its
/// [`RequestHooks`](capabilities_core::RequestHooks)' when named, else no
/// edit.
pub(super) async fn before_request(
    capability: &dyn Capability,
    ctx: &CapabilityContext,
    edit: &mut RequestEdit<'_>,
) {
    let hook = async {
        if let Some(request) = capability.hooks().request {
            request.before_request(ctx, edit).await;
        }
    };
    catch_hook(hook, capability.name(), "before_request").await;
}

/// `capability`'s `before_tool`, through [`catch_hook`]: its
/// [`ToolGates`](capabilities_core::ToolGates)' when named, else
/// [`ToolGate::Proceed`] (abstain). `None` is a panic.
pub(super) async fn before_tool(
    capability: &dyn Capability,
    ctx: &CapabilityContext,
    name: &str,
    read_only: bool,
    args: &mut Value,
) -> Option<ToolGate> {
    let hook = async {
        match capability.hooks().gates {
            Some(gates) => gates.before_tool(ctx, name, read_only, args).await,
            None => ToolGate::Proceed,
        }
    };
    catch_hook(hook, capability.name(), "before_tool").await
}

/// `capability`'s `before_tool_interactive`, as [`before_tool`] asks it.
pub(super) async fn before_tool_interactive(
    capability: &dyn Capability,
    ctx: &CapabilityContext,
    name: &str,
    read_only: bool,
    args: &mut Value,
) -> Option<ToolGate> {
    let hook = async {
        match capability.hooks().gates {
            Some(gates) => {
                gates
                    .before_tool_interactive(ctx, name, read_only, args)
                    .await
            }
            None => ToolGate::Proceed,
        }
    };
    catch_hook(hook, capability.name(), "before_tool_interactive").await
}

/// `capability`'s `before_tool_egress`, as [`before_tool`] asks it.
pub(super) async fn before_tool_egress(
    capability: &dyn Capability,
    ctx: &CapabilityContext,
    name: &str,
    read_only: bool,
    args: &mut Value,
) -> Option<ToolGate> {
    let hook = async {
        match capability.hooks().gates {
            Some(gates) => gates.before_tool_egress(ctx, name, read_only, args).await,
            None => ToolGate::Proceed,
        }
    };
    catch_hook(hook, capability.name(), "before_tool_egress").await
}

/// `capability`'s `tool_hooks_skip`, as [`before_tool`] asks it; `false` when
/// `hooks()` names no gates.
pub(super) async fn tool_hooks_skip(
    capability: &dyn Capability,
    ctx: &CapabilityContext,
    from: &str,
    to: &str,
) -> Option<bool> {
    let hook = async {
        match capability.hooks().gates {
            Some(gates) => gates.tool_hooks_skip(ctx, from, to).await,
            None => false,
        }
    };
    catch_hook(hook, capability.name(), "tool_hooks_skip").await
}

/// `capability`'s `after_tool`, through [`catch_hook`]: its
/// [`ToolResultHooks`](capabilities_core::ToolResultHooks)' when named, else
/// the result is left as it is.
pub(super) async fn after_tool(
    capability: &dyn Capability,
    ctx: &CapabilityContext,
    name: &str,
    args: &Value,
    result: &mut String,
) {
    let hook = async {
        if let Some(results) = capability.hooks().results {
            results.after_tool(ctx, name, args, result).await;
        }
    };
    catch_hook(hook, capability.name(), "after_tool").await;
}

/// `capability`'s `before_finish`, through [`catch_hook`]: its
/// [`FinishHooks`](capabilities_core::FinishHooks)' when named, else
/// [`OutputVerdict::Accept`]. `None` is a panic.
pub(super) async fn before_finish(
    capability: &dyn Capability,
    ctx: &CapabilityContext,
    output: &str,
) -> Option<OutputVerdict> {
    let hook = async {
        match capability.hooks().finish {
            Some(finish) => finish.before_finish(ctx, output).await,
            None => OutputVerdict::Accept,
        }
    };
    catch_hook(hook, capability.name(), "before_finish").await
}

/// `capability`'s `after_finish`, as [`before_finish`] asks it.
pub(super) async fn after_finish(
    capability: &dyn Capability,
    ctx: &CapabilityContext,
    answer: &mut String,
) {
    let hook = async {
        if let Some(finish) = capability.hooks().finish {
            finish.after_finish(ctx, answer).await;
        }
    };
    catch_hook(hook, capability.name(), "after_finish").await;
}

/// `capability`'s `finish_note`, as [`before_finish`] asks it.
pub(super) async fn finish_note(
    capability: &dyn Capability,
    ctx: &CapabilityContext,
    answer: &str,
) -> Option<Option<String>> {
    let hook = async {
        match capability.hooks().finish {
            Some(finish) => finish.finish_note(ctx, answer).await,
            None => None,
        }
    };
    catch_hook(hook, capability.name(), "finish_note").await
}

/// `capability`'s `run_slash`, as [`static_slash_commands`] asks it, through
/// [`catch_hook`]. `None` is a panic.
pub(super) async fn run_slash(
    capability: &dyn Capability,
    verb: &str,
    arg: &str,
    ctx: &CapabilityContext,
) -> Option<SlashOutcome> {
    let hook = async {
        match capability.hooks().slash {
            Some(slash) => slash.run_slash(verb, arg, ctx).await,
            None => SlashOutcome::Unhandled,
        }
    };
    // The logged hook label of the "capability hook panicked" line: kept
    // stable, so it stays the name it had before the method's rename.
    catch_hook(hook, capability.name(), "handle_slash").await
}

/// `capability`'s `reset_session`: its [`Lifecycle`](capabilities_core::Lifecycle)'s
/// when [`Capability::hooks`] names one, else nothing. Unguarded: the caller
/// holds it to its deadline and catches its panic.
pub(super) async fn reset_session(capability: &dyn Capability, source: SessionSource) {
    if let Some(lifecycle) = capability.hooks().lifecycle {
        lifecycle.reset_session(source).await;
    }
}

/// `capability`'s `shutdown`, as [`reset_session`] asks it.
pub(super) async fn shutdown(capability: &dyn Capability, reason: SessionEndReason) {
    if let Some(lifecycle) = capability.hooks().lifecycle {
        lifecycle.shutdown(reason).await;
    }
}
