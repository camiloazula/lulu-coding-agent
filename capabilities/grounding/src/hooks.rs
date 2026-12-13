use std::path::{Path, PathBuf};

use async_trait::async_trait;
use capabilities_core::{
    budget::WindowPlan, classify_shell_line, history::shown_command, shell_cwd_now, Capability,
    CapabilityContext, FinishHooks, Hooks, Instruction, OutputVerdict, RequestEdit, RequestHooks,
    ShellLine, ShellLineKind, ShellScope, ToolGate, ToolGates, ToolIdentity, ToolResultHooks,
    TurnAbort, TurnHooks, WorkflowStep,
};
use model::StopReason;
use serde_json::Value;

use super::claims::{
    claimed_counts, claims_code_change, claims_success, claims_zero, discloses_unverified,
    verify_hints,
};
use super::claims_pass::{self, PassInput};
use super::cut_claims::cut_search_names;
use super::ledger::{Fingerprint, Observation, ReadCandidate, SearchHits, ShellEffect, ShellView};
use super::prose::{is_prose, snapshot};
use super::r11::{manifest_entry_keys, norm_at, r11_feedback, TurnEvidence};
use super::r12::{listed_folders, parse_not_found, r12_feedback, read_path, NotFound};
use super::read_claims::{r13_feedback, r13_stands};
use super::result_parse::{
    a_stage_failed, envelope_ok, is_running_job, job_end_command, parse_bash, parse_bash_output,
    parse_read_coverage, parse_search_files, parse_search_hits, parse_tool_response,
};
use super::shell_search::{names_pattern, shell_search_counts};
use super::shown::{
    key_at, note_shown, numbered_lines, numbered_search_file, places, printed_file,
    rebuild as rebuild_shown, repo_map_places, shown_in,
};
use super::spill_evidence::{read_excerpt_evidence, shell_output_evidence};
use super::{truncate, GroundingCapability, MAX_LISTED_READS, MAX_TARGET_LEN};

impl Capability for GroundingCapability {
    fn name(&self) -> &'static str {
        crate::ID
    }

    fn description(&self) -> &'static str {
        "Checks answers against what the tools saw"
    }

    fn group(&self) -> capabilities_core::CapabilityGroup {
        capabilities_core::CapabilityGroup::Core
    }

    fn locked(&self) -> bool {
        true
    }

    fn instructions(&self) -> Vec<Instruction> {
        // How to read what the inspect step produced comes after the tools
        // that produce it.
        let inspect = Instruction::lines(WorkflowStep::Inspect, include_str!("prompts/INSPECT.md"))
            .into_iter()
            .map(Instruction::last);
        let modify = Instruction::lines(WorkflowStep::Modify, include_str!("prompts/MODIFY.md"));
        let report = Instruction::lines(WorkflowStep::Report, include_str!("prompts/REPORT.md"));
        inspect.chain(modify).chain(report).collect()
    }

    fn hooks(&self) -> Hooks<'_> {
        Hooks {
            turn: Some(self),
            request: Some(self),
            gates: Some(self),
            results: Some(self),
            finish: Some(self),
            ..Hooks::none()
        }
    }
}

#[async_trait]
impl FinishHooks for GroundingCapability {
    /// R8, R9, R5, R6, R10-R14: gate the final answer against truncation,
    /// fabricated edits, unverified success claims and claims the tools do not
    /// back. R8 sends the answer back alone (a cut answer is not one to
    /// judge); every other rule that finds a problem adds it to one bounce
    /// (`one_bounce`), so that a model is not sent back once per problem.
    /// Bounded by the run loop's `FINISH_RETRY_LIMIT`.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    async fn before_finish(&self, ctx: &CapabilityContext, output: &str) -> OutputVerdict {
        // R8 — the previous generation was cut off; finishing now would accept a
        // half-written answer. Send it back to complete.
        if ctx.run.stop_reason == Some(StopReason::MaxTokens) {
            return OutputVerdict::Retry(
                "Your previous answer was cut off at the token limit — it is incomplete. \
                 Continue and finish it; do not claim completion until it is done."
                    .to_string(),
            );
        }

        let lower = output.to_ascii_lowercase();

        // Snapshot what this turn observed.
        //   - R5/R6 only fire when the model actually worked this turn, so a
        //     pure-recall turn ("what did you change?" describing a prior turn)
        //     isn't bounced — the ledger is reset every turn.
        //   - `ran_bash` exempts R5: a bash turn may legitimately mutate files
        //     (sed -i, redirects, codegen) the write/edit ledger can't see, so we
        //     don't accuse it of a fabricated change.
        let (did_work, wrote, ran_bash, unchecked, failure, verify) = {
            let l = self.lock();
            (
                !l.observations.is_empty(),
                l.wrote_anything(),
                l.observations
                    .iter()
                    .any(|o| ToolIdentity::parse(&o.tool) == Some(ToolIdentity::Bash)),
                l.unchecked_change(),
                l.outstanding_failure()
                    .map(|f| (f.observation.clone(), f.changed_since)),
                l.last_verify().cloned(),
            )
        };
        let discloses = discloses_unverified(&lower);
        let mut problems: Vec<String> = Vec::new();

        // R9 — the last verify-like command this turn did not actually execute
        // (shell-level "command not found"/"not executable", or the dispatch
        // never finished: denied, timed out, could not start, no exit code) —
        // categorically different from a command that ran and reported a real
        // failure. No signal must never be silently treated as a checked
        // signal; bounce unconditionally — independent of any success claim in
        // the prose — until either a verify-like command actually runs, or the
        // retry budget is spent. An answer that says it did not verify makes
        // no claim to check, so it passes.
        if let Some(v) = verify.as_ref().filter(|_| !discloses) {
            let cmd = shown_command(v.target.as_deref().unwrap_or("the verify command"));
            match v.exit {
                Some(code @ (126 | 127)) => {
                    problems.push(format!(
                        "`{cmd}` did not run (exit {code}: the command was not found or could \
                         not start), so it checked nothing. Run a check that exists and say \
                         what the result was, or say in your answer that you did not verify it."
                    ));
                }
                None => {
                    problems.push(format!(
                        "`{cmd}` did not finish (it was denied, timed out or could not start), \
                         so it checked nothing. Run a check that can finish and say what the \
                         result was, or say in your answer that you did not verify it."
                    ));
                }
                Some(_) => {}
            }
        }

