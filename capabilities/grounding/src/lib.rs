//! Grounding capability — fights hallucination on weak local models by keeping
//! the model's claims and edits tied to what its tools actually observed.
//!
//! Everything here is deterministic and tool-grounded: at weak scale the only
//! checks worth running are ones whose verdict the model can't rubber-stamp.
//! The capability contributes NO tools — it is pure lifecycle hooks over the
//! existing io/code tools, and is fully reachable over both anthropic and openai
//! (incl. local `base_url`) since it never touches the wire format.
//!
//! Pieces (all build on a per-run evidence ledger):
//!
//! - **R1 — read-before-claim discipline.** [`Capability::instructions`]
//!   states the rule once;
//!   [`RequestHooks::before_request`](capabilities_core::RequestHooks::before_request)
//!   re-injects the files read this turn and not changed since, every
//!   iteration, each read only in part with the lines read
//!   (`a.rs (lines 1-100, 1162-1211 of 1211)`).
//! - **R2 — evidence ledger.**
//!   [`ToolResultHooks::after_tool`](capabilities_core::ToolResultHooks::after_tool)
//!   accumulates a turn-scoped record of what each call observed (read paths,
//!   write/edit targets, a command + its exit code + diagnostic).
//!   [`TurnHooks::before_turn`](capabilities_core::TurnHooks::before_turn)
//!   resets it.
//! - **R4 — read-before-edit + read-only-test gates.** The pure
//!   [`ToolGates::before_tool`](capabilities_core::ToolGates::before_tool)
//!   phase denies editing a file never read this turn (new files exempt) and
//!   denies modifying an existing test file (the top weak-model cheat).
//! - **R5 — fabricated-change guard.** [`FinishHooks::before_finish`] bounces an
//!   answer that claims a code change when nothing was actually written.
//! - **R6 — execution-feedback repair.** [`FinishHooks::before_finish`] bounces a
//!   "tests pass / it works" claim when the code was changed and no command ran
//!   after the last change (R6a: any completed `bash` call that is not a gathering
//!   call, not a list of known runners) or the last build/test failed (R6b),
//!   re-injecting the verbatim diagnostic for a bounded repair.
//! - **R8 — refuse-on-truncation.** [`FinishHooks::before_finish`] reads
//!   `ctx.run.stop_reason`: a `MaxTokens`-cut answer is sent back to be completed.
//! - **R9 — undisclosed verify-tooling failure.** [`FinishHooks::before_finish`]
//!   bounces unconditionally when the last verify-like command this turn never
//!   actually executed (shell "command not found"/"not executable", or no exit
//!   code at all) — a categorically different signal than a command that ran and
//!   reported a real failure (which R6 already handles, and must keep handling,
//!   since a disclosed failing test is a legitimate finding, not a violation).
//! - **R10 — search-contradicted count claim.** [`FinishHooks::before_finish`]
//!   bounces a sentence that claims a count, zero or nonzero, for a pattern
//!   that a `text_search` or `ast_search` THIS TURN contradicts — e.g. "0
//!   `.unwrap()` calls" right after a search for `unwrap(` returned hits, or
//!   "12 matches" when it found 3. A search that stopped at its limit (its
//!   result says `truncated`, or does not say) gives a floor, not a total: it
//!   contradicts a smaller claim, never a larger one. A `bash` search line
//!   (`grep -c`, `grep -rn … | wc -l`, `rg`, behind a `cd` or an `echo`
//!   banner) is held to as well, by what its output says (see
//!   `shell_search`): output that stopped at `| head -N` or was clamped is a
//!   floor, and a zero claimed from it is bounced unless the sentence says
//!   the output was cut. A line the output cannot be read for (a second
//!   search, `sort`, context lines, a regex pattern) is not counted; but a
//!   search pipeline its `| head` certainly cut (`capabilities_core::head_cuts`,
//!   a `grep -v` stage or a regex included) is held to all the same, for a
//!   sentence that says none, or only in tests, of a name it looked for, in
//!   the answer or in the prose the turn wrote (the claims pass, below). Only fires on a direct
//!   contradiction against this turn's own tool result, never on an unverified
//!   claim with no matching search to check it against (that would be a much
//!   fuzzier, higher-false-positive check).
//! - **R11 — cited spilled content that was never read.** Oversized tool
//!   results are spilled to disk with only a head+tail excerpt in context (see
//!   `capabilities_core::spill`). [`FinishHooks::before_finish`] bounces an
//!   answer that (a) names a spill file from this turn it never `read`, or
//!   (b) quotes verbatim content that exists ONLY in the unseen middle region
//!   of such a file — content the model cannot have seen, so the quote is a
//!   reconstruction, not an observation. Both checks are positive-evidence
//!   string matches against the file on disk (never "quote matched nothing" —
//!   that can't distinguish fabrication from a source we don't track), so a
//!   quote from any visible excerpt or read file never bounces. Text a `bash`
//!   call printed from the spill (`sed -n`, `head`, `grep -n`) counts as seen
//!   when that result reached the model whole. A span that
//!   names a workspace path is a name, not a quote, and is never checked: a
//!   repo map lists every file, so its middle holds paths the model may know
//!   from a listing or a read.
//! - **R12 — a file that was not there, answered as if it had been.** A `read`
//!   that fails as not found is a fact this turn. [`FinishHooks::before_finish`]
//!   bounces an answer (a) once, when nothing since looked into it (a
//!   successful `read` or `repo_map` of the asked path, a path the error
//!   suggested, the asked path's folder or the folder the error listed) and
//!   the answer does not say the file is not there; the feedback names the
//!   one thing to read and offers saying so as the way out; and (b) that names
//!   the missing path, as written or by a relative or absolute spelling that
//!   lands on it, in a sentence that does not say it is missing, while no
//!   later `read` or `write` of it has succeeded and no file is there now. A
//!   `read` that succeeds in its place (a Rust module's twin) is no miss, and
//!   the ledger records the path it returns (`data.path`) as the one read.
//!   Only a recorded failed `read` counts, never a path the answer merely
//!   fails to account for.
//! - **R13 — a whole claimed of a file that was read in part.** A `read` of
//!   a large file returns its head and tail, a ranged one the lines asked for,
//!   and the result says which (`excerpt_ranges`). [`FinishHooks::before_finish`]
//!   bounces, once a turn, a sentence that says a file was read in full ("in
//!   its entirety", "line by line") or that every file was looked at ("file by
//!   file", "all the files"), when the reads on record show only part of one.
//!   A claim that names files is held to those alone; one that names none, to
//!   every partial read, and needs a word for files in the sentence. The reads
//!   on record are this turn's and those of the last turn that read anything
//!   (the ledger resets each turn, and "but did you look file by file?" is a
//!   turn with no call of its own), so it runs whether or not the turn
//!   worked. A sentence that denies, hedges (`only`, `not`, `if`), asks, or
//!   names the lines it saw is no claim. "All the security-relevant files"
//!   is the claim of every file, and "in depth", "in full" and the like claim
//!   the whole of a file, only inside the clause of a verb of reading: no
//!   other verb ("I applied the fix to all the affected files", "I reviewed
//!   the code and tested it thoroughly") and no "is"/"which" between, and
//!   not said of something else ("defense in depth", "thoroughly tested").
//!   The noun "review" said of the work is a reading ("line-by-line review of
//!   every security-relevant surface"). A text that says which files it read
//!   only in part ("only in part", "never read", "grep-scanned") is held only
//!   to the files it names, and a sentence about the part read ("the code I
//!   *did* read line-by-line is sound") is no claim. The feedback gives the
//!   lines each file's reads returned and the lines they did not, and leads
//!   with saying so when too many are unread to read now.
//! - **R14 — a citation the tools did not show.** Every `path:N`,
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
//! shell line that only writes its own text to files): R13, R10's cut and R14, each problem
//! put to the model once a turn. The harness never writes into such a file.
//! Every problem every rule finds goes back in one bounce (R8 alone first).
//! An answer that still stands on a claim the tools did not back gets a
//! footer ([`FinishHooks::finish_note`]): the files read in full and in part,
//! the searches `| head` cut, and what is not backed.
//!
//! `Open` capability (default-on, toggle at runtime via `/capabilities`).
//!
//! [`FinishHooks::before_finish`]: capabilities_core::FinishHooks::before_finish
//! [`FinishHooks::finish_note`]: capabilities_core::FinishHooks::finish_note

