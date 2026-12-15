//! The grounding capability's finish hooks: the gates an answer meets, and
//! the footer.

use async_trait::async_trait;
use capabilities_core::{CapabilityContext, FinishHooks, OutputVerdict, ToolIdentity};

use crate::claims::{claims_success, discloses_unverified};
use crate::claims_pass::{self, PassInput};
use crate::feedback::{self, one_bounce};
use crate::ledger::{Observation, SearchHits};
use crate::read_claims::{partial_read_feedback, partial_read_stands};
use crate::rules::unread_spill::{unread_spill_feedback, TurnEvidence};
use crate::rules::{self, missing_file::missing_file_feedback};

use super::GroundingCapability;

#[async_trait]
impl FinishHooks for GroundingCapability {
    /// R8, R9, R5, R6, R10-R14: gate the final answer against truncation,
    /// fabricated edits, unverified success claims and claims the tools do not
    /// back. R8 sends the answer back alone (a cut answer is not one to
    /// judge); every other rule that finds a problem adds it to one bounce
    /// (`one_bounce`), so that a model is not sent back once per problem.
    /// Bounded by the run loop's `FINISH_RETRY_LIMIT`. A rule is a function,
    /// called in the order the rules run.
    async fn before_finish(&self, ctx: &CapabilityContext, output: &str) -> OutputVerdict {
        if let Some(problem) = rules::cut_answer(ctx) {
            return OutputVerdict::Retry(problem);
        }

        let lower = output.to_ascii_lowercase();
        let (did_work, wrote, ran_bash, unchecked, failure, verify) = work_seen(self);
        let discloses = discloses_unverified(&lower);
        let mut problems: Vec<String> = Vec::new();
        problems.extend(rules::undisclosed_tool_failure(verify.as_ref(), discloses));
        problems.extend(rules::fabricated_change(did_work, wrote, ran_bash, &lower));

        // R6 — claims success without a check to back it: one of R6c, R6a
        // and R6b, the first that applies.
        problems.extend(feedback::unverified_change_feedback(
            claims_success(&lower),
            discloses,
            unchecked,
            failure.as_ref(),
        ));
        problems.extend(contradicted_count(self, &lower));
        problems.extend(unread_spill(self, ctx, output).await);
        problems.extend(missing_file(self, output).await);
        problems.extend(partial_read(self, ctx, output));
        problems.extend(claims(self, ctx, output).await);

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

/// Snapshot what this turn observed.
///   - R5/R6 only fire when the model actually worked this turn, so a
///     pure-recall turn ("what did you change?" describing a prior turn)
///     isn't bounced — the ledger is reset every turn.
///   - `ran_bash` exempts R5: a bash turn may legitimately mutate files
///     (sed -i, redirects, codegen) the write/edit ledger can't see, so we
///     don't accuse it of a fabricated change.
#[expect(
    clippy::type_complexity,
    reason = "the tuple has its field names in the next commit"
)]
fn work_seen(
    grounding: &GroundingCapability,
) -> (
    bool,
    bool,
    bool,
    bool,
    Option<(Observation, bool)>,
    Option<Observation>,
) {
    let ledger = grounding.lock();
    (
        !ledger.observations.is_empty(),
        ledger.wrote_anything(),
        ledger
            .observations
            .iter()
            .any(|observation| ToolIdentity::parse(&observation.tool) == Some(ToolIdentity::Bash)),
        ledger.unchecked_change(),
        ledger
            .outstanding_failure()
            .map(|failure| (failure.observation.clone(), failure.changed_since)),
        ledger.last_verify().cloned(),
    )
}