        // R5 — worked this turn (without bash) and claims a code change, but
        // nothing was written via the write/edit tools.
        if did_work && !wrote && !ran_bash && claims_code_change(&lower) {
            problems.push(
                "You described making a code change, but no `write` or `edit` succeeded \
                 this turn. Either apply the change with the edit/write tool now, or \
                 correct your answer to say it has not been made yet."
                    .to_string(),
            );
        }

        // R6 — claims success without a check to back it: one of R6c, R6a
        // and R6b, the first that applies.
        problems.extend(r6_feedback(
            claims_success(&lower),
            discloses,
            unchecked,
            failure.as_ref(),
        ));

        // R10 — a count the answer claims for a pattern that a
        // text_search/ast_search THIS TURN contradicts: zero/none when it found
        // hits (e.g. "0 `.unwrap()` calls" right after a search for `unwrap(`
        // returned hits), or a number it did not find ("12 matches" when it
        // found 3). Checked sentence-by-sentence, not over the whole answer, so
        // an unrelated count elsewhere in the same report can't be blamed on a
        // different pattern's search. A claim stands if any search for the
        // pattern supports it; a capped search supports any claim at or above
        // its floor. One problem per pattern, the first sentence that has it.
        let searches: Vec<(String, SearchHits, bool)> = {
            let l = self.lock();
            l.searches()
                .filter(|(p, _, _)| !p.is_empty())
                .map(|(p, h, shell)| (p.to_ascii_lowercase(), h, shell))
                .collect()
        };
        problems.extend(r10_feedback(&lower, &searches));

        // R11 — the answer leans on spilled output it never read: it names a
        // spill file from this turn without a `read`, or quotes content that
        // only exists in a spill file's unseen middle. Snapshot the ledger
        // state first (guards are never held across an await), then do the
        // file I/O. Abstains on any I/O trouble — R7's philosophy.
        let (baseline, read_norm, read_excerpts, shell_views, session_layout, run_id) = {
            let l = self.lock();
            (
                l.manifest_baseline.clone(),
                l.read_norm.clone(),
                l.read_excerpts.clone(),
                l.shell_views.clone(),
                l.session_layout.clone(),
                l.run_id.clone(),
            )
        };
        if let (Some(ws), Some(layout)) = (ctx.session.workspace_dirs.first(), &session_layout) {
            let evidence = TurnEvidence {
                baseline: &baseline,
                read_norm: &read_norm,
                read_excerpts: &read_excerpts,
                shell_views: &shell_views,
            };
            if let Some(feedback) = r11_feedback(output, &evidence, layout, &run_id, ws).await {
                problems.push(feedback);
            }
        }

        // R12 — the answer leans on a file a `read` this turn did not find.
        let (misses, workspace) = {
            let l = self.lock();
            (l.misses().to_vec(), l.workspace.clone())
        };
        if !misses.is_empty() {
            if let Some(bounce) = r12_feedback(output, &misses, &workspace).await {
                let (path, part) = &bounce.bounced;
                self.lock().mark_bounced(path, *part);
                problems.push(bounce.feedback);
            }
        }

        // R13 — the answer says it read a file in full, or looked at every
        // file, when the reads on record cover part of one. Held to this turn
        // and to the last turn that read anything, and so independent of
        // `did_work`. Once a turn: the feedback names what to do, and an
        // answer that still claims it has been told.
        let spans = {
            let l = self.lock();
            (!l.coverage_bounced).then(|| l.read_spans(&ctx.session.state))
        };
        if let Some(feedback) = spans.and_then(|spans| r13_feedback(output, &spans)) {
            self.lock().coverage_bounced = true;
            problems.push(feedback);
        }

        // The claims pass — R13 in the prose the turn wrote, R10's cut, R14:
        // each problem once a turn.
        // A problem only the footer names (a file no call on record showed)
        // is not sent back.
        let input = self.pass_input(ctx, output);
        let issues = run_pass(input).await;
        let fresh: Vec<&claims_pass::Issue> = {
            let mut l = self.lock();
            let fresh = issues
                .iter()
                .filter(|issue| issue.bounces && l.claims_bounced.insert(issue.key.clone()))
                .collect();
            l.last_pass = Some((output.to_string(), issues.clone()));
            fresh
        };
        problems.extend(claims_pass::feedback(&fresh));

        one_bounce(problems)
    }

    /// The coverage footer: an answer that still says it read files in full
    /// though the reads on record cover part of them (R13), or that still
    /// stands on what the tools did not show (the claims pass), is left
    /// standing (it was put back once, or the finish budget was spent) and
    /// says under it, in lulu's words, how many files were read in full and
    /// in part, how many searches `| head` cut, which files were read in part
    /// and what is not backed. It does not depend on a bounce, so it covers
    /// every way a claim got through.
    async fn finish_note(&self, ctx: &CapabilityContext, answer: &str) -> Option<String> {
        let input = self.pass_input(ctx, answer);
        let spans = input.spans.clone();
        let cut_searches = input.cut.len();
        let stands = r13_stands(answer, &spans);
        let last = self
            .lock()
            .last_pass
            .take()
            .filter(|(read, _)| read == answer);
        let issues = match last {
            Some((_, issues)) => issues,
            None => run_pass(input).await,
        };
        claims_pass::footer(&spans, cut_searches, stands, &issues)
    }
}