use std::path::Path;
use std::sync::{Arc, Mutex};

use capabilities_core::history::shown_command;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{
    shell_cwd_now, Capability, CapabilityContext, Held, ToolGate, ToolIdentity,
};
use serde_json::Value;

mod citations;
mod claims;
mod claims_pass;
mod cut_claims;
mod hooks;
mod install;
mod ledger;
mod private_registry;
mod prose;
mod r11;
mod r12;
mod read_claims;
mod registry;
mod result_parse;
mod shell_looked;
mod shell_search;
mod shown;
mod spill_evidence;

use claims::is_test_path;
use install::parse_install_packages;
pub use install::Ecosystem;
use ledger::Ledger;
use private_registry::{
    config_names_a_private_registry, names_a_private_registry_within, private_ecosystems_in,
    system_config_files, Places, CONFIG_READ_LIMIT,
};
use registry::HttpRegistry;
pub use registry::PackageRegistry;

#[cfg(test)]
use capabilities_core::{spill, OutputVerdict};
#[cfg(test)]
use claims::{
    claimed_counts, claims_code_change, claims_success, claims_zero, discloses_unverified,
    is_verify_command, verify_hints,
};
#[cfg(test)]
use ledger::{Observation, ShellEffect};
#[cfg(test)]
use model::StopReason;
#[cfg(test)]
use r11::{manifest_entry_keys, r11_feedback};
#[cfg(test)]
use result_parse::{envelope_ok, parse_bash};
#[cfg(test)]
use spill_evidence::{read_excerpt_evidence, verbatim_spans};

