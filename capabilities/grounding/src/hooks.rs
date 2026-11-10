use std::path::{Path, PathBuf};

use async_trait::async_trait;
use capabilities_core::{
    budget::WindowPlan, Capability, CapabilityContext, Instruction, OutputVerdict, RequestEdit,
    ToolGate, ToolIdentity, WorkflowStep,
};
use model::StopReason;
use serde_json::Value;

use super::claims::{claimed_counts, claims_code_change, claims_success, claims_zero};
use super::ledger::{Fingerprint, Ledger, Observation, ReadCandidate, SearchHits, ShellView};
use super::r11::{manifest_entry_keys, norm_at, r11_feedback, TurnEvidence};
use super::result_parse::{envelope_ok, parse_bash, parse_search_hits};
use super::spill_evidence::{read_excerpt_evidence, shell_output_evidence};
use super::{truncate, GroundingCapability, MAX_LISTED_READS, MAX_TARGET_LEN};

#[async_trait]
impl Capability for GroundingCapability {
    fn name(&self) -> &'static str {
        "grounding"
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

    /// Start each turn with a clean ledger. Resetting here (not clearing in
    /// `after_turn`) sidesteps the documented `after_turn`/`before_turn`
    /// cancel-overlap: `before_turn` is the only writer of the reset.
    async fn before_turn(&self, ctx: &CapabilityContext) -> Result<(), String> {
        // Snapshot stable manifest identities BEFORE resetting, so R11 can
        // attribute entries to this turn even if an append prunes old lines.
        // Best-effort: no workspace or unreadable manifest is an empty set.
        let workspace = ctx.workspace_dirs.first().cloned();
        let session_layout = ctx.session_layout();
        let baseline = match (workspace.as_ref(), session_layout.as_ref()) {
            (Some(ws), Some(layout)) => manifest_entry_keys(ws, layout).await,
            _ => std::collections::HashSet::new(),
        };
        let mut ledger = self.lock();
        *ledger = Ledger::default();
        ledger.workspace = workspace.unwrap_or_default();
        ledger.manifest_baseline = baseline;
        ledger.session_layout = session_layout;
        ledger.run_id = ctx.run_id.to_string();
        Ok(())
    }

