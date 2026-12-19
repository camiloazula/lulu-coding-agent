//! The grounding capability's finish hooks: the gates an answer meets, and
//! the footer.

use std::collections::{HashMap, HashSet};

use async_trait::async_trait;
use capabilities_core::{
    CapabilityContext, FinishHooks, OutputVerdict, SessionLayout, ToolIdentity,
};

use crate::claims::{claims_success, discloses_unverified};
use crate::claims_pass::{self, PassInput};
use crate::feedback::{self, one_bounce};
use crate::ledger::reads::ShellView;
use crate::ledger::{CountedSearch, Ledger, Observation};
use crate::rules::partial_read::{partial_read_feedback, partial_read_stands};
use crate::rules::unread_spill::{unread_spill_feedback, TurnEvidence};
use crate::rules::{self, missing_file::missing_file_feedback};

use super::GroundingCapability;

#[async_trait]
impl FinishHooks for GroundingCapability {
    /// The finish rules: gate the final answer against truncation, fabricated
    /// edits, unverified success claims and claims the tools do not back. The
    /// cut-answer rule sends the answer back alone (a cut answer is not one to
    /// judge); every other rule that finds a problem adds it to one bounce
    /// (`one_bounce`), so that a model is not sent back once per problem.
    /// Bounded by the run loop's `FINISH_RETRY_LIMIT`. A count problem goes
    /// back once a turn (an identical one is not sent again, as the claims
    /// pass's problems); the unverified-change rules go back each time. A rule
    /// is a function, called in the order the rules run.
    async fn before_finish(&self, ctx: &CapabilityContext, output: &str) -> OutputVerdict {
        if let Some(problem) = rules::cut_answer(ctx) {
            return OutputVerdict::Retry(problem);
        }

        let lower = output.to_ascii_lowercase();
        let work = WorkSeen::of(&self.lock());
        let discloses = discloses_unverified(&lower);
        let mut problems: Vec<String> = Vec::new();
        problems.extend(rules::undisclosed_tool_failure(
            work.verify.as_ref(),
            discloses,
        ));
        problems.extend(rules::fabricated_change(&work, &lower));

        // The unverified-change rule — claims success without a check to back
        // it: one of the changed-after-failure, unrun-change and
        // outstanding-failure checks, the first that applies.
        problems.extend(feedback::unverified_change_feedback(
            claims_success(&lower),
            discloses,
            work.unchecked,
            work.failure.as_ref(),
        ));
        problems.extend(contradicted_count(self, &lower));
        problems.extend(unread_spill(self, ctx, output).await);
        problems.extend(missing_file(self, output).await);
        problems.extend(partial_read(self, ctx, output));
        problems.extend(claims(self, ctx, output).await);

        one_bounce(problems)
    }

