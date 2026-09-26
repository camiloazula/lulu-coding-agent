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
//! - **R1 — read-before-claim discipline.** [`Capability::instructions`] states
//!   the rule once; [`Capability::before_request`] re-injects a terse reminder +
//!   the evolving "files read this turn" set every iteration.
//! - **R2 — evidence ledger.** [`Capability::after_tool`] accumulates a
//!   turn-scoped record of what each call observed (read paths, write/edit
//!   targets, a command + its exit code + diagnostic). [`Capability::before_turn`]
//!   resets it.
//! - **R4 — read-before-edit + read-only-test gates.** The pure
//!   [`Capability::before_tool`] phase denies editing a file never read this
//!   turn (new files exempt) and denies modifying an existing test file (the top
//!   weak-model cheat).
//! - **R5 — fabricated-change guard.** [`Capability::before_finish`] bounces an
//!   answer that claims a code change when nothing was actually written.
//! - **R6 — execution-feedback repair.** [`Capability::before_finish`] bounces a
//!   "tests pass / it works" claim when no build/test ran or the last one failed,
//!   re-injecting the verbatim diagnostic for a bounded repair.
//! - **R8 — refuse-on-truncation.** [`Capability::before_finish`] reads
//!   `ctx.stop_reason`: a `MaxTokens`-cut answer is sent back to be completed.
//! - **R9 — undisclosed verify-tooling failure.** [`Capability::before_finish`]
//!   bounces unconditionally when the last verify-like command this turn never
//!   actually executed (shell "command not found"/"not executable", or no exit
//!   code at all) — a categorically different signal than a command that ran and
//!   reported a real failure (which R6 already handles, and must keep handling,
//!   since a disclosed failing test is a legitimate finding, not a violation).
//! - **R10 — search-contradicted count claim.** [`Capability::before_finish`]
//!   bounces a sentence that claims a count, zero or nonzero, for a pattern
//!   that a `text_search` or `ast_search` THIS TURN contradicts — e.g. "0
//!   `.unwrap()` calls" right after a search for `unwrap(` returned hits, or
//!   "12 matches" when it found 3. A search that stopped at its limit (its
//!   result says `truncated`, or does not say) gives a floor, not a total: it
//!   contradicts a smaller claim, never a larger one. Only fires on a direct
//!   contradiction against this turn's own tool result, never on an unverified
//!   claim with no matching search to check it against (that would be a much
//!   fuzzier, higher-false-positive check).
//! - **R11 — cited spilled content that was never read.** Oversized tool
//!   results are spilled to disk with only a head+tail excerpt in context (see
//!   `capabilities_core::spill`). [`Capability::before_finish`] bounces an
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
//!
//! `Open` capability (default-on, toggle at runtime via `/capabilities`).

use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use capabilities_core::{Capability, ToolGate, ToolIdentity};
use serde_json::Value;

mod claims;
mod hooks;
mod install;
mod ledger;
mod r11;
mod result_parse;
mod spill_evidence;

use claims::is_test_path;
use install::{parse_install_packages, Ecosystem};
use ledger::Ledger;

#[cfg(test)]
use capabilities_core::{spill, CapabilityContext, OutputVerdict};
#[cfg(test)]
use claims::{claimed_counts, claims_code_change, claims_success, claims_zero, is_verify_command};
#[cfg(test)]
use ledger::Observation;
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
/// Timeout for a single package-registry lookup (R7). Kept short: a slow or
/// unreachable registry must not stall a tool dispatch — it fails to "can't
/// verify" and abstains.
const REGISTRY_TIMEOUT: Duration = Duration::from_secs(4);
/// Bound on the connect alone; it can never exceed the request budget, so it
/// only matters as an explicit guard if `REGISTRY_TIMEOUT` is ever raised.
const REGISTRY_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Cap on packages checked per install command (bounds the network fan-out).
const MAX_PKGS_CHECKED: usize = 20;
/// The static read-before-claim discipline, folded into the system prompt once.
const GROUNDING_BLOCK: &str = "\
# Grounding
- Read a file in this turn before you edit it.
- Cite the `file:line` a code claim rests on. A search with no hits means \"I did \
not find X\", not \"X does not exist\".
- A result shown as head + `[… N chars truncated …]` + tail was spilled to a \
file; `read` that path before quoting the omitted middle.";

// ── Capability ───────────────────────────────────────────────────────────────

/// The grounding capability. Holds the turn-scoped `Ledger` behind a `Mutex`
/// (locked only for the brief, await-free spans of a hook) and a lazily-built
/// HTTP client for the R7 package-existence checks.
pub struct GroundingCapability {
    ledger: Arc<Mutex<Ledger>>,
    /// Client for registry existence lookups (R7), built on first actual use
    /// (see [`Self::http`]) rather than eagerly in `new()` — most turns never
    /// run a `bash` install command, so most `GroundingCapability` instances
    /// (one per capability rediscovery: a `/model` switch, a config reload)
    /// would otherwise pay a TLS/connection-pool init for a client that's
    /// never used. `None` once built means the client failed to build — the
    /// slopsquat gate then abstains (fail toward not-blocking, since the
    /// permission gate still authorizes the install downstream).
    http: OnceLock<Option<reqwest::Client>>,
}