    /// Record the call's effective args + outcome into the ledger.
    async fn after_tool(
        &self,
        ctx: &CapabilityContext,
        name: &str,
        args: &Value,
        result: &mut String,
    ) {
        let tool = ToolIdentity::parse(name);
        let (exit, diagnostic) = if tool == Some(ToolIdentity::Bash) {
            parse_bash(result)
        } else {
            (None, None)
        };
        let hits = tool
            .is_some_and(ToolIdentity::is_search)
            .then(|| parse_search_hits(result))
            .flatten();
        let obs = Observation {
            tool: name.to_string(),
            target: extract_target(tool, args),
            ok: envelope_ok(result),
            unchanged: tool == Some(ToolIdentity::Write)
                && capabilities_core::is_unchanged_result(result),
            exit,
            diagnostic,
            hits,
        };
        let read_evidence = (tool == Some(ToolIdentity::Read) && obs.ok)
            .then(|| read_excerpt_evidence(result))
            .flatten()
            .filter(|excerpts| !excerpts.is_empty())
            .and_then(|excerpts| {
                obs.target.as_deref().map(|path| {
                    let workspace = ctx.workspace_dirs.first().cloned().unwrap_or_default();
                    (norm_at(path, &workspace), excerpts)
                })
            });
        let shell_view = (tool == Some(ToolIdentity::Bash))
            .then(|| {
                let command = args.get("command").and_then(Value::as_str)?;
                let budget = WindowPlan::compute(&ctx.limits, &ctx.engine_profile).offload_chars;
                shell_output_evidence(result, budget).map(|evidence| ShellView {
                    command: command.to_string(),
                    evidence,
                })
            })
            .flatten();
        let read_path = (tool == Some(ToolIdentity::Read) && obs.ok)
            .then(|| obs.target.clone())
            .flatten();
        let read_key = {
            let mut ledger = self.lock();
            ledger.record(obs);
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
            read_path.map(|path| ledger.normalize(&path))
        };
        // What the file looks like as it was read: examined off the async
        // worker and outside the ledger's lock.
        if let Some(key) = read_key {
            let fingerprint = Fingerprint::of_blocking(key.clone()).await;
            self.lock().set_fingerprint(key, fingerprint);
        }
    }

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
        match ToolIdentity::parse(name) {
            Some(tool) if tool.writes_file() => self.gate_write(
                tool,
                args,
                ctx.workspace_dirs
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
        _ctx: &CapabilityContext,
        name: &str,
        _read_only: bool,
        args: &mut Value,
    ) -> ToolGate {
        match ToolIdentity::parse(name) {
            Some(ToolIdentity::Bash) => self.gate_install(args).await,
            _ => ToolGate::Proceed,
        }
    }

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

    /// R8 + R5 + R6: gate the final answer against truncation, fabricated edits,
    /// and unverified success claims. First applicable issue wins; bounded by
    /// the run loop's `FINISH_RETRY_LIMIT`.
    async fn before_finish(&self, ctx: &CapabilityContext, output: &str) -> OutputVerdict {
        // R8 — the previous generation was cut off; finishing now would accept a
        // half-written answer. Send it back to complete.
        if ctx.stop_reason == Some(StopReason::MaxTokens) {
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
        let (did_work, wrote, ran_bash, verify) = {
            let l = self.lock();
            (
                !l.observations.is_empty(),
                l.wrote_anything(),
                l.observations
                    .iter()
                    .any(|o| ToolIdentity::parse(&o.tool) == Some(ToolIdentity::Bash)),
                l.last_verify().cloned(),
            )
        };

        // R9 — the last verify-like command this turn did not actually execute
        // (shell-level "command not found"/"not executable", or the dispatch
        // never produced an exit code at all) — categorically different from a
        // command that ran and reported a real failure. No signal must never be
        // silently treated as a checked signal; bounce unconditionally —
        // independent of any success claim in the prose — until either a
        // verify-like command actually runs, or the retry budget is spent.
        if let Some(v) = &verify {
            if matches!(v.exit, None | Some(126 | 127)) {
                let cmd = v.target.as_deref().unwrap_or("the verify command");
                let code = v.exit.map_or_else(
                    || "no exit code (dispatch failed)".to_string(),
                    |c| c.to_string(),
                );
                return OutputVerdict::Retry(format!(
                    "`{cmd}` did not actually run this turn (exit {code}) — that's a tooling \
                     failure (command not found / not executable / dispatch error), not a real \
                     verification result. State this as a blocker in your answer, and either \
                     locate the correct command or run the underlying checks directly (the \
                     language's native build/lint/test commands) before finishing."
                ));
            }
        }

        // R5 — worked this turn (without bash) and claims a code change, but
        // nothing was written via the write/edit tools.
        if did_work && !wrote && !ran_bash && claims_code_change(&lower) {
            return OutputVerdict::Retry(
                "You described making a code change, but no `write` or `edit` succeeded \
                 this turn. Either apply the change with the edit/write tool now, or \
                 correct your answer to say it has not been made yet."
                    .to_string(),
            );
        }

        // R6 — claims success without a passing build/test to back it.
        if claims_success(&lower) {
            match verify {
                // Code WAS changed this turn but no build/test ran, yet it claims
                // success. (Gated on an actual write, not any tool work, so
                // read-only / docs / config turns aren't pestered for a test run.)
                None if wrote => {
                    return OutputVerdict::Retry(
                        "You claimed it works / tests pass, but no build or test command \
                         ran this turn. Run the project's test or build command and report \
                         its exit code before finishing."
                            .to_string(),
                    );
                }
                Some(v) if v.exit != Some(0) => {
                    let diag = v
                        .diagnostic
                        .as_deref()
                        .unwrap_or("(no diagnostic captured)");
                    let cmd = v.target.as_deref().unwrap_or("the build/test");
                    let code = v
                        .exit
                        .map_or_else(|| "non-zero".to_string(), |c| c.to_string());
                    return OutputVerdict::Retry(format!(
                        "You claimed success, but the last build/test (`{cmd}`) exited \
                         {code}. Fix the implementation so it passes, then re-run it and \
                         report the exit code. Do not edit the test to make it pass.\n\n\
                         Diagnostic:\n{diag}"
                    ));
                }
                _ => {}
            }
        }

        // R10 — a count the answer claims for a pattern that a
        // text_search/ast_search THIS TURN contradicts: zero/none when it found
        // hits (e.g. "0 `.unwrap()` calls" right after a search for `unwrap(`
        // returned hits), or a number it did not find ("12 matches" when it
        // found 3). Checked sentence-by-sentence, not over the whole answer, so
        // an unrelated count elsewhere in the same report can't be blamed on a
        // different pattern's search. A claim stands if any search for the
        // pattern supports it; a capped search supports any claim at or above
        // its floor.
        let searches: Vec<(String, SearchHits)> = {
            let l = self.lock();
            l.searches()
                .filter(|(p, _)| !p.is_empty())
                .map(|(p, h)| (p.to_ascii_lowercase(), h))
                .collect()
        };
        let mut patterns: Vec<&String> = searches.iter().map(|(p, _)| p).collect();
        patterns.sort();
        patterns.dedup();
        for pattern in patterns {
            let found: Vec<SearchHits> = searches
                .iter()
                .filter(|(p, _)| p == pattern)
                .map(|(_, h)| *h)
                .collect();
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
                let zero_contradicted = claims_zero(sentence) && found.iter().any(|h| h.count > 0);
                let wrong_count = claimed_counts(sentence, pattern)
                    .into_iter()
                    .find(|n| !supports(*n));
                if zero_contradicted || wrong_count.is_some() {
                    let claim =
                        wrong_count.map_or_else(|| "zero/none".to_string(), |n| n.to_string());
                    return OutputVerdict::Retry(format!(
                        "Your answer claims {claim} for `{pattern}`, but a search for that \
                         pattern this turn found {real} hit(s). Don't report a count that \
                         contradicts your own tool result from this turn — report the real count."
                    ));
                }
            }
        }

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
        if let (Some(ws), Some(layout)) = (ctx.workspace_dirs.first(), session_layout.as_ref()) {
            let evidence = TurnEvidence {
                baseline: &baseline,
                read_norm: &read_norm,
                read_excerpts: &read_excerpts,
                shell_views: &shell_views,
            };
            if let Some(feedback) = r11_feedback(output, &evidence, layout, &run_id, ws).await {
                return OutputVerdict::Retry(feedback);
            }
        }

        OutputVerdict::Accept
    }
}

// ── Pure helpers ─────────────────────────────────────────────────────────────

/// The files read this turn and unchanged since, for the end of the request;
/// `None` with nothing to list.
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