    /// The coverage footer: an answer that still says it read files in full
    /// though the reads on record cover part of them (the partial-read rule),
    /// or that still stands on what the tools did not show (the claims pass),
    /// is left standing (it was put back once, or the finish budget was spent)
    /// and says under it, in lulu's words, how many files were read in full and
    /// in part, how many searches `| head` cut, which files were read in part
    /// and what is not backed. It does not depend on a bounce, so it covers
    /// the claims the reads, the cut searches and the claims pass hold, though
    /// not a contradicted count: that goes back once a turn, and a model that
    /// stands by it is let through without a line under it.
    async fn finish_note(&self, ctx: &CapabilityContext, answer: &str) -> Option<String> {
        let input = self.pass_input(ctx, answer);
        let spans = input.spans.clone();
        let cut_searches = input.cut.len();
        let stands = partial_read_stands(answer, &spans);
        let last = self
            .lock()
            .claims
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

/// What the turn did, read once from the ledger for the rules that ask.
pub(crate) struct WorkSeen {
    /// Whether the model called a tool this turn. The fabricated-change and
    /// unverified-change rules only fire when the model actually worked this
    /// turn, so a pure-recall turn ("what did you change?" describing a prior
    /// turn) isn't bounced — the ledger is reset every turn.
    pub(crate) did_work: bool,
    /// Whether a `write` or `edit` changed a file.
    pub(crate) wrote: bool,
    /// Whether a `bash` call ran. It exempts the fabricated-change rule: a bash
    /// turn may legitimately mutate files (sed -i, redirects, codegen) the
    /// write/edit ledger can't see, so we don't accuse it of a fabricated
    /// change.
    pub(crate) ran_bash: bool,
    /// Whether the code changed and nothing ran since.
    unchecked: bool,
    /// The outstanding failed check, and whether the code changed after it.
    failure: Option<(Observation, bool)>,
    /// The last verify-like `bash` call.
    verify: Option<Observation>,
}

impl WorkSeen {
    /// Snapshot what this turn observed.
    fn of(ledger: &Ledger) -> Self {
        Self {
            did_work: !ledger.observations.is_empty(),
            wrote: ledger.wrote_anything(),
            ran_bash: ledger.observations.iter().any(|observation| {
                ToolIdentity::parse(&observation.tool) == Some(ToolIdentity::Bash)
            }),
            unchecked: ledger.runs.unchecked_change(),
            failure: ledger
                .runs
                .outstanding_failure()
                .map(|failure| (failure.observation.clone(), failure.changed_since)),
            verify: ledger.runs.last_verify().cloned(),
        }
    }
}

/// What the turn read, for the rule about saved outputs: a copy, so that no
/// guard is held across an await.
struct ReadsSeen {
    baseline: HashSet<String>,
    read_norm: HashSet<String>,
    read_excerpts: HashMap<String, Vec<String>>,
    shell_views: Vec<ShellView>,
    session_layout: Option<SessionLayout>,
    run_id: String,
}

impl ReadsSeen {
    fn of(ledger: &Ledger) -> Self {
        Self {
            baseline: ledger.manifest_baseline.clone(),
            read_norm: ledger.reads.read_norm.clone(),
            read_excerpts: ledger.reads.read_excerpts.clone(),
            shell_views: ledger.reads.shell_views.clone(),
            session_layout: ledger.session_layout.clone(),
            run_id: ledger.run_id.clone(),
        }
    }
}

/// The contradicted-count rule — a count the answer claims for a pattern that a
/// `text_search`/`ast_search` THIS TURN contradicts: zero/none when it found
/// hits (e.g. "0 `.unwrap()` calls" right after a search for `unwrap(`
/// returned hits), or a number it did not find ("12 matches" when it
/// found 3). A sentence is held to a search only when it speaks of it, not of
/// the things the pattern names ("5 plugins installed" is no count of what a
/// search for `plugins` found). Checked sentence-by-sentence, not over the
/// whole answer, so an unrelated count elsewhere in the same report can't be
/// blamed on a different pattern's search. A claim stands if any search for the
/// pattern supports it; a capped search supports any claim at or above
/// its floor. One problem per pattern, the first sentence that has it; the
/// same problem goes back once a turn, so a model that stands by a count it
/// counted another way is not sent back for it again.
fn contradicted_count(grounding: &GroundingCapability, lower: &str) -> Vec<String> {
    let mut ledger = grounding.lock();
    let searches: Vec<CountedSearch> = ledger.searches().collect();
    let mut problems = feedback::contradicted_count_feedback(lower, &searches);
    problems.retain(|problem| ledger.claims.counts_bounced.insert(problem.clone()));
    problems
}

/// The unread-spill rule — the answer leans on spilled output it never read: it
/// names a spill file from this turn without a `read`, or quotes content that
/// only exists in a spill file's unseen middle. Snapshot the ledger state first
/// (guards are never held across an await), then do the file I/O. Abstains on
/// any I/O trouble — the install gate's philosophy.
async fn unread_spill(
    grounding: &GroundingCapability,
    ctx: &CapabilityContext,
    output: &str,
) -> Option<String> {
    let reads = ReadsSeen::of(&grounding.lock());
    let (Some(workspace), Some(layout)) =
        (ctx.session.workspace_dirs.first(), &reads.session_layout)
    else {
        return None;
    };
    let evidence = TurnEvidence {
        baseline: &reads.baseline,
        read_norm: &reads.read_norm,
        read_excerpts: &reads.read_excerpts,
        shell_views: &reads.shell_views,
    };
    unread_spill_feedback(output, &evidence, layout, &reads.run_id, workspace).await
}

/// The missing-file rule — the answer leans on a file a `read` this turn did
/// not find.
async fn missing_file(grounding: &GroundingCapability, output: &str) -> Option<String> {
    let (misses, workspace) = {
        let ledger = grounding.lock();
        (ledger.reads.misses().to_vec(), ledger.workspace.clone())
    };
    if misses.is_empty() {
        return None;
    }
    let bounce = missing_file_feedback(output, &misses, &workspace).await?;
    let (path, part) = &bounce.bounced;
    grounding.lock().reads.mark_bounced(path, *part);
    Some(bounce.feedback)
}

/// The partial-read rule — the answer says it read a file in full, or looked at
/// every file, when the reads on record cover part of one. Held to this turn
/// and to the last turn that read anything, and so independent of `did_work`.
/// Once a turn: the feedback names what to do, and an answer that still claims
/// it has been told.
fn partial_read(
    grounding: &GroundingCapability,
    ctx: &CapabilityContext,
    output: &str,
) -> Option<String> {
    let spans = {
        let ledger = grounding.lock();
        (!ledger.claims.coverage_bounced).then(|| ledger.reads.read_spans(&ctx.session.state))
    };
    let feedback = spans.and_then(|spans| partial_read_feedback(output, &spans))?;
    grounding.lock().claims.coverage_bounced = true;
    Some(feedback)
}

/// The claims pass — the partial-read rule in the prose the turn wrote, the
/// contradicted-count rule's cut, the unshown-citation rule: each problem once
/// a turn. A problem only the footer names (a file no call on record showed) is
/// not sent back.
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
            .filter(|issue| issue.bounces && ledger.claims.claims_bounced.insert(issue.key.clone()))
            .collect();
        ledger.claims.last_pass = Some((output.to_string(), issues.clone()));
        fresh
    };
    claims_pass::feedback(&fresh)
}
