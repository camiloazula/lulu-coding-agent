use capabilities_core::{history, CapabilityContext, RequestEdit, ToolIdentity};
use model::{CompletionRequest, Part, Role, ToolChoice};

use crate::bundle::effort::Ceiling;

use super::sent_parts::{Added, Parts, Unscrubbed};
use super::shed_report::ShedReport;
use super::{
    append_transient_user_context, fold_system_suffix, post_hook_request_tokens,
    request_floor_tokens, shed_for_send, swap_transient_user_context,
    validate_and_repair_request_working_copy, work_done,
};
use crate::run::close::{Ending, FailedAt, JournalLine};
use crate::run::open::open_run::OpenRun;
use crate::run::tools::tool_dispatch::{resolve_tool_name, tool_label};
use crate::run::{Deps, RunError, RunnerCore, PROACTIVE_KEEP_RECENT};

/// Why no request was built.
pub(in crate::run) enum RequestBuildAbort {
    /// Refused for its size, but the saved conversation is the larger part
    /// of the request: compact it and build again before refusing.
    CompactFirst,
    /// The request cannot be sent, and the run ends on this.
    Failed(Ending),
}

/// What a request means to do about reasoning for a session in `state`
/// (see [`crate::bundle::effort::request_reasoning`]): the engine's profile says
/// whether thinking can be turned off on its own.
fn reasoning_for<D: Deps>(
    runner: &RunnerCore<D>,
    plan: &capabilities_core::budget::WindowPlan,
    state: &capabilities_core::SessionState,
    ceiling: Ceiling,
    max_tokens: Option<u32>,
) -> Option<model::Reasoning> {
    let profile = runner.model.engine_profile();
    // The thinking allowance goes through the engine's cap where the
    // profile records one, and is nothing to send where the plan leaves
    // none; elsewhere the effort level is what the engine is asked for,
    // `max_tokens` bounds the thinking, and the client-side cut-off
    // (`thinking_guard`) is only a fallback where nothing on the request
    // controls it. With `max_tokens` known (near the window's end it
    // shrinks) the cap stays under it, and gives way to the effort where
    // no room is left. An engine that honours the effort hint as well
    // gets the level beside the cap. The `ceiling` is how far this turn
    // has lowered the reasoning (a stop for thinking too long).
    let allowance = match max_tokens {
        Some(max) => plan.reasoning_allowance.min(plan.thinking_room(max)),
        None => plan.reasoning_allowance,
    };
    let limit = (profile.thinking.token_limit.value() == Some(true) && allowance > 0).then_some(
        crate::bundle::effort::Cap {
            tokens: allowance,
            with_level: profile.thinking.effort.value() == Some(true),
        },
    );
    crate::bundle::effort::request_reasoning(
        runner.effort.as_ref(),
        runner.thinking.as_ref(),
        profile.thinking.has_off_switch(),
        limit,
        state,
        ceiling,
    )
}

/// Build this iteration's request in steps: shed the history to fit, refuse
/// what no shedding can fit, assemble the working copy the capabilities edit,
/// check it, forget a memory limit no request could pass, count exactly near
/// the limits, shed the request to fit, and seal it.
pub(in crate::run) async fn build_iteration_request<D: Deps>(
    run: &mut OpenRun<'_, D>,
    ceiling: Ceiling,
    gathering_stopped: bool,
) -> Result<(CompletionRequest, Parts), RequestBuildAbort> {
    let mut build = RequestBuild::new(run, ceiling, gathering_stopped);
    build.shed_history_to_fit();
    build.refuse_unservable().await?;
    let mut copy = build.assemble_working_copy().await;
    validate_working_copy(&mut copy.messages)?;
    build.drop_small_memory_limit(&copy);
    build.count_exactly_near_limits(&copy).await;
    let needed = build.shed_request_to_fit(&mut copy)?;
    Ok(build.seal_request(copy, needed).await)
}

