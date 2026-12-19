//! Grounding capability — fights hallucination on weak local models by keeping
//! the model's claims and edits tied to what its tools actually observed.
//!
//! Everything here is deterministic and tool-grounded: at weak scale the only
//! checks worth running are ones whose verdict the model can't rubber-stamp.
//! The capability contributes NO tools — it is pure lifecycle hooks over the
//! existing io/code tools, and is fully reachable over both anthropic and openai
//! (incl. local `base_url`) since it never touches the wire format.
//!
//! Pieces (all build on a per-run evidence ledger). The finish rules are
//! listed in the order `before_finish` runs them:
//!
//! - **Read before claim.** [`Capability::instructions`]
//!   states the rule once;
//!   [`RequestHooks::before_request`](capabilities_core::RequestHooks::before_request)
//!   re-injects the files read this turn and not changed since, every
//!   iteration, each read only in part with the lines read
//!   (`a.rs (lines 1-100, 1162-1211 of 1211)`).
//! - **The evidence ledger.**
//!   [`ToolResultHooks::after_tool`](capabilities_core::ToolResultHooks::after_tool)
//!   accumulates a turn-scoped record of what each call observed (read paths,
//!   write/edit targets, a command + its exit code + diagnostic).
//!   [`TurnHooks::before_turn`](capabilities_core::TurnHooks::before_turn)
//!   resets it.
//! - **Unread edit and test-file edit: the read-before-edit and read-only-test
//!   gates.** The pure
//!   [`ToolGates::before_tool`](capabilities_core::ToolGates::before_tool)
//!   phase denies editing a file never read this turn (new files exempt) and
//!   denies modifying an existing test file (the top weak-model cheat).
//! - **Cut answer: refuse on truncation.** [`FinishHooks::before_finish`] reads
//!   `ctx.run.stop_reason`: a `MaxTokens`-cut answer is sent back to be completed.
//! - **Undisclosed tool failure: a verify command that never ran.**
//!   [`FinishHooks::before_finish`] bounces unconditionally when the last
//!   verify-like command this turn never actually executed (shell "command not
//!   found"/"not executable", or no exit code at all) — a categorically
//!   different signal than a command that ran and reported a real failure
//!   (which the unverified-change rule already handles, and must keep handling,
//!   since a disclosed failing test is a legitimate finding, not a violation).
//! - **Fabricated change.** [`FinishHooks::before_finish`] bounces an
//!   answer that claims a code change when nothing was actually written.
//! - **Unverified change and failed check: execution-feedback repair.**
//!   [`FinishHooks::before_finish`] bounces a "tests pass / it works" claim
//!   when the code was changed and no command ran after the last change (the
//!   unrun-change check: any completed `bash` call that is not a gathering
//!   call, not a list of known runners) or the last build/test failed (the
//!   outstanding-failure check), re-injecting the verbatim diagnostic for a
//!   bounded repair.
//! - **Contradicted count: a count claim a search contradicts.**
//!   [`FinishHooks::before_finish`] bounces a sentence that claims a count,
//!   zero or nonzero, for a pattern that a `text_search` or `ast_search` THIS
//!   TURN contradicts — e.g. "0 `.unwrap()` calls" right after a search for
//!   `unwrap(` returned hits, or "12 matches" when it found 3. A sentence is
//!   held to a search only when it speaks of it (`claims::speaks_of_search`):
//!   it quotes the pattern as code, the pattern is no plain words or was
//!   written in capitals (`TODO`), it has a word of search (`matches`,
//!   `results`, `times`) or a noun of code follows the pattern.
//!   "5 plugins installed" after a search for `plugins` is a count of plugins,
//!   not of what the search found. A search that
//!   stopped at its limit (its result says `truncated`, or does not say) gives
//!   a floor, not a total: it contradicts a smaller claim, never a larger one.
//!   A `bash` search line (`grep -c`, `grep -rn … | wc -l`, `rg`, behind a `cd`
//!   or an `echo` banner) is held to as well, by what its output says (see
//!   `shell_search`): output that stopped at `| head -N` or was clamped is a
//!   floor, and a zero claimed from it is bounced unless the sentence says the
//!   output was cut. A line the output cannot be read for (a second search,
//!   `sort`, context lines, a regex pattern) is not counted; but a search
//!   pipeline its `| head` certainly cut (`capabilities_core::head_cuts`, a
//!   `grep -v` stage or a regex included) is held to all the same, for a
//!   sentence that says none, or only in tests, of a name it looked for, in the
//!   answer or in the prose the turn wrote (the claims pass, below). Only fires
//!   on a direct contradiction against this turn's own tool result, never on an
//!   unverified claim with no matching search to check it against (that would
//!   be a much fuzzier, higher-false-positive check). The bounce names the
//!   command or tool that searched and what it found, and the same problem
//!   goes back once a turn.
//! - **Unread spill: cited spilled content that was never read.** Oversized
//!   tool results are spilled to disk with only a head+tail excerpt in context
//!   (see `capabilities_core::spill`). [`FinishHooks::before_finish`] bounces
//!   an answer that (a) names a spill file from this turn it never `read`, or
//!   (b) quotes verbatim content that exists ONLY in the unseen middle region
//!   of such a file — content the model cannot have seen, so the quote is a
//!   reconstruction, not an observation. Both checks are positive-evidence
//!   string matches against the file on disk (never "quote matched nothing" —
//!   that can't distinguish fabrication from a source we don't track), so a
//!   quote from any visible excerpt or read file never bounces. Text a `bash`
//!   call printed from the spill (`sed -n`, `head`, `grep -n`) counts as seen
//!   when that result reached the model whole. A span that names a workspace
//!   path is a name, not a quote, and is never checked: a repo map lists every
//!   file, so its middle holds paths the model may know from a listing or a
//!   read.
//! - **Missing file: a file that was not there, answered as if it had been.** A
//!   `read` that fails as not found is a fact this turn.
//!   [`FinishHooks::before_finish`] bounces an answer (a) once, when nothing
//!   since looked into it (a successful `read` or `repo_map` of the asked path,
//!   a path the error suggested, the asked path's folder or the folder the
//!   error listed) and the answer does not say the file is not there; the
//!   feedback names the one thing to read and offers saying so as the way out;
//!   and (b) that names the missing path, as written or by a relative or
//!   absolute spelling that lands on it, in a sentence that does not say it is
//!   missing, while no later `read` or `write` of it has succeeded and no file
//!   is there now. A `read` that succeeds in its place (a Rust module's twin)
//!   is no miss, and the ledger records the path it returns (`data.path`) as
//!   the one read. Only a recorded failed `read` counts, never a path the
//!   answer merely fails to account for.
//! - **Partial read: a whole claimed of a file that was read in part.** A
//!   `read` of a large file returns its head and tail, a ranged one the lines
//!   asked for, and the result says which (`excerpt_ranges`).
//!   [`FinishHooks::before_finish`] bounces, once a turn, a sentence that says
//!   a file was read in full ("in its entirety", "line by line") or that every
//!   file was looked at ("file by file", "all the files"), when the reads on
//!   record show only part of one. A claim that names files is held to those
//!   alone; one that names none, to every partial read, and needs a word for
//!   files in the sentence. The reads on record are this turn's and those of
//!   the last turn that read anything (the ledger resets each turn, and "but
//!   did you look file by file?" is a turn with no call of its own), so it runs
//!   whether or not the turn worked. A sentence that denies, hedges (`only`,
//!   `not`, `if`), asks, or names the lines it saw is no claim. "All the
//!   security-relevant files" is the claim of every file, and "in depth", "in
//!   full" and the like claim the whole of a file, only inside the clause of a
//!   verb of reading: no other verb ("I applied the fix to all the affected
//!   files", "I reviewed the code and tested it thoroughly") and no
//!   "is"/"which" between, and not said of something else ("defense in depth",
//!   "thoroughly tested"). The noun "review" said of the work is a reading
//!   ("line-by-line review of every security-relevant surface"). A text that
//!   says which files it read only in part ("only in part", "never read",
//!   "grep-scanned") is held only to the files it names, and a sentence about
//!   the part read ("the code I *did* read line-by-line is sound") is no claim.
//!   The feedback gives the lines each file's reads returned and the lines they
//!   did not, and leads with saying so when too many are unread to read now.
//! - **Unshown citation: a citation the tools did not show.** Every `path:N`,
//!   `path:a-b` or `path:a-b, c-d` in the answer or the prose the turn wrote
//!   must fall within lines a tool showed this session (a read's excerpt, a
//!   search hit, a `repo_map` row, a `path:N` a `bash` line printed, the
//!   `12:text` lines of a `grep -n` of one file, a `cat`/`sed -n`/`head` of
//!   the file, a file the model wrote), give or take 15 lines; a path is
//!   resolved by its last components, and one no file has, ignored and hidden
//!   ones included, gets the nearest name (`secure-storage.rs` →
//!   `sdk/secure-storage/src/lib.rs`). A file that is there but no call on
//!   record showed is only named in the footer. The record is the session's
//!   state; a session resumed in a new process rebuilds it from its journal
//!   at its first turn: the lines each `read` returned and the files written,
//!   exactly, and where each search, `repo_map` and shell line looked, whose
//!   output the journal does not keep. Lines one of those may have shown (in
//!   the folder a search was given; for a shell line, by its programs: none
//!   for `git status` or `ls`, the files `cat` or `sed -n` named or a `grep`
//!   searched, any file for `cargo test` or a script) are not sent back. A call the sentence quotes in backticks
//!   (`unwrap()`) must be on the cited lines (or a line the sentence names),
//!   and cited code called non-test must not be test code (a test file, or
//!   after the file's `#[cfg(test)]`); a file written or edited this session
//!   is not checked so.
//!
//! **The claims pass** reads the answer and the lines this turn added to the
//! `.md`, `.markdown`, `.txt` and `.rst` files it wrote (`write`, `edit`, or a
//! shell line that only writes its own text to files): the partial-read rule,
//! the contradicted-count rule's cut and the unshown-citation rule, each
//! problem put to the model once a turn. The harness never writes into such a
//! file. Every problem every rule finds goes back in one bounce (the cut answer
//! alone first). An answer that still stands on a claim the tools did not back
//! gets a footer ([`FinishHooks::finish_note`]): the files read in full and in
//! part, the searches `| head` cut, and what is not backed.
//!
//! `Open` capability (default-on, toggle at runtime via `/capabilities`).
//!
//! [`FinishHooks::before_finish`]: capabilities_core::FinishHooks::before_finish
//! [`FinishHooks::finish_note`]: capabilities_core::FinishHooks::finish_note