#[async_trait]
impl ToolResultHooks for GroundingCapability {
    /// Record the call's effective args + outcome into the ledger.
    async fn after_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        args: &Value,
        result: &mut String,
    ) {
        let tool = ToolIdentity::parse(name);
        let (ended_job, shell, command) = shell_line_of(tool, args, result);
        let (exit, diagnostic) = if shell {
            parse_bash(result)
        } else {
            (None, None)
        };
        let hits = tool
            .is_some_and(ToolIdentity::is_search)
            .then(|| parse_search_hits(result))
            .flatten();
        let (effect, hints) = effect_and_hints(ctx, shell, command.as_deref(), exit);
        let ok = envelope_ok(result);
        let shell_hits = shell_hits_of(shell, ok, command.as_deref(), result);
        let coverage = (tool == Some(ToolIdentity::Read) && ok)
            .then(|| parse_read_coverage(result))
            .flatten();
        let wrote_shell = effect == ShellEffect::Wrote;
        let workspace = ctx
            .session
            .workspace_dirs
            .first()
            .cloned()
            .unwrap_or_default();
        let (target, missed) = target_and_miss(tool, args, ok, result, &workspace);
        // The end of a job is a `bash` call of the command it ran.
        let (name, target) = match &ended_job {
            Some(command) => (
                ToolIdentity::Bash.as_str(),
                Some(truncate(command, MAX_TARGET_LEN)),
            ),
            None => (name, target),
        };
        let obs = Observation {
            tool: name.to_string(),
            target,
            ok,
            unchanged: tool == Some(ToolIdentity::Write)
                && capabilities_core::is_unchanged_result(result),
            effect,
            hints,
            exit,
            diagnostic,
            hits,
            shell_hits,
        };
        let read_evidence = read_evidence_of(tool, &obs, result, &workspace);
        let shell_view = shell_view_of(ctx, tool, ended_job.is_some(), command.as_deref(), result);
        let read_path = (tool == Some(ToolIdentity::Read) && obs.ok)
            .then(|| obs.target.clone())
            .flatten();
        let landed_prose =
            (obs.ok && !obs.unchanged && tool.is_some_and(ToolIdentity::writes_file))
                .then(|| obs.target.clone())
                .flatten()
                .filter(|path| is_prose(path));
        let searched = (obs.ok && tool.is_some_and(ToolIdentity::is_search))
            .then(|| args.get("path").and_then(Value::as_str).map(str::to_string));
        let listed = (obs.ok && obs.exit == Some(0) && shell)
            .then(|| command.clone())
            .flatten();
        let read_key = {
            let mut ledger = self.lock();
            ledger.record(obs);
            if let (Some(coverage), Some(path)) = (coverage, &read_path) {
                ledger.note_read_span(path, coverage);
            }
            // What the model looked at after a miss: a search of the folder
            // or one that hit in it, a listing of it.
            if ledger.has_unlooked_misses() {
                if let Some(path) = &searched {
                    ledger.note_search(path.as_deref(), &parse_search_files(result));
                }
                if let Some(command) = &listed {
                    let cwd = shell_cwd_now(ctx).unwrap_or_else(|| ledger.workspace.clone());
                    ledger.note_listing(&listed_folders(command, &cwd));
                }
            }
            if let Some((not_found, asked)) = &missed {
                ledger.note_miss(asked, &not_found.suggested, not_found.folder.as_deref());
            }
            if let Some(view) = shell_view {
                ledger.shell_views.push(view);
            }
            if let Some((path, excerpts)) = read_evidence {
                ledger
                    .read_excerpts
                    .entry(path)
                    .or_default()
                    .extend(excerpts);
            }
            // The prose this call wrote: a `write` or `edit` that landed, or
            // a shell line that only writes the model's own text to files.
            if let Some(command) = command.as_deref().filter(|_| shell) {
                let own_text = wrote_shell && writes_own_text(command);
                for file in ledger.take_shell_prose(command) {
                    if own_text {
                        ledger.note_prose_written(&file);
                    }
                }
            }
            if let Some(path) = landed_prose {
                let normalized = ledger.normalize(&path);
                ledger.note_prose_written(&normalized);
            }
            read_path.map(|path| ledger.normalize(&path))
        };
        self.note_claims_evidence(ctx, tool, command.as_deref(), shell, result);
        // What the file looks like as it was read: examined off the async
        // worker and outside the ledger's lock.
        if let Some(key) = read_key {
            let fingerprint = Fingerprint::of_blocking(key.clone()).await;
            self.lock().set_fingerprint(key, fingerprint);
        }
    }
}

/// The shell line a call ran, as `(ended_job, shell, command)`: the command
/// of a job whose end this call saw, whether the call ran a shell line that
/// has ended, and the line.
fn shell_line_of(
    tool: Option<ToolIdentity>,
    args: &Value,
    result: &str,
) -> (Option<String>, bool, Option<String>) {
    // A command that carried on as the session's job has not ended: the
    // call that started it checked nothing, and the `wait` that sees it
    // end is the end of that command (its exit, its output), recorded as
    // the `bash` call it is the end of.
    let running = tool == Some(ToolIdentity::Bash)
        && is_running_job(result, args.get("command").and_then(Value::as_str));
    let ended_job = matches!(tool, Some(ToolIdentity::Wait | ToolIdentity::Stop))
        .then(|| job_end_command(result))
        .flatten();
    let shell = (tool == Some(ToolIdentity::Bash) && !running) || ended_job.is_some();
    let command = ended_job.clone().or_else(|| {
        args.get("command")
            .and_then(Value::as_str)
            .map(str::to_string)
    });
    (ended_job, shell, command)
}

/// What a shell line did to the workspace, and the checks it ran
/// ([`verify_hints`]); nothing for a call that ran none.
fn effect_and_hints(
    ctx: &CapabilityContext,
    shell: bool,
    command: Option<&str>,
    exit: Option<i32>,
) -> (ShellEffect, Vec<&'static str>) {
    match (shell, command) {
        (true, Some(command)) => {
            let kind = shell_kind(ctx, command);
            // A line that only reads mentions a runner (`grep -rn pytest
            // src`, `cat Makefile`) and runs none.
            let hints = if kind == ShellLineKind::Reads {
                Vec::new()
            } else {
                verify_hints(command)
            };
            (shell_effect(kind, command, exit), hints)
        }
        _ => (ShellEffect::Nothing, Vec::new()),
    }
}