/// A request being built: the run it is for, what the build reads of the
/// moment it began, and what it carries from one step to the next.
///
/// Every size the steps measure is the estimate corrected by what the server
/// last reported (`RequestCount`). The ratio was learned on a whole request
/// as sent, so the post-hook checks act on real tokens; the pre-hook checks
/// size history without the context the capabilities inject later, so they
/// undercount by about that context, as before.
struct RequestBuild<'build, 'run, D> {
    run: &'build mut OpenRun<'run, D>,
    /// The hook context of the moment the build began.
    context: Option<CapabilityContext>,
    model_name: String,
    /// How far this turn has lowered the reasoning.
    ceiling: Ceiling,
    gathering_stopped: bool,
    /// What the window allows: made again when a learned memory limit is
    /// forgotten (`drop_small_memory_limit`).
    window_plan: capabilities_core::budget::WindowPlan,
    /// What was shed to fit, for the trace: measured before the first cut
    /// and after the last, of the history and then of the request.
    shed_report: ShedReport,
}

/// The request's messages and tools as a working copy, with what was added
/// to them and by whom, the work-done ledger they carry and the reasoning
/// asked for before `max_tokens` was known.
struct WorkingCopy {
    messages: Vec<model::Message>,
    tools: Vec<model::ToolDef>,
    reasoning: Option<model::Reasoning>,
    /// The run's own system prompt, as the hooks left it, before their
    /// blocks are folded into it.
    base: std::sync::Arc<str>,
    added: Added,
    ledger: Option<String>,
}

impl<'build, 'run, D: Deps> RequestBuild<'build, 'run, D> {
    fn new(run: &'build mut OpenRun<'run, D>, ceiling: Ceiling, gathering_stopped: bool) -> Self {
        let window_plan = capabilities_core::budget::effective_plan(run.runner.model.as_ref());
        let model_name = run.runner.model.name().to_string();
        let context = run.hook_ctx();
        Self {
            run,
            context,
            model_name,
            ceiling,
            gathering_stopped,
            window_plan,
            shed_report: ShedReport::default(),
        }
    }

    /// `estimate` corrected by what the server last reported.
    fn counted(&self, estimate: usize) -> usize {
        self.run
            .state
            .sent
            .request_count
            .count(&self.model_name, estimate)
    }

    fn session_state(&self) -> Option<&capabilities_core::SessionState> {
        self.context.as_ref().map(|ctx| &ctx.session.state)
    }

    /// Reasoning effort for this request: the level the session holds now,
    /// so a change mid-turn reaches the very next request. With no session
    /// (a generic runner) the configured default applies.
    fn reasoning(&self, max_tokens: Option<u32>) -> Option<model::Reasoning> {
        let fresh = capabilities_core::SessionState::default();
        reasoning_for(
            self.run.runner,
            &self.window_plan,
            self.session_state().unwrap_or(&fresh),
            self.ceiling,
            max_tokens,
        )
    }

    /// Before refusing for size, compaction of the saved conversation may
    /// make room, once, when that conversation is the larger part.
    fn compact_first(&self) -> bool {
        self.run.state.in_turn_pass.is_open()
            && self.run.history.carried_is_larger()
            && self
                .context
                .as_ref()
                .is_some_and(super::in_turn_compaction::available)
    }

    /// A request `needed` tokens in size does not fit: compact first where
    /// that may make room, else end the run on the context being full.
    fn refuse_for_size(&self, needed: usize, journal: Option<JournalLine>) -> RequestBuildAbort {
        if self.compact_first() {
            return RequestBuildAbort::CompactFirst;
        }
        let message = context_full(
            needed,
            self.window_plan,
            &self.run.runner.model.limits(),
            self.run.state.in_turn_pass.refusal_words(),
        );
        RequestBuildAbort::Failed(Ending::Failed {
            error: RunError::Budget(message),
            at: FailedAt::Request,
            journal,
        })
    }