/// R10 — a count the answer claims for a pattern that a
/// `text_search`/`ast_search` THIS TURN contradicts: zero/none when it found
/// hits (e.g. "0 `.unwrap()` calls" right after a search for `unwrap(`
/// returned hits), or a number it did not find ("12 matches" when it
/// found 3). Checked sentence-by-sentence, not over the whole answer, so
/// an unrelated count elsewhere in the same report can't be blamed on a
/// different pattern's search. A claim stands if any search for the
/// pattern supports it; a capped search supports any claim at or above
/// its floor. One problem per pattern, the first sentence that has it.
fn contradicted_count(grounding: &GroundingCapability, lower: &str) -> Vec<String> {
    let searches: Vec<(String, SearchHits, bool)> = {
        let ledger = grounding.lock();
        ledger
            .searches()
            .filter(|(pattern, _, _)| !pattern.is_empty())
            .map(|(pattern, hits, shell)| (pattern.to_ascii_lowercase(), hits, shell))
            .collect()
    };
    feedback::contradicted_count_feedback(lower, &searches)
}

/// R11 — the answer leans on spilled output it never read: it names a
/// spill file from this turn without a `read`, or quotes content that
/// only exists in a spill file's unseen middle. Snapshot the ledger
/// state first (guards are never held across an await), then do the
/// file I/O. Abstains on any I/O trouble — R7's philosophy.
async fn unread_spill(
    grounding: &GroundingCapability,
    ctx: &CapabilityContext,
    output: &str,
) -> Option<String> {
    let (baseline, read_norm, read_excerpts, shell_views, session_layout, run_id) = {
        let ledger = grounding.lock();
        (
            ledger.manifest_baseline.clone(),
            ledger.read_norm.clone(),
            ledger.read_excerpts.clone(),
            ledger.shell_views.clone(),
            ledger.session_layout.clone(),
            ledger.run_id.clone(),
        )
    };
    let (Some(workspace), Some(layout)) = (ctx.session.workspace_dirs.first(), &session_layout)
    else {
        return None;
    };
    let evidence = TurnEvidence {
        baseline: &baseline,
        read_norm: &read_norm,
        read_excerpts: &read_excerpts,
        shell_views: &shell_views,
    };
    unread_spill_feedback(output, &evidence, layout, &run_id, workspace).await
}

/// R12 — the answer leans on a file a `read` this turn did not find.
async fn missing_file(grounding: &GroundingCapability, output: &str) -> Option<String> {
    let (misses, workspace) = {
        let ledger = grounding.lock();
        (ledger.misses().to_vec(), ledger.workspace.clone())
    };
    if misses.is_empty() {
        return None;
    }
    let bounce = missing_file_feedback(output, &misses, &workspace).await?;
    let (path, part) = &bounce.bounced;
    grounding.lock().mark_bounced(path, *part);
    Some(bounce.feedback)
}

/// R13 — the answer says it read a file in full, or looked at every
/// file, when the reads on record cover part of one. Held to this turn
/// and to the last turn that read anything, and so independent of
/// `did_work`. Once a turn: the feedback names what to do, and an
/// answer that still claims it has been told.
fn partial_read(
    grounding: &GroundingCapability,
    ctx: &CapabilityContext,
    output: &str,
) -> Option<String> {
    let spans = {
        let ledger = grounding.lock();
        (!ledger.coverage_bounced).then(|| ledger.read_spans(&ctx.session.state))
    };
    let feedback = spans.and_then(|spans| partial_read_feedback(output, &spans))?;
    grounding.lock().coverage_bounced = true;
    Some(feedback)
}

/// The claims pass — R13 in the prose the turn wrote, R10's cut, R14:
/// each problem once a turn.
/// A problem only the footer names (a file no call on record showed)
/// is not sent back.
async fn claims(
    grounding: &GroundingCapability,
    ctx: &CapabilityContext,
    output: &str,
) -> Vec<String> {
    let input = grounding.pass_input(ctx, output);
    let issues = run_pass(input).await;
    let fresh: Vec<&claims_pass::Issue> = {
        let mut ledger = grounding.lock();
        let fresh = issues
            .iter()
            .filter(|issue| issue.bounces && ledger.claims_bounced.insert(issue.key.clone()))
            .collect();
        ledger.last_pass = Some((output.to_string(), issues.clone()));
        fresh
    };
    claims_pass::feedback(&fresh)
}