/// The counts a shell line's searches found, by pattern.
fn shell_hits_of(
    shell: bool,
    ok: bool,
    command: Option<&str>,
    result: &str,
) -> Vec<(String, SearchHits)> {
    // A stage that failed (exit 2 or more: a search that could not read
    // a path) makes no count complete, whatever the output shows.
    match (shell, ok, command) {
        (true, true, Some(command)) if !a_stage_failed(result) => parse_bash_output(result)
            .map(|(output, clamped)| shell_search_counts(command, &output, clamped))
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The path a call worked on, and, for a read that found no file, what the
/// read said of it with the path asked.
fn target_and_miss(
    tool: Option<ToolIdentity>,
    args: &Value,
    ok: bool,
    result: &str,
    workspace: &Path,
) -> (Option<String>, Option<(NotFound, String)>) {
    let asked = extract_target(tool, args);
    // A read that landed on another file (a missing module's twin) read
    // that file, not the one asked.
    let target = match (tool, ok, read_path(result)) {
        (Some(ToolIdentity::Read), true, Some(read))
            if asked
                .as_deref()
                .is_none_or(|asked| norm_at(asked, workspace) != norm_at(&read, workspace)) =>
        {
            Some(read)
        }
        _ => asked.clone(),
    };
    let missed = (tool == Some(ToolIdentity::Read) && !ok)
        .then(|| parse_not_found(result))
        .flatten()
        .zip(asked);
    (target, missed)
}

/// The excerpts a read that landed showed, under the path it read.
fn read_evidence_of(
    tool: Option<ToolIdentity>,
    obs: &Observation,
    result: &str,
    workspace: &Path,
) -> Option<(String, Vec<String>)> {
    (tool == Some(ToolIdentity::Read) && obs.ok)
        .then(|| read_excerpt_evidence(result))
        .flatten()
        .filter(|excerpts| !excerpts.is_empty())
        .and_then(|excerpts| {
            obs.target
                .as_deref()
                .map(|path| (norm_at(path, workspace), excerpts))
        })
}

/// What a shell line's output showed, for a `bash` call or the end of a
/// job.
fn shell_view_of(
    ctx: &CapabilityContext,
    tool: Option<ToolIdentity>,
    job_ended: bool,
    command: Option<&str>,
    result: &str,
) -> Option<ShellView> {
    (tool == Some(ToolIdentity::Bash) || job_ended)
        .then(|| {
            let command = command?;
            let budget =
                WindowPlan::compute(&ctx.model.limits, &ctx.model.engine_profile).offload_chars;
            shell_output_evidence(result, budget).map(|evidence| ShellView {
                command: command.to_string(),
                evidence,
            })
        })
        .flatten()
}

#[async_trait]
impl ToolGates for GroundingCapability {
    /// R4 (edit/write read-before-edit + read-only-test ACL). Abstains
    /// (`Proceed`) otherwise — and NEVER returns `Allow` (that would usurp the
    /// permission capability's authorization of writable tools); first-Deny-wins
    /// composition means a grounding `Deny` still stacks correctly with the
    /// permission gate.
    async fn before_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        _read_only: bool,
        args: &mut Value,
    ) -> ToolGate {
        self.snapshot_prose(ctx, name, args).await;
        match ToolIdentity::parse(name) {
            Some(tool) if tool.writes_file() => self.gate_write(
                tool,
                args,
                ctx.session
                    .workspace_dirs
                    .first()
                    .map_or(Path::new(""), PathBuf::as_path),
            ),
            _ => ToolGate::Proceed,
        }
    }

    /// R7 (bash install slopsquat check). This can hit package registries, so
    /// it runs in the egress phase after deterministic gates and writable-tool
    /// approval have already succeeded.
    async fn before_tool_egress(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        _read_only: bool,
        args: &mut Value,
    ) -> ToolGate {
        match ToolIdentity::parse(name) {
            Some(ToolIdentity::Bash) => self.gate_install(ctx, args).await,
            _ => ToolGate::Proceed,
        }
    }
}

#[async_trait]
impl RequestHooks for GroundingCapability {
    /// Add the files read this turn and not changed since to every iteration.
    /// A file is listed while no successful `write` or `edit` has changed it
    /// since its last read and the file on disk still has the length and
    /// modification time it had then (so a change made through `bash` takes it
    /// out too); a file that cannot be examined is not listed. At most
    /// `MAX_LISTED_READS` files are examined per request. The list moves with
    /// each `read` and each change, so it goes at the end of the request: a
    /// local engine reuses the evaluated start of the last request, and a
    /// system message that changes after each `read` drops all of it. The
    /// grounding rules themselves are stated once, in
    /// [`Capability::instructions`].
    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        let candidates = self.lock().read_candidates(MAX_LISTED_READS);
        let reads = ReadCandidate::unchanged_shown(candidates).await;
        if let Some(block) = render_reads(&reads) {
            edit.append_tail_context(&block);
        }
    }
}