    /// Keep this subagent turn under its context window. A deep
    /// investigation accumulates tool results that are re-sent every
    /// iteration; shed the oldest bodies (stubbed, tool-call pairing
    /// preserved) once the request estimate crosses the budget, so the
    /// turn can't blow the window mid-run. `keep` shrinks each pass so
    /// an already-oversized history is driven down rather than looping.
    /// What misleads goes first (failures, superseded reads: `poison`),
    /// then the oldest bodies.
    fn shed_history_to_fit(&mut self) {
        let runner = self.run.runner;
        let resolve = |name: &str| ToolIdentity::parse(resolve_tool_name(runner, name));
        let label = |name: &str, args: &serde_json::Value| tool_label(runner, name, args).text();
        let mut keep = PROACTIVE_KEEP_RECENT;
        loop {
            let messages = self.run.history.to_vec();
            let size = self.counted(model::estimate::request_tokens_with_tools_cost(
                &runner.system_prompt,
                &messages,
                self.run.tools.tokens,
            ));
            let memory = &mut self.run.state.seen_calls;
            if size <= self.window_plan.proactive {
                self.shed_report
                    .after(size, &messages, &mut memory.shed_said, &label);
                break;
            }
            self.shed_report.before(size, &messages);
            if self.run.history.shed_tail_poisoned(&resolve) {
                continue;
            }
            // The stubs invite a re-run, once: the guards forget the call
            // the first time its result is shed (`SeenCalls::on_shed`).
            let shed = self
                .run
                .history
                .shed_tail_tool_results(keep, &mut |shed| memory.on_shed(shed));
            if shed.is_empty() {
                self.shed_report
                    .after(size, &messages, &mut memory.shed_said, &label);
                break;
            }
            keep = keep.saturating_sub(1);
        }
    }

    /// Floor: if even after shedding every stale tool-result body the
    /// request still exceeds the *hard* window, the model cannot
    /// service it. Calling anyway makes a weak model thrash — it
    /// re-reads the very files whose results we just stubbed, blows
    /// the budget again, and eventually gives up with empty output
    /// (surfacing as the opaque "node produced no output"). Fail fast
    /// with an actionable message instead of spinning to nothing.
    async fn refuse_unservable(&mut self) -> Result<(), RequestBuildAbort> {
        if !self.window_plan.is_bounded() {
            return Ok(());
        }
        let runner = self.run.runner;
        let window_plan = self.window_plan;
        // Measured as the working copy can be sent: its shedding
        // (`shed_request_to_fit`) goes down to every body once there are
        // more than it keeps, and sheds none of a few, so they are shed
        // here the same way, the carried conversation's included.
        let messages = shed_for_send(self.run.history.to_vec());
        let estimate = model::estimate::request_tokens_with_tools_cost(
            &runner.system_prompt,
            &messages,
            self.run.tools.tokens,
        );
        let mut needed = self.counted(estimate);
        // Close to the limit, the engine's own count decides.
        if needed > window_plan.hard_input && window_plan.near(needed, window_plan.hard_input) {
            if let Some(exact) = super::exact_count::exact_count(
                runner.model.as_ref(),
                &self.run.state.sent.request_count,
                CompletionRequest {
                    messages: shed_for_send(
                        self.run.history.request_messages(&runner.system_prompt),
                    ),
                    tools: self.run.tools.defs.clone(),
                    reasoning: self.reasoning(None),
                    max_tokens: None,
                    tool_choice: ToolChoice::Auto,
                },
                estimate,
                self.session_state(),
            )
            .await
            {
                needed = exact;
            }
        }
        // A limit learned from a refusal for memory is left to the
        // check after assembly, which measures the request as sent
        // against the smallest it could become.
        if needed > window_plan.hard_input
            && binding_memory_limit(window_plan, &runner.model.limits()).is_none()
        {
            return Err(self.refuse_for_size(needed, None));
        }
        Ok(())
    }

    /// Build this request's messages + tool list as a WORKING COPY, then
    /// let each capability's `before_request` edit it (compaction shed,
    /// per-turn prompt injection, tool filtering). Durable history is
    /// never touched, so the prefix/tail contract and tool-call/result
    /// pairing both hold.
    async fn assemble_working_copy(&mut self) -> WorkingCopy {
        let runner = self.run.runner;
        let mut messages = self.run.history.request_messages(&runner.system_prompt);
        // What was added to the request, and by whom, for the trace.
        let mut added = Added::default();
        let ledger = self.run.state.seen_calls.ledger.render();
        if let Some(ledger) = &ledger {
            append_transient_user_context(&mut messages, &work_done(ledger));
        }
        let mut tools = self.run.tools.defs.clone();
        let reasoning = self.reasoning(None);
        // A revert since the last answer goes at the end of this request; it
        // is forgotten once the model has answered (`process_iteration`).
        let mut system_suffix = String::new();
        if let Some(ctx) = &self.context {
            let mut edit = RequestEdit {
                messages: &mut messages,
                system_suffix: &mut system_suffix,
                tool_defs: &mut tools,
            };
            if let Some(note) = crate::conversation::revert_note::pending(&ctx.session.state) {
                edit.append_tail_context(&note);
                added.tail_from(crate::conversation::sent::Source::RevertNote, &note);
            }
            runner
                .capabilities
                .before_request(ctx, &mut edit, &mut added)
                .await;
        }
        let base = first_system_text(&messages);
        if !system_suffix.is_empty() {
            fold_system_suffix(&mut messages, &system_suffix);
        }
        // A streak of gathering calls with nothing new, once it reaches the
        // stop, takes the read/search tools off the request: a weak model is
        // not offered what it may no longer use.
        // Applied after the capabilities' edits, so none can restore them.
        // `bash` stays: it also runs builds and tests, and its inspection
        // calls are refused at dispatch.
        if self.gathering_stopped {
            tools.retain(|tool| {
                !ToolIdentity::parse(tool.name.as_str()).is_some_and(ToolIdentity::is_gathering)
            });
        }
        WorkingCopy {
            messages,
            tools,
            reasoning,
            base,
            added,
            ledger,
        }
    }