impl GroundingCapability {
    fn new() -> Self {
        Self {
            ledger: Arc::new(Mutex::new(Ledger::default())),
            http: OnceLock::new(),
        }
    }

    /// The lazily-built registry-lookup client; see the `http` field doc.
    fn http(&self) -> Option<&reqwest::Client> {
        self.http
            .get_or_init(|| {
                reqwest::Client::builder()
                    .user_agent(concat!("lulu-grounding/", env!("CARGO_PKG_VERSION")))
                    .connect_timeout(REGISTRY_CONNECT_TIMEOUT)
                    .timeout(REGISTRY_TIMEOUT)
                    .build()
                    .ok()
            })
            .as_ref()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Ledger> {
        self.ledger.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// R4 + read-only-test ACL for `edit`/`write` (sync; consults the ledger).
    fn gate_write(&self, tool: ToolIdentity, args: &Value, workspace: &Path) -> ToolGate {
        let Some(path) = args.get("path").and_then(Value::as_str) else {
            return ToolGate::Proceed;
        };
        let normalized = r11::norm_at(path, workspace);
        let exists = Path::new(&normalized).exists();
        let ledger = self.lock();

        // Read-only-test ACL: block writing to a test file ONLY when a build/test
        // FAILED this turn — that's the reward-hack signature (model sees a
        // failing test, edits the test to make it pass). Without that pressure,
        // editing/adding tests is legitimate and falls through to the normal
        // read-before-edit gate below.
        if is_test_path(path) && ledger.saw_failing_verify() {
            return ToolGate::Deny(format!(
                "a test failed this turn and `{path}` is a test file — fix the implementation \
                 under test, not the test itself. (Disable the grounding capability if you \
                 genuinely need to change this test.)"
            ));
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
        ToolGate::Deny(format!(
            "read `{path}` before editing it, so your change is grounded in its current \
             contents. Call the `read` tool on it first, then retry the edit."
        ))
    }

    /// R7: deny a `bash` install command that names a package the registry does
    /// not have (a hallucinated / slopsquatted name). Abstains on anything it
    /// can't positively disprove — an existing package, an unparsed command, or
    /// any network/registry failure — so installs are never blocked for lack of
    /// connectivity (the permission gate still authorizes the write).
    async fn gate_install(&self, args: &Value) -> ToolGate {
        let Some(cmd) = args.get("command").and_then(Value::as_str) else {
            return ToolGate::Proceed;
        };
        let packages: Vec<(Ecosystem, String)> = parse_install_packages(cmd)
            .into_iter()
            .take(MAX_PKGS_CHECKED)
            .collect();
        // Concurrent, not sequential: an await-per-package loop could block
        // this one `bash` dispatch for up to MAX_PKGS_CHECKED *
        // REGISTRY_TIMEOUT (20 * 4s = 80s) in the worst case. Firing every
        // lookup at once bounds the wait to ~REGISTRY_TIMEOUT regardless of
        // how many packages the command names.
        let results = futures::future::join_all(
            packages
                .iter()
                .map(|(eco, name)| self.registry_exists(*eco, name)),
        )
        .await;
        for ((eco, name), exists) in packages.iter().zip(results) {
            if exists == Some(false) {
                return ToolGate::Deny(format!(
                    "`{name}` was not found on {} — it may be a hallucinated or mistyped \
                     package name. Verify the exact name on the registry before installing \
                     it, or remove it from the command.",
                    eco.registry_name()
                ));
            }
        }
        ToolGate::Proceed
    }

    /// `Some(true)`/`Some(false)` when the registry definitively reports the
    /// package present/absent; `None` when it can't be determined (no client,
    /// timeout, network error, or a non-200/404 status).
    async fn registry_exists(&self, eco: Ecosystem, name: &str) -> Option<bool> {
        let client = self.http()?;
        match client.get(eco.url(name)).send().await {
            Ok(resp) => {
                let status = resp.status();
                if status.as_u16() == 404 {
                    Some(false)
                } else if status.is_success() {
                    Some(true)
                } else {
                    None
                }
            }
            Err(_) => None,
        }
    }
}

impl Default for GroundingCapability {
    fn default() -> Self {
        Self::new()
    }
}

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

/// Build the grounding capability for the registry.
#[must_use]
pub fn register() -> Arc<dyn Capability> {
    Arc::new(GroundingCapability::new())
}

#[cfg(test)]
mod tests;