#[async_trait]
impl TurnHooks for GroundingCapability {
    /// Start each turn with a clean ledger. Resetting here (not clearing in
    /// `after_turn`) sidesteps the documented `after_turn`/`before_turn`
    /// cancel-overlap: `before_turn` is the only writer of the reset.
    async fn before_turn(&self, ctx: &CapabilityContext) -> Result<(), TurnAbort> {
        // A session resumed in this process starts its record of what the
        // tools showed from its journal (R14).
        rebuild_shown(ctx).await;
        // Snapshot stable manifest identities BEFORE resetting, so R11 can
        // attribute entries to this turn even if an append prunes old lines.
        // Best-effort: no workspace or unreadable manifest is an empty set.
        let workspace = ctx.session.workspace_dirs.first().cloned();
        let session_layout = ctx.session_layout();
        let baseline = match (workspace.as_ref(), session_layout.as_ref()) {
            (Some(ws), Some(layout)) => manifest_entry_keys(ws, layout).await,
            _ => std::collections::HashSet::new(),
        };
        let mut ledger = self.lock();
        // What the last turn's reads covered stays: a turn that answers a
        // question about them makes no read of its own.
        let previous = std::mem::take(&mut *ledger);
        ledger.carry_over(previous, &ctx.session.state);
        ledger.workspace = workspace.unwrap_or_default();
        ledger.roots = ctx.session.workspace_dirs.to_vec();
        ledger.manifest_baseline = baseline;
        ledger.session_layout = session_layout;
        ledger.run_id = ctx.run.id.to_string();
        Ok(())
    }
}

/// [`claims_pass::run`] off the async worker; a lost thread finds nothing.
async fn run_pass(input: PassInput) -> Vec<claims_pass::Issue> {
    tokio::task::spawn_blocking(move || claims_pass::run(&input))
        .await
        .unwrap_or_default()
}

impl GroundingCapability {
    /// What the claims pass reads for `answer`: the prose this turn wrote,
    /// the reads, what the tools showed this session, the searches.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    fn pass_input(&self, ctx: &CapabilityContext, answer: &str) -> PassInput {
        let l = self.lock();
        let mut counted = Vec::new();
        let mut complete = Vec::new();
        for (pattern, hits, _) in l.searches() {
            let pattern = pattern.to_lowercase();
            if pattern.is_empty() {
                continue;
            }
            if hits.complete && !hits.cut_output {
                complete.push(pattern.clone());
            }
            counted.push(pattern);
        }
        PassInput {
            answer: answer.to_string(),
            prose: l.prose_written(),
            spans: l.read_spans(&ctx.session.state),
            shown: shown_in(&ctx.session.state),
            cut: l.cut_searches.clone(),
            counted,
            complete,
            roots: if l.roots.is_empty() {
                ctx.session.workspace_dirs.to_vec()
            } else {
                l.roots.clone()
            },
        }
    }

    /// Before a `write`, an `edit` or a `bash` line that writes prose files:
    /// keep what each file holds now, so that the claims pass reads only
    /// what the turn added ([`super::prose`]).
    async fn snapshot_prose(&self, ctx: &CapabilityContext, name: &str, args: &Value) {
        let workspace = ctx
            .session
            .workspace_dirs
            .first()
            .cloned()
            .unwrap_or_default();
        let (targets, command): (Vec<(String, String)>, Option<&str>) =
            match ToolIdentity::parse(name) {
                Some(tool) if tool.writes_file() => {
                    let targets = args
                        .get("path")
                        .and_then(Value::as_str)
                        .filter(|path| is_prose(path))
                        .map(|path| vec![(path.to_string(), norm_at(path, &workspace))])
                        .unwrap_or_default();
                    (targets, None)
                }
                Some(ToolIdentity::Bash) => {
                    let Some(command) = args.get("command").and_then(Value::as_str) else {
                        return;
                    };
                    let cwd = shell_cwd_now(ctx).unwrap_or_else(|| workspace.clone());
                    let targets = ShellLine::parse(command)
                        .output_files()
                        .iter()
                        .filter(|file| is_prose(file))
                        .map(|file| (file.clone(), key_at(file, &cwd)))
                        .collect();
                    (targets, Some(command))
                }
                _ => return,
            };
        if targets.is_empty() {
            return;
        }
        if let Some(command) = command {
            let files = targets.iter().map(|(_, key)| key.clone()).collect();
            self.lock().note_shell_prose(command, files);
        }
        for (shown, normalized) in targets {
            if self.lock().has_prose_before(&normalized) {
                continue;
            }
            let path = PathBuf::from(&normalized);
            let before = tokio::task::spawn_blocking(move || snapshot(&path))
                .await
                .unwrap_or(super::prose::Before::Unknown);
            self.lock().note_prose_before(&shown, &normalized, before);
        }
    }

    /// Note what the call showed of which files (for R14), and the names the
    /// searches it cut with `| head` looked for (for R10's cut).
    fn note_claims_evidence(
        &self,
        ctx: &CapabilityContext,
        tool: Option<ToolIdentity>,
        command: Option<&str>,
        shell: bool,
        result: &str,
    ) {
        // What the claims pass found no longer holds once a call ran.
        self.lock().last_pass = None;
        // A shell line's output was shown whatever its exit: a search that
        // printed its hits and then failed on a missing folder showed them.
        if !shell && !envelope_ok(result) {
            return;
        }
        let workspace = ctx
            .session
            .workspace_dirs
            .first()
            .cloned()
            .unwrap_or_default();
        let data = parse_tool_response(result).and_then(|envelope| envelope.data);
        let field = |name: &str| {
            data.as_ref()
                .and_then(|data| data.get(name).and_then(Value::as_str).map(str::to_string))
        };
        let target = field("path");
        match tool {
            Some(ToolIdentity::Read) => {
                let (Some(coverage), Some(path)) = (parse_read_coverage(result), target) else {
                    return;
                };
                let key = key_at(&path, &workspace);
                note_shown(&ctx.session.state, |shown| {
                    for &(from, to) in &coverage.ranges {
                        shown.add(&key, from, to);
                    }
                });
            }
            Some(tool) if tool.writes_file() => {
                // The model's own text: all of the file it wrote.
                if let Some(path) = target {
                    let key = key_at(&path, &workspace);
                    note_shown(&ctx.session.state, |shown| {
                        shown.add_whole(&key);
                        shown.mark_written(&key);
                    });
                }
            }
            Some(tool) if tool.is_search() => {
                note_places(ctx, &field("hits").unwrap_or_default(), &workspace);
            }
            Some(ToolIdentity::RepoMap) => {
                let found = repo_map_places(&field("map").unwrap_or_default());
                note_shown(&ctx.session.state, |shown| {
                    for (file, line) in &found {
                        shown.add(&key_at(file, &workspace), *line, *line);
                    }
                });
            }
            _ if shell => {
                let Some(command) = command else {
                    return;
                };
                let Some((output, clamped)) = parse_bash_output(result) else {
                    return;
                };
                let stdout = stdout_of(&output);
                let cwd = shell_cwd_now(ctx).unwrap_or_else(|| workspace.clone());
                note_written_by_shell(ctx, command, &cwd);
                note_places(ctx, &output, &cwd);
                if let Some(file) = numbered_search_file(command).filter(|_| !clamped) {
                    let key = key_at(&file, &cwd);
                    let lines = numbered_lines(stdout);
                    if !lines.is_empty() && Path::new(&key).is_file() {
                        note_shown(&ctx.session.state, |shown| {
                            for line in lines {
                                shown.add(&key, line, line);
                            }
                        });
                    }
                }
                // A file that is not there printed nothing: `sed -n '1,60p'
                // src/fake.rs` failed, and `fake.rs` stays missing.
                let printed = printed_file(command)
                    .filter(|_| !clamped)
                    .map(|(file, lines)| (key_at(&file, &cwd), lines))
                    .filter(|(key, _)| Path::new(key).is_file());
                if let Some((key, lines)) = printed {
                    note_shown(&ctx.session.state, |shown| match lines {
                        Some((from, to)) => shown.add(&key, from, to),
                        None => shown.add_whole(&key),
                    });
                }
                if !clamped {
                    let cut = cut_search_names(command, stdout);
                    if !cut.is_empty() {
                        self.lock().cut_searches.extend(cut);
                    }
                }
            }
            _ => {}
        }
    }
}