    /// A limit learned from a refusal for memory at or under the smallest
    /// this request could become would refuse it, and every one after it,
    /// before it is sent, so no larger one could succeed and forget it: it
    /// goes, and the request is sent for the server to answer.
    fn drop_small_memory_limit(&mut self, copy: &WorkingCopy) {
        let runner = self.run.runner;
        let floor = self.counted(request_floor_tokens(&copy.messages, &copy.tools));
        if let Some(limit) = binding_memory_limit(self.window_plan, &runner.model.limits())
            .filter(|limit| *limit <= floor)
        {
            tracing::warn!(
                limit,
                floor,
                "the learned memory limit is under the smallest request; forgetting it"
            );
            runner.model.memory_limit(None);
            self.window_plan = capabilities_core::budget::effective_plan(runner.model.as_ref());
        }
    }

    /// Close to the shed or the refusal threshold, the engine's own count
    /// of the request as assembled decides; it rebases the counter, so
    /// every check after it uses it.
    async fn count_exactly_near_limits(&mut self, copy: &WorkingCopy) {
        let window_plan = self.window_plan;
        let estimate = post_hook_request_tokens(&copy.messages, &copy.tools);
        let size = self.counted(estimate);
        if window_plan.near(size, window_plan.soft_input)
            || window_plan.near(size, window_plan.hard_input)
        {
            super::exact_count::exact_count(
                self.run.runner.model.as_ref(),
                &self.run.state.sent.request_count,
                CompletionRequest {
                    messages: copy.messages.clone(),
                    tools: copy.tools.clone(),
                    reasoning: copy.reasoning.clone(),
                    max_tokens: None,
                    tool_choice: ToolChoice::Auto,
                },
                estimate,
                self.session_state(),
            )
            .await;
        }
    }

    /// Shed the working copy to the soft limit, and refuse it over the hard
    /// one: its size in tokens once it fits. The working copy holds the
    /// carried conversation too, whose failures and superseded reads go
    /// first here as well.
    fn shed_request_to_fit(&mut self, copy: &mut WorkingCopy) -> Result<usize, RequestBuildAbort> {
        let runner = self.run.runner;
        let resolve = |name: &str| ToolIdentity::parse(resolve_tool_name(runner, name));
        let label = |name: &str, args: &serde_json::Value| tool_label(runner, name, args).text();
        let mut keep = PROACTIVE_KEEP_RECENT;
        loop {
            let size = self.counted(post_hook_request_tokens(&copy.messages, &copy.tools));
            let memory = &mut self.run.state.seen_calls;
            if size <= self.window_plan.soft_input {
                self.shed_report
                    .after(size, &copy.messages, &mut memory.shed_said, &label);
                break;
            }
            self.shed_report.before(size, &copy.messages);
            if crate::run::guards::poison::shed_poisoned(&mut copy.messages, &resolve) {
                continue;
            }
            let shed = capabilities_core::budget::shed_stale_tool_results(
                capabilities_core::budget::ToolResultShedTarget::RequestWorkingCopy(
                    &mut copy.messages,
                ),
                keep,
                // The model no longer has what these returned: the guards
                // forget the calls (once each).
                &mut |shed| memory.on_shed(shed),
            );
            if shed.is_empty() {
                self.shed_report
                    .after(size, &copy.messages, &mut memory.shed_said, &label);
                break;
            }
            // The ledger this request carries stops listing them.
            let now = memory.ledger.render();
            if let Some(old) = copy
                .ledger
                .as_deref()
                .filter(|old| Some(*old) != now.as_deref())
            {
                swap_transient_user_context(
                    &mut copy.messages,
                    &work_done(old),
                    now.as_deref().map(work_done).as_deref(),
                );
            }
            copy.ledger = now;
            keep = keep.saturating_sub(1);
        }
        let needed = self.counted(post_hook_request_tokens(&copy.messages, &copy.tools));
        if needed > self.window_plan.hard_input {
            return Err(self.refuse_for_size(
                needed,
                Some(JournalLine {
                    kind: history::HistoryKind::TurnErrored,
                    summary: "context full after request assembly".to_string(),
                }),
            ));
        }
        Ok(needed)
    }

