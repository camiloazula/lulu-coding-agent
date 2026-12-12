//! The one seam through which every capability hook is fired.
//!
//! [`CapabilitySet`] owns the loaded capabilities in registration order and
//! exposes one method per hook. Each method carries that hook's dispatch
//! policy (order, how verdicts combine, what a panic means, concurrency and
//! deadlines), so no caller iterates capabilities itself. The same rules are
//! documented on [`capabilities_core::Capability`].

use std::{fmt, future::Future, sync::Arc, time::Duration};

use capabilities_core::plugin_wire::{SessionEndReason, SessionSource};
use capabilities_core::{
    Capability, CapabilityContext, LiveSetting, OutputVerdict, RequestEdit, SlashCmd,
    SlashCommandSpec, SlashOutcome, StatusRow, ToolGate,
};

/// Deadline each capability gets for [`Capability::reset_session`] and
/// [`Capability::shutdown`]. A hook that overruns it is cancelled and logged,
/// so one broken capability cannot wedge a session boundary or process exit.
pub const CAPABILITY_LIFECYCLE_TIMEOUT: Duration = Duration::from_secs(20);

/// The loaded capabilities, in registration order, with one dispatch method
/// per hook. Cloning shares the same allocation.
#[derive(Clone, Default)]
pub struct CapabilitySet {
    caps: Arc<[Arc<dyn Capability>]>,
}

impl From<Vec<Arc<dyn Capability>>> for CapabilitySet {
    fn from(caps: Vec<Arc<dyn Capability>>) -> Self {
        Self {
            caps: Arc::from(caps.into_boxed_slice()),
        }
    }
}

impl fmt::Debug for CapabilitySet {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.caps.iter().map(|cap| cap.name()))
            .finish()
    }
}

/// Why a turn could not start: the first capability whose
/// [`Capability::before_turn`] failed or panicked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BeforeTurnAbort {
    pub(crate) capability: String,
    pub(crate) reason: String,
}

/// A rejected final answer: the first capability whose
/// [`Capability::before_finish`] answered `Retry`, and the feedback it sends
/// the model, which reads it in lulu's frame (`FinishVeto::message`). The
/// run's own check of a rewrite sends one too, named
/// [`super::RUN_LOOP_NAME`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FinishVeto {
    pub(crate) capability: String,
    pub(crate) feedback: String,
}

/// The call the gates judge: the tool's name, whether it only reads, and the
/// arguments, which a pure gate may rewrite.
pub(crate) struct GateCall<'a> {
    pub(crate) name: &'a str,
    pub(crate) read_only: bool,
    pub(crate) args: &'a mut serde_json::Value,
}

/// The combined verdict of the three tool-gate phases.
#[derive(Debug)]
pub(crate) enum GateOutcome {
    Allowed,
    /// A gate refused the call.
    Denied {
        /// The reason the model reads.
        reason: String,
        /// What a guard found in the call where the refusal came with
        /// findings ([`ToolGate::Deny`]'s `risks`); empty for every other
        /// refusal.
        risks: Vec<model::RiskFinding>,
        /// The guard of lulu's own that refused, when one did
        /// ([`ToolGate::hold`]): the call ends held, not failed.
        held: Option<crate::Held>,
    },
    /// The call's arguments do not decode into the tool's argument type, so
    /// the call cannot run: the decode error, which the model reads as the
    /// tool's own result. No approval question was asked about it. It is not
    /// a gate's refusal, so it is not counted as one.
    Undecodable(String),
    /// A gate needs a decision this run cannot obtain: the call must not run,
    /// and the run ends with it deferred to the caller.
    Deferred(Vec<model::RiskFinding>),
}

/// The capability that owns a slash verb, and the verb's canonical name (not
/// the alias the user typed).
#[derive(Clone)]
pub(crate) struct SlashTarget {
    pub(crate) capability: Arc<dyn Capability>,
    pub(crate) name: String,
}

impl fmt::Debug for SlashTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SlashTarget")
            .field("capability", &self.capability.name())
            .field("name", &self.name)
            .finish()
    }
}

/// The combined [`Capability::tools_generation`] of `caps`, in order.
pub(crate) fn tools_generation_of(caps: &[Arc<dyn Capability>]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for cap in caps {
        cap.name().hash(&mut hasher);
        cap.tools_generation().hash(&mut hasher);
    }
    hasher.finish()
}