/// The part of a `bash` result's output its command printed to stdout: up
/// to the `[stderr]` line.
fn stdout_of(output: &str) -> &str {
    output
        .split_once("\n[stderr]\n")
        .map_or(output, |(stdout, _)| stdout)
}

/// Note the files the shell line `command` writes as written
/// ([`written_by_shell`]).
fn note_written_by_shell(ctx: &CapabilityContext, command: &str, cwd: &Path) {
    let (files, all) = written_by_shell(command, cwd);
    if files.is_empty() && !all {
        return;
    }
    note_shown(&ctx.session.state, |shown| {
        if all {
            shown.mark_all_written();
        }
        for file in &files {
            shown.mark_written(file);
        }
    });
}

/// The files the shell line `command` writes (its redirects and `tee`s) or
/// edits in place (the operands of a `sed -i`), as the ledger keys them
/// relative to `cwd`; and whether it edits files it does not name: a `patch`
/// or `git apply` names its files inside the patch, so every file is then
/// taken as written.
pub(super) fn written_by_shell(command: &str, cwd: &Path) -> (Vec<String>, bool) {
    let line = ShellLine::parse(command);
    let mut files: Vec<String> = line.output_files().to_vec();
    let mut all = false;
    if edits_in_place(command) == Some(true) {
        for words in &line.commands {
            match program_of(words) {
                Some(("sed", args)) => {
                    files.extend(args.iter().filter(|arg| !arg.starts_with('-')).cloned());
                }
                Some(("cd" | "true" | ":", _)) | None => {}
                Some(_) => all = true,
            }
        }
    }
    let files = files.iter().map(|file| key_at(file, cwd)).collect();
    (files, all)
}

/// Note the `path:N` places `text` printed as shown, the paths relative to
/// `base`.
fn note_places(ctx: &CapabilityContext, text: &str, base: &Path) {
    let found = places(text);
    if found.is_empty() {
        return;
    }
    note_shown(&ctx.session.state, |shown| {
        for (path, line) in &found {
            shown.add(&key_at(path, base), *line, *line);
        }
    });
}

/// The verdict on an answer with `problems`: accepted with none, sent back
/// with the one, or with all of them numbered in one message. Session
/// 1ead766d was sent back once for each problem, each time with the whole
/// context again; one message lets the model fix them in one revision.
fn one_bounce(problems: Vec<String>) -> OutputVerdict {
    match problems.len() {
        0 => OutputVerdict::Accept,
        1 => OutputVerdict::Retry(problems.into_iter().next().unwrap_or_default()),
        count => {
            let listed: Vec<String> = problems
                .iter()
                .enumerate()
                .map(|(at, problem)| format!("{}. {problem}", at + 1))
                .collect();
            OutputVerdict::Retry(format!(
                "Your answer has {count} problems. Fix all of them in one revision:\n\n{}",
                listed.join("\n\n")
            ))
        }
    }
}