    /// The request is final: what it was shed of is said, once (a build
    /// refused or aborted for a compaction says nothing), its secrets are
    /// redacted, and it takes its `max_tokens` and tool choice.
    async fn seal_request(
        mut self,
        copy: WorkingCopy,
        needed: usize,
    ) -> (CompletionRequest, Parts) {
        let shed_report = std::mem::take(&mut self.shed_report);
        if let Some(shed) = shed_report.event(self.run.state.iteration) {
            self.run.events.send(shed).await;
        }
        let WorkingCopy {
            mut messages,
            tools,
            reasoning,
            base,
            mut added,
            ledger,
        } = copy;
        added.ledger(ledger.as_deref());
        let unscrubbed = Unscrubbed::of(&messages);
        let redaction_hits = if let Some(context) = &self.context {
            redaction::scrub_messages_for_session(&mut messages, &context.session.state)
        } else {
            redaction::scrub_messages(&mut messages)
        };
        if redaction_hits > 0 {
            tracing::debug!(
                pattern_kinds = redaction_hits,
                "redacted secrets from outgoing request"
            );
        }

        let reasoning_on = reasoning.as_ref().is_some_and(model::Reasoning::is_on);
        // What the window has room for: the whole reply, or less near its
        // end (`WindowPlan::max_tokens_for`).
        let max_tokens = self.window_plan.max_tokens_for(needed, reasoning_on);
        // A thinking cap is held under it.
        let reasoning = self.reasoning(Some(max_tokens));
        let parts = Parts::of(&base, added, &unscrubbed, &messages);
        let request = CompletionRequest {
            messages,
            tools,
            reasoning,
            max_tokens: Some(max_tokens),
            // `Required` for one request after an empty terminal turn, else
            // `Auto`. `take` resets to `Auto` so the force never persists.
            // Never forced once gathering is stopped: the tools
            // left are writes, and the answer is the step the model owes.
            tool_choice: match std::mem::take(&mut self.run.state.request.tool_choice) {
                ToolChoice::Required if self.gathering_stopped => ToolChoice::Auto,
                choice => choice,
            },
        };
        (request, parts)
    }
}

/// Check the working copy the hooks left, and repair what can be: a copy
/// that cannot be repaired ends the run.
fn validate_working_copy(messages: &mut Vec<model::Message>) -> Result<(), RequestBuildAbort> {
    match validate_and_repair_request_working_copy(messages) {
        Ok(repair) if repair.changed() => {
            tracing::warn!(
                dropped_tool_calls = repair.dropped_tool_calls,
                dropped_tool_results = repair.dropped_tool_results,
                dropped_empty_messages = repair.dropped_empty_messages,
                "repaired invalid before_request working copy"
            );
        }
        Ok(_) => {}
        Err(reason) => {
            let err = RunError::Capability(format!(
                "before_request hooks produced an invalid request: {reason}"
            ));
            return Err(RequestBuildAbort::Failed(Ending::failed(
                err,
                FailedAt::Request,
            )));
        }
    }
    Ok(())
}

/// The text of a request's leading system message: empty when it has none.
fn first_system_text(messages: &[model::Message]) -> std::sync::Arc<str> {
    messages
        .first()
        .filter(|first| first.role == Role::System)
        .and_then(|first| {
            first.parts.iter().find_map(|part| match part {
                Part::Text { content } => Some(content.clone()),
                _ => None,
            })
        })
        .unwrap_or_else(|| std::sync::Arc::from(""))
}