impl CapabilitySet {
    #[must_use]
    pub fn len(&self) -> usize {
        self.caps.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.caps.is_empty()
    }

    /// Raw view for bundle assembly (singleton-resource checks and
    /// discovery reuse) inside this crate. Hook dispatch must go through the
    /// methods on this type, never through this slice.
    pub(crate) fn as_slice(&self) -> &[Arc<dyn Capability>] {
        &self.caps
    }

    /// One value for the whole set's tools: it differs whenever any
    /// capability's [`Capability::tools_generation`] does. Read before the
    /// tools are collected, it tells later whether the collection is stale.
    pub(crate) fn tools_generation(&self) -> u64 {
        tools_generation_of(&self.caps)
    }

    /// [`Capability::before_turn`] in registration order. The first `Err` or
    /// panic stops the walk: later capabilities are not started and the turn
    /// aborts. Teardown of every capability still happens via `after_turn`.
    pub(crate) async fn before_turn(&self, ctx: &CapabilityContext) -> Result<(), BeforeTurnAbort> {
        for cap in self.caps.iter() {
            let reason = match catch_hook(cap.before_turn(ctx), cap.name(), "before_turn").await {
                Some(Ok(())) => continue,
                Some(Err(reason)) => reason,
                None => "hook panicked".to_string(),
            };
            return Err(BeforeTurnAbort {
                capability: cap.name().to_string(),
                reason,
            });
        }
        Ok(())
    }

    /// [`Capability::before_request`] as an ordered pipeline: every
    /// capability edits the same working copy in registration order, so a
    /// later capability sees an earlier one's edits. A panic is a no-op.
    /// What each capability added to the system prompt and to the request's
    /// end is noted in `added` under its name: the edit does not know who
    /// calls it, and a capability may write the suffix itself, so what
    /// changed while it ran is its own. A caller that keeps nothing (the
    /// preview) passes a throwaway; the hook order is this loop's alone.
    pub(crate) async fn before_request(
        &self,
        ctx: &CapabilityContext,
        edit: &mut RequestEdit<'_>,
        added: &mut super::sent::Added,
    ) {
        for cap in self.caps.iter() {
            let before = super::sent::Mark::of(edit);
            catch_hook(cap.before_request(ctx, edit), cap.name(), "before_request").await;
            added.note(cap.name(), &before, edit);
        }
    }

    /// The three tool-gate phases, in control-flow order: every capability's
    /// pure [`Capability::before_tool`], then every
    /// [`Capability::before_tool_interactive`], then every
    /// [`Capability::before_tool_egress`]. Within and across phases the first
    /// `Deny` or `Defer` wins and stops the walk. `Allow` authorizes;
    /// `Proceed` abstains. A panic in a gate hook is a `Deny`: a gate that
    /// failed has not cleared the call, and an abstention would let a
    /// read-only tool run past the permission gate that panicked. Egress runs
    /// only for a read-only call or an authorized writable one. If nobody adjudicated, a read-only tool
    /// runs and a writable tool is denied (fail-safe).
    ///
    /// Between the pure phase and the interactive one, [`Self::gate_announcing`]
    /// makes one more stop that is not a gate: whether the arguments the pure
    /// phase settled on decode into the tool's argument type. A call that does
    /// not ends [`GateOutcome::Undecodable`], so nobody is asked about it. This
    /// plain `gate` has no such check (a frontend's own shell run and revert
    /// build their arguments themselves).
    pub(crate) async fn gate(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        read_only: bool,
        args: &mut serde_json::Value,
    ) -> GateOutcome {
        self.gate_announcing(
            ctx,
            GateCall {
                name,
                read_only,
                args,
            },
            |_| std::future::ready(()),
            |_| Ok(()),
        )
        .await
    }