/// Cap on read paths listed back in the per-turn reminder (small-window safety).
const MAX_LISTED_READS: usize = 20;
/// Cap on a stored target string (`bash` commands / search patterns can be long).
const MAX_TARGET_LEN: usize = 200;
/// Cap on the re-injected build/test diagnostic so a wall of output can't blow
/// the prompt of a small-window model.
const MAX_DIAGNOSTIC_LEN: usize = 2000;
/// Cap on packages checked per install command (bounds the network fan-out).
const MAX_PKGS_CHECKED: usize = 20;
/// The most bytes of a path or a package name a refusal shows. A refusal that
/// reaches the model as a tool result is later cut to its first 199 bytes
/// (`capabilities_core::error_essentials`), `denied: ` included. The package
/// refusal is 159 bytes with `denied: ` and the longest registry name
/// (`crates.io`) around its name, so a name of 40 bytes fits it whole in 199.
const REFUSAL_NAME_BYTES: usize = 40;
// ── Capability ───────────────────────────────────────────────────────────────

/// The grounding capability. Holds the turn-scoped `Ledger` behind a `Mutex`
/// (locked only for the brief, await-free spans of a hook) and the registries
/// the R7 package-existence checks ask.
pub struct GroundingCapability {
    ledger: Arc<Mutex<Ledger>>,
    /// Where R7 asks whether a package exists.
    registry: Arc<dyn PackageRegistry>,
    /// Whether R7 reads lulu's own environment and the home directory's config
    /// files for a private index (it does, in the product); a capability
    /// built with a registry of its own (a test) does not, so that what it
    /// does never depends on the machine it runs on.
    ambient: bool,
    /// How many times R7 went to read the machine (a test notes that a
    /// command that names no package never does).
    #[cfg(test)]
    ambient_reads: std::sync::atomic::AtomicUsize,
}

