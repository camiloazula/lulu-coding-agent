//! The grounding capability's finish hooks: the gates an answer meets, and
//! the footer.

use async_trait::async_trait;
use capabilities_core::{
    history::shown_command, CapabilityContext, FinishHooks, OutputVerdict, ToolIdentity,
};
use model::StopReason;

use crate::claims::{claims_code_change, claims_success, discloses_unverified};
use crate::claims_pass::{self, PassInput};
use crate::feedback::{self, one_bounce};
use crate::ledger::SearchHits;
use crate::read_claims::{partial_read_feedback, partial_read_stands};
use crate::rules::missing_file::missing_file_feedback;
use crate::rules::unread_spill::{unread_spill_feedback, TurnEvidence};

use super::GroundingCapability;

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
        problems.extend(feedback::unverified_change_feedback(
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
        problems.extend(feedback::contradicted_count_feedback(&lower, &searches));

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
            problems.extend(unread_spill_feedback(output, &evidence, layout, &run_id, ws).await);
        }

        // R12 — the answer leans on a file a `read` this turn did not find.
        let (misses, workspace) = {
            let l = self.lock();
            (l.misses().to_vec(), l.workspace.clone())
        };
        if !misses.is_empty() {
            if let Some(bounce) = missing_file_feedback(output, &misses, &workspace).await {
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
        if let Some(feedback) = spans.and_then(|spans| partial_read_feedback(output, &spans)) {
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
        let stands = partial_read_stands(answer, &spans);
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

/// [`claims_pass::run`] off the async worker; a lost thread finds nothing.
async fn run_pass(input: PassInput) -> Vec<claims_pass::Issue> {
    tokio::task::spawn_blocking(move || claims_pass::run(&input))
        .await
        .unwrap_or_default()
}