    /// [`Self::gate`], calling `rewritten` with the arguments the pure phase
    /// settled on when a gate changed them, before the interactive phase
    /// asks anyone: the run loop tells the frontend, so the step and the
    /// question show the arguments that would run.
    ///
    /// `decodes` says whether the arguments the pure phase settled on decode
    /// into the tool's argument type. When they do not the call cannot run
    /// whatever anyone answers, so it ends [`GateOutcome::Undecodable`] with
    /// the decode error, before the interactive phase: nobody is asked about
    /// it. It is a check on top of the gates, never instead of one: the pure
    /// gates (a plugin's among them, which may rewrite the arguments) have
    /// already judged the call, and the call does not run on this outcome. A
    /// caller's own `Deny` for the call keeps its reason.
    pub(crate) async fn gate_announcing<F, Fut, C>(
        &self,
        ctx: &CapabilityContext,
        call: GateCall<'_>,
        rewritten: F,
        decodes: C,
    ) -> GateOutcome
    where
        F: FnOnce(serde_json::Value) -> Fut,
        Fut: Future<Output = ()>,
        C: FnOnce(&serde_json::Value) -> Result<(), String>,
    {
        let GateCall {
            name,
            read_only,
            args,
        } = call;
        let mut authorized = false;

        // The pure phase. A gate may rewrite the arguments, and a gate that
        // ran before it judged the old ones, so when anything changed them the
        // whole phase runs once more on the new arguments, every capability
        // again. A change in that second pass denies the call: the arguments
        // that run are never ones a gate has not read in full.
        let written = args.clone();
        if let Some(stop) = self
            .before_tool_phase(ctx, name, read_only, args, &mut authorized)
            .await
        {
            return stop;
        }
        if *args != written {
            // What the first pass authorized, it authorized for the old
            // arguments: the second pass decides afresh.
            authorized = false;
            let settled = args.clone();
            if let Some(stop) = self
                .before_tool_phase(ctx, name, read_only, args, &mut authorized)
                .await
            {
                return stop;
            }
            if *args != settled {
                return GateOutcome::Denied {
                    reason:
                        "a before_tool gate changed this call's arguments again after they were \
                         rewritten, so no gate has judged the arguments that would run; \
                         the call was not run"
                            .to_string(),
                    risks: Vec::new(),
                    held: None,
                };
            }
            // The caller decided this call on the arguments it was shown (a
            // resumed run), and a gate changed them: what was decided is not
            // what would run.
            if matches!(
                ctx.call_decision,
                Some(model::Decision::Approve | model::Decision::ApproveWith { .. })
            ) {
                return GateOutcome::Denied {
                    reason:
                        "a before_tool gate rewrote the arguments of a call the caller approved, \
                         so the approval does not cover what would run; the call was not run. \
                         Approve it with the arguments to run instead"
                            .to_string(),
                    risks: Vec::new(),
                    held: None,
                };
            }
            rewritten(args.clone()).await;
        }

        if !matches!(ctx.call_decision, Some(model::Decision::Deny { .. })) {
            if let Err(why) = decodes(args) {
                return GateOutcome::Undecodable(why);
            }
        }

        for cap in self.caps.iter() {
            let gate = catch_hook(
                cap.before_tool_interactive(ctx, name, read_only, args),
                cap.name(),
                "before_tool_interactive",
            )
            .await
            .unwrap_or_else(|| gate_failed(cap.name(), "before_tool_interactive"));
            if let Some(stop) = apply_verdict(gate, &mut authorized) {
                return stop;
            }
        }

        if read_only || authorized {
            for cap in self.caps.iter() {
                let gate = catch_hook(
                    cap.before_tool_egress(ctx, name, read_only, args),
                    cap.name(),
                    "before_tool_egress",
                )
                .await
                .unwrap_or_else(|| gate_failed(cap.name(), "before_tool_egress"));
                if let Some(stop) = apply_verdict(gate, &mut authorized) {
                    return stop;
                }
            }
        }

        if authorized || read_only {
            GateOutcome::Allowed
        } else {
            GateOutcome::Denied {
                reason: "no approval gate authorized this writable tool (fail-safe deny)"
                    .to_string(),
                risks: Vec::new(),
                held: None,
            }
        }
    }