/// Why a request is refused for size, and what makes room: the person can
/// shrink the conversation or give the model a bigger window. A limit
/// learned from the server running out of memory is named when it is what
/// binds: raising the window would not help, setting it drops that limit.
/// After an in-turn compaction ran, the refusal says what became of it
/// (`pass`, from `InTurnPass::refusal_words`) and leads with the other ways
/// out.
fn context_full(
    needed: usize,
    plan: capabilities_core::budget::WindowPlan,
    limits: &model::ModelLimits,
    pass: Option<&str>,
) -> String {
    let (tried, run) = pass_words(pass);
    if let Some(learned) = binding_memory_limit(plan, limits) {
        return format!(
            "context full: this request needs ~{needed} tokens, over the ~{learned} lulu keeps \
             requests under since the server ran out of memory.{tried} {run}, or set \
             context_window from /model settings, which drops that limit."
        );
    }
    format!(
        "context full: this request needs ~{needed} tokens, which leaves too little of the \
         {window}-token window for an answer.{tried} {run}, or raise context_window from \
         /model settings.",
        window = plan.window
    )
}

/// The input limit learned from the server running out of memory, where it
/// is what bounds the request rather than the window.
fn binding_memory_limit(
    plan: capabilities_core::budget::WindowPlan,
    limits: &model::ModelLimits,
) -> Option<usize> {
    limits
        .input
        .filter(|input| {
            input.source == model::LimitSource::Memory && plan.hard_input >= input.tokens
        })
        .map(|input| input.tokens)
}

/// What a refusal adds once a pass ran, and how its way out starts: after a
/// pass, a new conversation comes first, since compacting is what was just
/// tried.
fn pass_words(pass: Option<&str>) -> (String, &'static str) {
    match pass {
        Some(words) => (
            format!(" {words}"),
            "Run /clear for a new conversation, run /compact",
        ),
        None => (String::new(), "Run /compact"),
    }
}

/// The turn's end when the server refuses a request as too large after the
/// in-turn compaction ran (`pass`, from `InTurnPass::refusal_words`): the
/// words of [`context_full`], for a request whose size the server did not
/// say.
pub(in crate::run) fn overflow_after_pass(pass: &str) -> String {
    let (tried, run) = pass_words(Some(pass));
    format!(
        "context full: the server refused this request as too large for its context \
         window.{tried} {run}, or raise context_window from /model settings."
    )
}

#[cfg(test)]
mod tests {
    use model::{Limit, LimitSource, ModelLimits};

    use super::*;

    fn plan(limits: &ModelLimits) -> capabilities_core::budget::WindowPlan {
        capabilities_core::budget::WindowPlan::compute(limits, &model::EngineProfile::UNKNOWN)
    }

    /// Both refusals carry what became of a pass that ran, and lead with the
    /// other ways out; with no pass they read as before. Each compared whole.
    #[test]
    fn a_refusal_names_the_pass_that_ran() {
        let tried = crate::present::COMPACTION_TRIED;
        let window = ModelLimits {
            window: Some(Limit::new(16_384, LimitSource::Configured)),
            ..ModelLimits::default()
        };
        assert_eq!(
            context_full(20_000, plan(&window), &window, None),
            "context full: this request needs ~20000 tokens, which leaves too little of the \
             16384-token window for an answer. Run /compact, or raise context_window from \
             /model settings."
        );
        assert_eq!(
            context_full(20_000, plan(&window), &window, Some(tried)),
            format!(
                "context full: this request needs ~20000 tokens, which leaves too little of \
                 the 16384-token window for an answer. {tried} Run /clear for a new \
                 conversation, run /compact, or raise context_window from /model settings."
            )
        );

        // A limit learned from the server running out of memory binds.
        let learned = ModelLimits {
            input: Some(Limit::new(1_000, LimitSource::Memory)),
            ..window
        };
        assert_eq!(
            context_full(20_000, plan(&learned), &learned, Some(tried)),
            format!(
                "context full: this request needs ~20000 tokens, over the ~1000 lulu keeps \
                 requests under since the server ran out of memory. {tried} Run /clear for a \
                 new conversation, run /compact, or set context_window from /model settings, \
                 which drops that limit."
            )
        );

        assert_eq!(
            overflow_after_pass(tried),
            format!(
                "context full: the server refused this request as too large for its context \
                 window. {tried} Run /clear for a new conversation, run /compact, or raise \
                 context_window from /model settings."
            )
        );
    }
}