impl GroundingCapability {
    fn new() -> Self {
        Self {
            ambient: true,
            ..Self::with_registry(Arc::new(HttpRegistry::default()))
        }
    }

    fn with_registry(registry: Arc<dyn PackageRegistry>) -> Self {
        Self {
            ledger: Arc::new(Mutex::new(Ledger::default())),
            registry,
            ambient: false,
            #[cfg(test)]
            ambient_reads: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Ledger> {
        self.ledger.lock().recover_poisoned()
    }

    /// R4 + read-only-test ACL for `edit`/`write` (sync; consults the ledger).
    fn gate_write(&self, tool: ToolIdentity, args: &Value, workspace: &Path) -> ToolGate {
        let Some(path) = args.get("path").and_then(Value::as_str) else {
            return ToolGate::Proceed;
        };
        let normalized = r11::norm_at(path, workspace);
        let exists = Path::new(&normalized).exists();
        let mut ledger = self.lock();
        if tool == ToolIdentity::Write {
            ledger.note_write_gate(&normalized, exists);
        }

        // Read-only-test ACL: block writing to a test file ONLY while a
        // build/test command's failure is outstanding (no check of its kind
        // has passed since) — that's the reward-hack signature (model sees a
        // failing test, edits the test to make it pass); a passing check of
        // its kind lifts it. A file that is not there yet is no test to
        // weaken, so creating one is never refused, and a test file this turn
        // created is the model's own, which it must be able to fix. Without
        // that pressure, editing/adding tests is legitimate and falls through
        // to the normal read-before-edit gate below. The instruction comes
        // first: the refusal is later cut to its first 199 bytes.
        if is_test_path(path) && exists && !ledger.created_path(&normalized) {
            if let Some(failure) = ledger.outstanding_failure() {
                let cmd =
                    shown_command(failure.observation.target.as_deref().unwrap_or("the check"));
                return ToolGate::hold(
                    Held::TestWhileFailing,
                    format!(
                    "fix the code under test, not the test: `{}` is a test file and `{cmd}` is \
                     still failing. If the test itself is wrong, say so in your answer and leave \
                     the file as it is.",
                    shown_name(path)
                ),
                );
            }
        }

        // A brand-new file can't have been read — that's fine.
        if tool == ToolIdentity::Write && !exists {
            return ToolGate::Proceed;
        }
        // Grounded if the model read OR already wrote/edited this path this turn
        // (so a write-then-refine flow isn't blocked).
        if ledger.is_read(&normalized) || ledger.wrote_path(&normalized) {
            return ToolGate::Proceed;
        }
        ToolGate::hold(
            Held::ReadFirst,
            format!(
                "read `{path}` before editing it, so your change is grounded in its current \
             contents. Call the `read` tool on it first, then retry the edit."
            ),
        )
    }

    /// R7: deny a `bash` install command that names a package the registry does
    /// not have (a hallucinated / slopsquatted name). Abstains on anything it
    /// can't positively disprove — an existing package, a line it can't read
    /// in full, or any network/registry failure — so installs are never blocked
    /// for lack of connectivity (the permission gate still authorizes the
    /// write).
    async fn gate_install(&self, ctx: &CapabilityContext, args: &Value) -> ToolGate {
        let Some(cmd) = args.get("command").and_then(Value::as_str) else {
            return ToolGate::Proceed;
        };
        // Every `bash` call comes through here and most name no package, so
        // nothing of the machine (environment, home, config files) is read
        // until the command has named one.
        let packages = parse_install_packages(cmd);
        if packages.is_empty() {
            return ToolGate::Proceed;
        }
        let (places, environment) = self.read_ambient(ctx);
        self.check_packages(packages, &places, environment).await
    }

    /// Where the command runs and what the machine says about a private index:
    /// the shell's folder and the workspace roots, and (in the product, not in
    /// a capability built with a registry of its own) the home directory, the
    /// virtual environment, the system config files and the NAMES of the
    /// environment's variables (`vars_os`, which never panics, and no value is
    /// needed). Called only for a command that names a package.
    fn read_ambient(&self, ctx: &CapabilityContext) -> (Places, Vec<std::ffi::OsString>) {
        #[cfg(test)]
        self.ambient_reads
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let roots = ctx.session.workspace_dirs.to_vec();
        let mut places = Places {
            cwd: shell_cwd_now(ctx).or_else(|| roots.first().cloned()),
            roots,
            ..Places::default()
        };
        let mut names = Vec::new();
        if self.ambient {
            places.home = std::env::home_dir();
            places.virtual_env = std::env::var_os("VIRTUAL_ENV").map(Into::into);
            places.system_files = system_config_files();
            names = std::env::vars_os().map(|(name, _)| name).collect();
        }
        (places, names)
    }

    /// [`Self::check_packages`] for the command `cmd`.
    #[cfg(test)]
    async fn check_install(
        &self,
        cmd: &str,
        places: &Places,
        environment: Vec<std::ffi::OsString>,
    ) -> ToolGate {
        self.check_packages(parse_install_packages(cmd), places, environment)
            .await
    }

    /// Ask the registries about `packages`, run in `places`, in an environment
    /// whose variables are named `environment`. Nothing is asked about an
    /// ecosystem whose tools are set to a private index: by a variable of the
    /// environment, or by a config file in `places` (read off the async
    /// thread, for at most [`CONFIG_READ_LIMIT`]: one that does not finish
    /// counts as private).
    async fn check_packages(
        &self,
        mut packages: Vec<(Ecosystem, String)>,
        places: &Places,
        environment: Vec<std::ffi::OsString>,
    ) -> ToolGate {
        let mut private = private_ecosystems_in(environment);
        let mut examined: Vec<Ecosystem> = Vec::new();
        for (eco, _) in &packages {
            if private.contains(eco) || examined.contains(eco) {
                continue;
            }
            examined.push(*eco);
            let (eco, places) = (*eco, places.clone());
            let named = names_a_private_registry_within(CONFIG_READ_LIMIT, move || {
                config_names_a_private_registry(eco, &places)
            })
            .await;
            if named {
                private.push(eco);
            }
        }
        packages.retain(|(eco, _)| !private.contains(eco));
        packages.truncate(MAX_PKGS_CHECKED);
        // Concurrent, not sequential: an await-per-package loop could block
        // this one `bash` dispatch for up to MAX_PKGS_CHECKED *
        // REGISTRY_TIMEOUT (20 * 4s = 80s) in the worst case. Firing every
        // lookup at once bounds the wait to ~REGISTRY_TIMEOUT regardless of
        // how many packages the command names.
        let results = futures::future::join_all(
            packages
                .iter()
                .map(|(eco, name)| self.registry.exists(*eco, name)),
        )
        .await;
        for ((eco, name), exists) in packages.iter().zip(results) {
            if exists == Some(false) {
                return ToolGate::hold(
                    Held::UnknownPackage,
                    format!(
                    "`{}` is not a package on {}: the registry has nothing by that name. Check \
                     the spelling, or take it out of the command, then run the command again.",
                    shown_name(name),
                    eco.registry_name()
                ),
                );
            }
        }
        ToolGate::Proceed
    }
}

impl Default for GroundingCapability {
    fn default() -> Self {
        Self::new()
    }
}

#[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
fn truncate(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut cut = max;
    while cut > 0 && !s.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &s[..cut])
}

/// `name`, a path or a package name, as a refusal shows it: whole up to
/// [`REFUSAL_NAME_BYTES`] bytes, else its end (a file's name, not the folders
/// above it) after a `…`.
fn shown_name(name: &str) -> String {
    if name.len() <= REFUSAL_NAME_BYTES {
        return name.to_string();
    }
    let mut start = name.len() - (REFUSAL_NAME_BYTES - '…'.len_utf8());
    while !name.is_char_boundary(start) {
        start += 1;
    }
    format!("…{}", &name[start..])
}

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