    /// One walk of every capability's pure [`Capability::before_tool`], in
    /// registration order. `Some` is the verdict that ends the call; `None`
    /// means every gate abstained or allowed.
    ///
    /// Two holds that each ask the model to read something first (the guide
    /// guard's and grounding's read-before-edit, [`crate::Held::asks_for_a_read`])
    /// are one refusal: the walk goes on past the first, and a later one of
    /// the other kind is added to it, so the model reads every read it owes
    /// at once and does not learn of the second after doing the first. A later
    /// refusal no read can lift (a permission rule, a protected path) wins
    /// over the wait; nothing else a later gate says changes it.
    async fn before_tool_phase(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        read_only: bool,
        args: &mut serde_json::Value,
        authorized: &mut bool,
    ) -> Option<GateOutcome> {
        let mut owed: Option<(String, Vec<model::RiskFinding>, crate::Held)> = None;
        for cap in self.caps.iter() {
            let gate = catch_hook(
                cap.before_tool(ctx, name, read_only, args),
                cap.name(),
                "before_tool",
            )
            .await
            .unwrap_or_else(|| gate_failed(cap.name(), "before_tool"));
            if let Some((reason, risks, held)) = owed.as_mut() {
                match gate {
                    ToolGate::Deny {
                        reason: more,
                        risks: more_risks,
                        held: Some(more_held),
                    } if more_held.asks_for_a_read() && !held.same_kind(more_held) => {
                        merge_reads(reason, held, more, more_held);
                        risks.extend(more_risks);
                    }
                    // Another wait of the kind already owed adds nothing.
                    ToolGate::Deny {
                        held: Some(more_held),
                        ..
                    } if more_held.asks_for_a_read() => {}
                    // A refusal that no read can lift (a permission rule, a
                    // protected path) wins over the wait for a read: reading
                    // would only lead the model to the same refusal.
                    deny @ ToolGate::Deny { .. } => return apply_verdict(deny, &mut false),
                    _ => {}
                }
                continue;
            }
            match gate {
                ToolGate::Deny {
                    reason,
                    risks,
                    held: Some(held),
                } if held.asks_for_a_read() => owed = Some((reason, risks, held)),
                gate => {
                    if let Some(stop) = apply_verdict(gate, authorized) {
                        return Some(stop);
                    }
                }
            }
        }
        owed.map(|(reason, risks, held)| GateOutcome::Denied {
            reason,
            risks,
            held: Some(held),
        })
    }