use std::sync::Arc;

use capabilities_core::Capability;

mod capability;
mod citations;
mod claims;
mod claims_pass;
mod cut_claims;
mod feedback;
mod install;
mod ledger;
mod limits;
mod private_registry;
mod prose;
mod read_claims;
mod registry;
mod result_parse;
mod rules;
mod shell_line;
mod shell_looked;
mod shell_search;
mod shown;
mod spill_evidence;

pub use capability::GroundingCapability;
pub use install::Ecosystem;
pub use registry::PackageRegistry;

#[cfg(test)]
use capabilities_core::{spill, OutputVerdict};
#[cfg(test)]
use claims::{
    claimed_counts, claims_code_change, claims_success, claims_zero, discloses_unverified,
    is_in_capitals, is_verify_command, speaks_of_search, verify_hints,
};
#[cfg(test)]
use ledger::{Observation, ShellEffect};
#[cfg(test)]
use model::StopReason;
#[cfg(test)]
use result_parse::{envelope_ok, parse_bash};
#[cfg(test)]
use rules::unread_spill::{manifest_entry_keys, unread_spill_feedback};
#[cfg(test)]
use spill_evidence::{read_excerpt_evidence, verbatim_spans};

/// The name this capability registers under: what its
/// [`capabilities_core::Capability::name`] returns.
pub const ID: &str = "grounding";

/// Build the grounding capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(GroundingCapability::new())
}

/// [`register`] with its own answer to whether a package exists, so that a
/// test of a program built on the SDK never reaches `PyPI`, npm or crates.io.
/// Such a capability does not read the process environment or the home
/// directory's config files for a private index either (the project's own
/// files, in the workspace, are still read), so it does not depend on the
/// machine it runs on.
#[must_use]
pub fn register_with_registry(registry: Arc<dyn PackageRegistry>) -> Arc<dyn Capability> {
    Arc::new(GroundingCapability::with_registry(registry))
}

#[cfg(test)]
mod tests;