/// R6: an answer that `claims` it works, held to the checks of the turn. One
/// problem at most: R6c, else R6a, else R6b, the first that applies.
/// `failure` is the outstanding failed check and whether the code changed
/// after it; `unchecked`, whether the code changed and nothing ran since.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn r6_feedback(
    claims: bool,
    discloses: bool,
    unchecked: bool,
    failure: Option<&(Observation, bool)>,
) -> Option<String> {
    if !claims {
        return None;
    }
    // R6c — a check failed, no check of its kind has passed since, and
    // the code changed after it. No other command can pass a failed
    // check (`echo ok`, `python3 main.py`, a passing `cargo build` for
    // a failed `cargo test`): only that kind of check, run again. R6a
    // would take such a command for a run, and R6b stands down because
    // the code changed, so this comes first. An answer that says it
    // did not verify makes no claim to check.
    if let Some((v, true)) = failure {
        if !discloses {
            let cmd = shown_command(v.target.as_deref().unwrap_or("the build/test"));
            return Some(format!(
                "You said it works, but `{cmd}` failed and has not been run since your \
                 last change. Run it again and say what the result was, or say in your \
                 answer that you did not verify it."
            ));
        }
    }
    // R6a — the code was changed this turn and nothing ran after the
    // last change (a command that ran before it checked the code as it
    // was), yet the answer says it works. Any command that completed
    // and gathered nothing is a run, whatever it is (`python3
    // benchmark.py`, not only a known test runner). Gated on an actual
    // change, not any tool work, so read-only / docs / config turns
    // aren't pestered for a run. An answer that says it did not verify
    // makes the claim R6a is asking for.
    if unchecked && !discloses {
        return Some(
            "You said it works, but nothing was run after your last change. Run it \
             (the test, the build or the program) and say what the result was, or say \
             in your answer that you did not verify it."
                .to_string(),
        );
    }
    // R6b — a check failed, no check of its kind has passed since, and
    // the code has not changed since: a failure of code that was
    // changed after it says nothing about the code now (R6c and R6a
    // are the gates that apply then).
    if let Some((v, false)) = failure {
        let diag = v
            .diagnostic
            .as_deref()
            .unwrap_or("(no diagnostic captured)");
        let cmd = shown_command(v.target.as_deref().unwrap_or("the build/test"));
        let code = v
            .exit
            .map_or_else(|| "non-zero".to_string(), |c| c.to_string());
        return Some(format!(
            "You said it works, but `{cmd}` failed with exit {code} and no check of its \
             kind has passed since. Fix the code, run it again and say what the result \
             was. Do not change the test to make it pass.\n\nDiagnostic:\n{diag}"
        ));
    }
    None
}

/// R10 over the lowercase answer `lower`: for each pattern of `searches`
/// (`(pattern, hits, from_shell)`), the first sentence whose count the
/// searches for it contradict, or whose zero rests on a cut output.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn r10_feedback(lower: &str, searches: &[(String, SearchHits, bool)]) -> Vec<String> {
    let mut problems = Vec::new();
    let mut patterns: Vec<&String> = searches.iter().map(|(p, _, _)| p).collect();
    patterns.sort();
    patterns.dedup();
    for pattern in patterns {
        let found: Vec<SearchHits> = searches
            .iter()
            .filter(|(p, _, _)| p == pattern)
            .map(|(_, h, _)| *h)
            .collect();
        // A pattern only a shell line searched for is a string typed into
        // a command (`grep -rn test src`), often a common word: a
        // sentence is held to it only when it names the pattern.
        let shell_only = searches
            .iter()
            .filter(|(p, _, _)| p == pattern)
            .all(|(_, _, shell)| *shell);
        let supports = |n: usize| {
            found
                .iter()
                .any(|h| n == h.count || (!h.complete && n > h.count))
        };
        let real = found
            .iter()
            .map(|h| {
                if h.complete {
                    h.count.to_string()
                } else {
                    format!("at least {}", h.count)
                }
            })
            .collect::<Vec<_>>()
            .join(" / ");
        for sentence in lower.split(['.', '\n', ';']) {
            if !sentence.contains(pattern.as_str()) {
                continue;
            }
            if shell_only && !names_pattern(sentence, pattern) {
                continue;
            }
            let zero_contradicted = claims_zero(sentence) && found.iter().any(|h| h.count > 0);
            // A zero from a line that cut its output says nothing of the
            // matches it cut, unless the sentence says it was cut.
            let zero_unproven = claims_zero(sentence)
                && found.iter().all(|h| h.cut_output)
                && !discloses_cut(sentence);
            let wrong_count = claimed_counts(sentence, pattern)
                .into_iter()
                .find(|n| !supports(*n));
            if zero_unproven && !zero_contradicted && wrong_count.is_none() {
                problems.push(format!(
                    "Your answer claims zero/none for `{pattern}`, but the command that \
                     searched for it this turn printed only part of its matches (`| head`, \
                     or a cut output), so what it shows says nothing of the rest. Search \
                     again without the cut, or say the result was only the first matches."
                ));
                break;
            }
            if zero_contradicted || wrong_count.is_some() {
                let claim = wrong_count.map_or_else(|| "zero/none".to_string(), |n| n.to_string());
                problems.push(format!(
                    "Your answer claims {claim} for `{pattern}`, but a search for that \
                     pattern this turn found {real} hit(s). Don't report a count that \
                     contradicts your own tool result from this turn — report the real count."
                ));
                break;
            }
        }
    }
    problems
}

/// Whether `sentence` (lowercase) says what it counted was only part of the
/// matches: it names the cut, a limit or a floor.
pub(super) fn discloses_cut(sentence: &str) -> bool {
    [
        "head", "first", "shown", "visible", "truncat", "limit", "capped", "at least", "not all",
        "partial", "cut",
    ]
    .iter()
    .any(|word| sentence.contains(word))
}

// ── Pure helpers ─────────────────────────────────────────────────────────────

/// Programs of a shell line that only put text in a file: with a redirect, the
/// line writes the file and runs nothing.
const FILE_WRITERS: [&str; 7] = ["cat", "echo", "printf", "tee", "true", ":", "cd"];

/// What the run loop's classification makes of the `bash` line `command`
/// ([`ShellLineKind`]), with the scope it builds: the workspace roots and the
/// shell's folder.
fn shell_kind(ctx: &CapabilityContext, command: &str) -> ShellLineKind {
    let roots = ctx.session.workspace_dirs.to_vec();
    let cwd = shell_cwd_now(ctx).or_else(|| roots.first().cloned());
    classify_shell_line(
        command,
        ShellScope {
            roots: &roots,
            cwd: cwd.as_deref(),
        },
    )
}