    /// [`Capability::after_tool`] in registration order; each capability sees
    /// the result as the previous one left it. A panic is a no-op.
    pub(crate) async fn after_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        args: &serde_json::Value,
        result: &mut String,
    ) {
        for cap in self.caps.iter() {
            catch_hook(
                cap.after_tool(ctx, name, args, result),
                cap.name(),
                "after_tool",
            )
            .await;
        }
    }

    /// [`Capability::before_finish`] in registration order. The first
    /// `Retry` wins and is returned with the name of the capability that
    /// answered it; later validators are not asked. A panic counts as
    /// `Accept`. `None` means accept.
    pub(crate) async fn before_finish(
        &self,
        ctx: &CapabilityContext,
        output: &str,
    ) -> Option<FinishVeto> {
        for cap in self.caps.iter() {
            let verdict = catch_hook(cap.before_finish(ctx, output), cap.name(), "before_finish")
                .await
                .unwrap_or(OutputVerdict::Accept);
            if let OutputVerdict::Retry(feedback) = verdict {
                return Some(FinishVeto {
                    capability: cap.name().to_string(),
                    feedback,
                });
            }
        }
        None
    }

    /// [`Capability::tool_hooks_skip`]: whether any capability has a tool hook
    /// that the call `from` meets and the call `to` would not. A panic counts
    /// as `true`: the call is left as the model made it.
    pub(crate) async fn tool_hooks_skip(
        &self,
        ctx: &CapabilityContext,
        from: &str,
        to: &str,
    ) -> bool {
        for cap in self.caps.iter() {
            if catch_hook(
                cap.tool_hooks_skip(ctx, from, to),
                cap.name(),
                "tool_hooks_skip",
            )
            .await
            .unwrap_or(true)
            {
                return true;
            }
        }
        false
    }

    /// [`Capability::after_finish`] in registration order; each capability
    /// sees the answer as the previous one left it. A panic is a no-op.
    pub(crate) async fn after_finish(&self, ctx: &CapabilityContext, answer: &mut String) {
        for cap in self.caps.iter() {
            catch_hook(cap.after_finish(ctx, answer), cap.name(), "after_finish").await;
        }
    }

    /// [`Capability::finish_note`] in registration order: the notes the
    /// capabilities add under `answer` (the answer after every
    /// `after_finish`), the empty ones left out. A panic is no note.
    pub(crate) async fn finish_notes(&self, ctx: &CapabilityContext, answer: &str) -> Vec<String> {
        let mut notes = Vec::new();
        for cap in self.caps.iter() {
            if let Some(Some(note)) =
                catch_hook(cap.finish_note(ctx, answer), cap.name(), "finish_note").await
            {
                if !note.trim().is_empty() {
                    notes.push(note);
                }
            }
        }
        notes
    }

    /// [`Capability::after_turn`] in REVERSE registration order, so teardown
    /// mirrors `before_turn`. Every capability runs even if a later one
    /// panicked. Exactly-once delivery is the caller's job (`AfterTurnGuard`).
    pub(crate) async fn after_turn(&self, ctx: &CapabilityContext, label: &'static str) {
        for cap in self.caps.iter().rev() {
            catch_hook(cap.after_turn(ctx), cap.name(), label).await;
        }
    }

    /// [`Capability::reset_session`] on every capability concurrently, each
    /// bounded by [`CAPABILITY_LIFECYCLE_TIMEOUT`]. A timeout cancels that
    /// hook; a timeout or panic is logged and the others still complete.
    /// `source` is what every capability is told opened the boundary.
    pub async fn reset_session(&self, source: SessionSource) {
        self.reset_session_with_timeout(source, CAPABILITY_LIFECYCLE_TIMEOUT)
            .await;
    }

    pub(crate) async fn reset_session_with_timeout(
        &self,
        source: SessionSource,
        timeout: Duration,
    ) {
        futures::future::join_all(self.caps.iter().cloned().map(|capability| async move {
            let name = capability.name();
            let reset = crate::panics::catch_async(capability.reset_session(source));
            match tokio::time::timeout(timeout, reset).await {
                Err(_) => tracing::warn!(
                    capability = name,
                    timeout_seconds = timeout.as_secs(),
                    "capability session reset timed out"
                ),
                Ok(Err(payload)) => tracing::warn!(
                    capability = name,
                    panic = %panic_message(payload.as_ref()),
                    "capability session reset panicked"
                ),
                Ok(Ok(())) => {}
            }
        }))
        .await;
    }

    /// [`Capability::shutdown`] on every capability concurrently, each bounded
    /// by [`CAPABILITY_LIFECYCLE_TIMEOUT`]. `boundary` names the boundary in the
    /// log and decides the reason every capability is told. A timeout cancels that hook; a timeout or panic is logged and the
    /// others still complete.
    pub async fn shutdown(&self, boundary: ShutdownBoundary) {
        self.shutdown_with_timeout(boundary, CAPABILITY_LIFECYCLE_TIMEOUT)
            .await;
    }

    pub(crate) async fn shutdown_with_timeout(
        &self,
        boundary: ShutdownBoundary,
        timeout: Duration,
    ) {
        shutdown_all(self.caps.iter().cloned(), boundary, timeout).await;
    }

    /// [`Self::shutdown`] for only the capabilities that `successor` does not
    /// share (by `Arc` identity): the ones a rebuild is retiring. A capability
    /// reused by the successor keeps running.
    pub async fn shutdown_retired(&self, successor: &Self, boundary: ShutdownBoundary) {
        let retired = self.caps.iter().filter(|capability| {
            !successor
                .caps
                .iter()
                .any(|next| Arc::ptr_eq(next, capability))
        });
        shutdown_all(retired.cloned(), boundary, CAPABILITY_LIFECYCLE_TIMEOUT).await;
    }

    /// The first loaded capability's [`Capability::working_set`]: the record
    /// of the files this session's tools wrote.
    #[must_use]
    pub fn working_set(&self) -> Option<Arc<dyn capabilities_core::WorkingSet>> {
        self.caps.iter().find_map(|cap| cap.working_set())
    }

    /// The first loaded capability's [`Capability::shell`]: the shell a frontend
    /// runs one command in.
    #[must_use]
    pub fn shell(&self) -> Option<Arc<dyn capabilities_core::Shell>> {
        self.caps.iter().find_map(|cap| cap.shell())
    }

    /// [`Capability::status_rows`] in registration order, concatenated. A
    /// panicking capability is logged and contributes no rows.
    #[must_use]
    pub fn status_rows(&self, ctx: &CapabilityContext) -> Vec<StatusRow> {
        self.caps
            .iter()
            .flat_map(|cap| {
                crate::panics::catch(|| cap.status_rows(ctx)).unwrap_or_else(|payload| {
                    tracing::warn!(
                        capability = cap.name(),
                        hook = "status_rows",
                        panic = %panic_message(payload.as_ref()),
                        "capability status hook panicked; dropping its rows"
                    );
                    Vec::new()
                })
            })
            .collect()
    }

    /// Every [`Capability::live_settings`] declaration, in registration
    /// order, keeping only the first of each name: that capability owns it.
    /// A capability whose listing panics is logged and declares nothing.
    #[must_use]
    pub fn live_settings(&self) -> Vec<LiveSetting> {
        let mut out: Vec<LiveSetting> = Vec::new();
        for cap in self.caps.iter() {
            let declared = crate::panics::catch(|| cap.live_settings()).unwrap_or_else(|payload| {
                tracing::warn!(
                    capability = cap.name(),
                    hook = "live_settings",
                    panic = %panic_message(payload.as_ref()),
                    "capability live-settings listing panicked; dropping its settings"
                );
                Vec::new()
            });
            for setting in declared {
                if out.iter().any(|known| known.name == setting.name) {
                    tracing::warn!(
                        capability = cap.name(),
                        setting = setting.name,
                        "live setting already declared by an earlier capability; ignoring"
                    );
                } else {
                    out.push(setting);
                }
            }
        }
        out
    }

    /// Route a slash verb to its one owner (see [`Self::slash_commands`] for
    /// the precedence) and run that capability's
    /// [`Capability::handle_slash`] under the canonical verb name. `Err`
    /// carries display text: no owner, an owner that answered `Unhandled`,
    /// or an owner that panicked (caught and logged).
    pub async fn handle_slash(
        &self,
        verb: &str,
        arg: &str,
        ctx: &CapabilityContext,
    ) -> Result<SlashOutcome, String> {
        let Some(target) = self.resolve_slash(verb, ctx) else {
            return Err(format!("Unknown command: /{verb}"));
        };
        let name = target.capability.name();
        let handled = catch_hook(
            target.capability.handle_slash(&target.name, arg, ctx),
            name,
            "handle_slash",
        )
        .await;
        match handled {
            None => Err(format!(
                "Capability '{name}' failed handling /{}",
                target.name
            )),
            Some(SlashOutcome::Unhandled) => Err(format!(
                "Capability '{name}' did not handle /{}",
                target.name
            )),
            Some(outcome) => Ok(outcome),
        }
    }

    /// Every capability-contributed slash command in routing precedence:
    /// static [`Capability::slash_commands`] of all capabilities in
    /// registration order, then [`Capability::dynamic_slash_commands`] in the
    /// same order. Duplicates are kept; the first entry is the one a verb
    /// routes to. The dynamic ones are the session in `ctx`'s. A capability
    /// whose listing panics is logged and lists nothing of that kind.
    #[must_use]
    pub fn slash_commands(&self, ctx: &CapabilityContext) -> Vec<SlashCommandSpec> {
        let mut out: Vec<SlashCommandSpec> = self
            .caps
            .iter()
            .flat_map(|cap| {
                static_slash_commands(cap.as_ref())
                    .iter()
                    .map(SlashCommandSpec::from)
            })
            .collect();
        out.extend(
            self.caps
                .iter()
                .flat_map(|cap| dynamic_slash_commands(cap.as_ref(), ctx)),
        );
        out
    }

    /// The single capability a slash verb routes to. A static verb on any
    /// capability beats every dynamic verb; within each kind the first
    /// capability in registration order wins. Matching is case-insensitive
    /// on name or alias; the target carries the canonical name. A panicking
    /// listing owns nothing, as in [`Self::slash_commands`].
    #[must_use]
    pub(crate) fn resolve_slash(&self, verb: &str, ctx: &CapabilityContext) -> Option<SlashTarget> {
        let static_hit = self.caps.iter().find_map(|cap| {
            static_slash_commands(cap.as_ref())
                .iter()
                .find(|command| command.matches(verb))
                .map(|command| SlashTarget {
                    capability: Arc::clone(cap),
                    name: command.name.to_string(),
                })
        });
        static_hit.or_else(|| {
            self.caps.iter().find_map(|cap| {
                dynamic_slash_commands(cap.as_ref(), ctx)
                    .into_iter()
                    .find(|command| command.matches(verb))
                    .map(|command| SlashTarget {
                        capability: Arc::clone(cap),
                        name: command.name,
                    })
            })
        })
    }
}