/// What the `bash` call `command` of line kind `kind`, which exited `exit`, is
/// to R6a. A call that
/// never completed (no exit code) or never started (126, 127) ran nothing. The
/// run loop's own classification of the line decides the rest
/// ([`ShellLineKind`], with the scope the run loop builds): a line that only
/// reads (`Reads`) gathers and ran nothing; any other is a run, including an
/// `Unknown` one, which starts with an inspection program and goes on to run
/// another (`cat input.txt | python3 main.py`, `ls && cargo test`). Two kinds
/// of line are a change of the workspace instead, which an earlier run did not
/// check: one that writes a file and whose every program is a plain file
/// writer ([`FILE_WRITERS`]: `cat > f << 'EOF'`, `echo x > f`), and one that
/// edits files in place ([`edits_in_place`]: `sed -i`, `patch`, `git apply`). A
/// line of only `cd`, `true` and `:` did nothing. Everything else that is not
/// an inspection (`cp`, `rm`, `mkdir`, `touch`, a build) is a run: a clean-up
/// after a test run must not take the run back.
pub(super) fn shell_effect(kind: ShellLineKind, command: &str, exit: Option<i32>) -> ShellEffect {
    if exit.is_none_or(|code| matches!(code, 126 | 127)) {
        return ShellEffect::Nothing;
    }
    match kind {
        ShellLineKind::Reads => ShellEffect::Nothing,
        ShellLineKind::Unknown => ShellEffect::Ran,
        ShellLineKind::NotInspection => match edits_in_place(command) {
            Some(true) => ShellEffect::Wrote,
            Some(false) => ShellEffect::Nothing,
            None => ShellEffect::Ran,
        },
        ShellLineKind::WritesFile if only_writes_files(command) => ShellEffect::Wrote,
        ShellLineKind::WritesFile => ShellEffect::Ran,
    }
}

/// The program of a command's `words` and the words after it: the first word
/// that is no assignment and no `sudo` or `env`, by its base name.
pub(super) fn program_of(words: &[String]) -> Option<(&str, &[String])> {
    let at = words
        .iter()
        .position(|word| !word.contains('=') && !matches!(word.as_str(), "sudo" | "env"))?;
    let program = words[at].rsplit('/').next().unwrap_or(&words[at]);
    Some((program, &words[at + 1..]))
}

/// Whether every command of the line is one of [`FILE_WRITERS`].
fn only_writes_files(command: &str) -> bool {
    let line = ShellLine::parse(command);
    !line.commands.is_empty()
        && line.commands.iter().all(|words| {
            program_of(words).is_some_and(|(program, _)| FILE_WRITERS.contains(&program))
        })
}

/// Whether the shell line `command`, which only writes files, writes the
/// model's own text: an `echo` or a `printf` (into a `tee` too), or a `cat`
/// or `tee` of a heredoc (`cat > f << 'EOF'`). A `cat a.log b.log > out.txt` copies files
/// the model did not write.
fn writes_own_text(command: &str) -> bool {
    let line = ShellLine::parse(command);
    let heredoc = command.contains("<<");
    let echoes = line
        .commands
        .iter()
        .any(|words| matches!(program_of(words), Some(("echo" | "printf", _))));
    line.commands.iter().all(|words| match program_of(words) {
        Some(("cat", args)) => heredoc && args.iter().all(|arg| arg.starts_with('-')),
        Some(("tee", _)) => heredoc || echoes,
        Some(_) | None => true,
    })
}

/// What a line without an inspection program is, by its programs alone:
/// `Some(true)` when it edits files in place and does nothing else (every
/// command is `sed` with an in-place flag (`-i`, `-i.bak`, `--in-place`, a
/// cluster with an `i`, or macOS's `-I`), `patch` or `git apply`, or `cd`,
/// `true` or `:`, and one is an edit; a `patch --dry-run` and a `git apply
/// --check`, `--stat`, `--numstat` or `--summary` change nothing and are not
/// an edit); `Some(false)` when it only moves or does nothing (`cd`, `true`,
/// `:`); `None` for anything else, which runs something.
fn edits_in_place(command: &str) -> Option<bool> {
    let line = ShellLine::parse(command);
    if line.commands.is_empty() {
        return None;
    }
    let mut edits = false;
    for words in &line.commands {
        let (program, args) = program_of(words)?;
        let in_place = match program {
            "sed" => args.iter().any(|arg| {
                arg.starts_with("--in-place")
                    || (arg.starts_with('-') && !arg.starts_with("--") && arg.contains(['i', 'I']))
            }),
            "patch" => !args.iter().any(|arg| arg == "--dry-run"),
            "git" => {
                args.iter()
                    .find(|arg| !arg.starts_with('-'))
                    .map(String::as_str)
                    == Some("apply")
                    && !args.iter().any(|arg| {
                        matches!(
                            arg.as_str(),
                            "--check" | "--stat" | "--numstat" | "--summary"
                        )
                    })
            }
            "cd" | "true" | ":" => false,
            _ => return None,
        };
        edits |= in_place;
        if !in_place && !matches!(program, "cd" | "true" | ":") {
            return None;
        }
    }
    Some(edits)
}

/// The files read this turn and unchanged since, for the end of the request,
/// each with the lines read when that was not all of it
/// ([`ReadCandidate::listed`]); `None` with nothing to list.
pub(super) fn render_reads(reads: &[String]) -> Option<String> {
    if reads.is_empty() {
        return None;
    }
    Some(format!(
        "Files you read this turn, unchanged since: {}",
        reads.join(", ")
    ))
}

/// The call's primary subject by tool, for the ledger. PATH targets are stored
/// in full (they feed exact identity comparisons in the read-before-edit gate);
/// only the free-form `bash` command / search pattern is length-capped.
#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
pub(super) fn extract_target(tool: Option<ToolIdentity>, args: &Value) -> Option<String> {
    match tool? {
        ToolIdentity::Read | ToolIdentity::Write | ToolIdentity::Edit | ToolIdentity::RepoMap => {
            args.get("path").and_then(Value::as_str).map(str::to_string)
        }
        ToolIdentity::Bash => args
            .get("command")
            .and_then(Value::as_str)
            .map(|s| truncate(s, MAX_TARGET_LEN)),
        ToolIdentity::TextSearch | ToolIdentity::AstSearch => args
            .get("pattern")
            .and_then(Value::as_str)
            .map(|s| truncate(s, MAX_TARGET_LEN)),
        _ => None,
    }
}