/// `cap`'s [`Capability::slash_commands`], or none if the call panics.
fn static_slash_commands(cap: &dyn Capability) -> &[SlashCmd] {
    crate::panics::catch(|| cap.slash_commands()).unwrap_or_else(|payload| {
        warn_listing_panic(cap, "slash_commands", payload.as_ref());
        &[]
    })
}

/// `cap`'s [`Capability::dynamic_slash_commands`], or none if the call
/// panics.
fn dynamic_slash_commands(cap: &dyn Capability, ctx: &CapabilityContext) -> Vec<SlashCommandSpec> {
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

/// Concurrent, bounded, panic-isolated [`Capability::shutdown`] over `caps`.
/// The one implementation of the shutdown policy; every shutdown entry point
/// on [`CapabilitySet`] funnels here.
async fn shutdown_all(
    caps: impl Iterator<Item = Arc<dyn Capability>>,
    boundary: ShutdownBoundary,
    timeout: Duration,
) {
    let reason = boundary.reason();
    let boundary = boundary.as_str();
    futures::future::join_all(caps.map(|capability| async move {
        let name = capability.name();
        let shutdown = crate::panics::catch_async(capability.shutdown(reason));
        match tokio::time::timeout(timeout, shutdown).await {
            Err(_) => tracing::warn!(
                capability = name,
                lifecycle.boundary = boundary,
                timeout_seconds = timeout.as_secs(),
                "capability shutdown timed out"
            ),
            Ok(Err(payload)) => tracing::warn!(
                capability = name,
                lifecycle.boundary = boundary,
                panic = %panic_message(payload.as_ref()),
                "capability shutdown panicked"
            ),
            Ok(Ok(())) => {}
        }
    }))
    .await;
}

/// Which boundary a [`CapabilitySet::shutdown`] closes: the words in the log,
/// and the [`SessionEndReason`] every capability is told.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShutdownBoundary {
    /// The agent's task ends (`agent shutdown`).
    AgentShutdown,
    /// A rebuild retires the capabilities its successor does not reuse
    /// (`bundle rebuild`).
    BundleRebuild,
    /// The agent ends while a rebuild's bundle was never adopted (`cancelled
    /// bundle build`). That bundle shares capabilities with the live one, so
    /// they are told the agent is shutting down, which it is.
    CancelledBuild,
    /// A frontend tears down a bundle it built and never ran (`startup
    /// cleanup`).
    StartupCleanup,
    /// A frontend tears down its bundle as it exits (`frontend cleanup`).
    FrontendCleanup,
    /// An aside's own bundle is done (`aside`).
    Aside,
}

impl ShutdownBoundary {
    /// The words the log names the boundary by.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AgentShutdown => "agent shutdown",
            Self::BundleRebuild => "bundle rebuild",
            Self::CancelledBuild => "cancelled bundle build",
            Self::StartupCleanup => "startup cleanup",
            Self::FrontendCleanup => "frontend cleanup",
            Self::Aside => "aside",
        }
    }

    /// What every capability's [`Capability::shutdown`] is told: only a
    /// rebuild that retires it is [`SessionEndReason::BundleRebuild`].
    #[must_use]
    pub const fn reason(self) -> SessionEndReason {
        match self {
            Self::BundleRebuild => SessionEndReason::BundleRebuild,
            Self::AgentShutdown
            | Self::CancelledBuild
            | Self::StartupCleanup
            | Self::FrontendCleanup
            | Self::Aside => SessionEndReason::AgentShutdown,
        }
    }
}

/// What a gate hook that panicked counts as: a refusal that says the gate
/// failed. A panic in a gate is never an abstention (`Proceed`), which would
/// let a read-only call run although the permission gate never judged it, and
/// is not an authorization either.
fn gate_failed(cap_name: &str, hook: &str) -> ToolGate {
    ToolGate::deny(format!(
        "the {cap_name} gate failed ({hook} panicked) and did not clear this call, \
         so it was not run"
    ))
}

/// Add the refusal `more` (of kind `more_held`) to the one the walk holds
/// (`reason`, `held`): one text, the guide's first, and the kind of the guide
/// hold when there is one, since its notice names what was not read.
fn merge_reads(reason: &mut String, held: &mut crate::Held, more: String, more_held: crate::Held) {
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
fn apply_verdict(gate: ToolGate, authorized: &mut bool) -> Option<GateOutcome> {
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
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) async fn catch_hook<T>(
    fut: impl Future<Output = T>,
    cap_name: &str,
    hook: &str,
) -> Option<T> {
    match crate::panics::catch_async(fut).await {
        Ok(v) => Some(v),
        Err(p) => {
            tracing::warn!(
                capability = cap_name,
                hook,
                panic = %panic_message(&*p),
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
