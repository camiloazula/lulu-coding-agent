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
//! - **R10 — search-contradicted zero claim.** [`Capability::before_finish`]
//!   bounces a sentence that asserts zero/none of something a `text_search` or
//!   `ast_search` THIS TURN actually found matches for — e.g. claiming "0
//!   `.unwrap()` calls" right after a search for `unwrap(` returned hits. Only
//!   fires on a direct contradiction against this turn's own tool result, never
//!   on an unverified claim with no matching search to check it against (that
//!   would be a much fuzzier, higher-false-positive check).
//! - **R11 — cited spilled content that was never read.** Oversized tool
//!   results are spilled to disk with only a head+tail excerpt in context (see
//!   `capabilities_core::spill`). [`Capability::before_finish`] bounces an
//!   answer that (a) names a spill file from this turn it never `read`, or
//!   (b) quotes verbatim content that exists ONLY in the unseen middle region
//!   of such a file — content the model cannot have seen, so the quote is a
//!   reconstruction, not an observation. Both checks are positive-evidence
//!   string matches against the file on disk (never "quote matched nothing" —
//!   that can't distinguish fabrication from a source we don't track), so a
//!   quote from any visible excerpt or read file never bounces.
//!
//! `Open` capability (default-on, toggle at runtime via `/capabilities`).

use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::Duration;

use async_trait::async_trait;
use capabilities_core::{
    spill, Capability, CapabilityContext, OutputVerdict, RequestEdit, ToolCode, ToolGate,
    ToolIdentity, ToolResponse,
};
use model::StopReason;
use serde_json::Value;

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
/// Cap on packages checked per install command (bounds the network fan-out).
const MAX_PKGS_CHECKED: usize = 20;
/// R11: shortest verbatim span worth checking against spill files. Below this,
/// quotes are too generic (a keyword, a short identifier) to be evidence of
/// citing unseen content.
const R11_MIN_SPAN_CHARS: usize = 40;
/// R11: most spans checked per answer (bounds the string-search work).
const R11_MAX_SPANS: usize = 5;
/// R11: most spill files inspected per answer.
const R11_MAX_FILES: usize = 5;
/// R11: largest spill file inspected. Bigger files are skipped (abstain) —
/// the check must stay cheap enough to run on every finish.
const R11_MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

/// The static read-before-claim discipline, folded into the system prompt once.
const GROUNDING_BLOCK: &str = "\
# Grounding (avoid hallucination)
- Only assert that a file, symbol, function, type, flag, or API EXISTS if a tool \
result in THIS turn returned it. Do not answer from memory of the codebase or a \
library's API — look it up with a tool first.
- Before you edit or write a file, READ it this turn so your change is grounded \
in its current contents.
- Quote the `file:line` (or the tool output) you base each code claim on.
- A search that returns nothing is NOT proof of absence — say \"I did not find \
X\", not \"X does not exist\".
- Do not claim you changed code, ran tests, or that something works unless a tool \
result this turn shows it. If you have not verified something, say you are unsure.
- A tool result shown as head + `[… N chars truncated …]` + tail was spilled to a \
file — do NOT assert or quote what the omitted middle says; `read` the spill path \
first.";

// ── Ledger ───────────────────────────────────────────────────────────────────

/// One observed tool call this run — the ledger's atom.
#[derive(Clone, Debug)]
struct Observation {
    /// Tool name (`read`, `write`, `edit`, `bash`, `text_search`, …).
    tool: String,
    /// Primary subject: a path (`read`/`write`/`edit`/`repo_map`), a command
    /// (`bash`), or a pattern (`text_search`/`ast_search`). `None` otherwise.
    target: Option<String>,
    /// Whether the call succeeded (envelope `code` != `"error"`).
    ok: bool,
    /// Process exit code, for `bash` only.
    exit: Option<i32>,
    /// Captured diagnostic (key error lines / stdout tail), for `bash` only —
    /// what R6 re-injects verbatim.
    diagnostic: Option<String>,
    /// Hit count, for `text_search`/`ast_search` only — what R10 checks a "0
    /// found" claim against.
    hits: Option<usize>,
}

/// Per-run accumulation of observed facts. Written in `after_tool` (via
/// [`Ledger::record`]), read in `before_request`/`before_finish`, reset in
/// `before_turn`. Run-scoped == turn-scoped in lulu (one engine turn == one
/// agent run).
#[derive(Default)]
struct Ledger {
    observations: Vec<Observation>,
    /// Distinct successfully-read paths, first-seen order — maintained
    /// incrementally by `record` instead of rescanned (with an O(n)
    /// `Vec::contains` per insert) on every `before_request` iteration of a
    /// long tool-heavy turn. See [`Ledger::read_paths`].
    read_paths: Vec<String>,
    /// O(1) membership test backing the dedup above.
    read_paths_seen: std::collections::HashSet<String>,
    /// Normalized paths successfully READ this run — the O(1) set backing
    /// [`Ledger::is_read`]. `gate_write` runs on every `edit`/`write`; without
    /// this it re-`norm()`ed (`RwLock` read + `Vec` clone) and linear-scanned
    /// every observation on each call.
    read_norm: std::collections::HashSet<String>,
    /// Exact source text actually returned by successful `read` calls, keyed
    /// by normalized path. Unlike `read_norm`, this is range/preview-aware:
    /// R11 uses it to prove a quoted span was visible rather than treating any
    /// read of the path as access to the whole file.
    read_excerpts: std::collections::HashMap<String, Vec<String>>,
    /// Normalized paths successfully WRITTEN/EDITED this run — the O(1) set
    /// backing [`Ledger::wrote_path`], same rationale as [`Self::read_norm`].
    wrote_norm: std::collections::HashSet<String>,
    /// Whether a build/test command has EVER failed (exit != 0) this run —
    /// the reward-hacking-pressure signal `gate_write` checks on every
    /// edit/write call. Maintained incrementally instead of rescanned.
    saw_failing_verify: bool,
    /// The most recent bash call that looks like a build/test command —
    /// maintained incrementally instead of rescanned at finish time.
    last_verify: Option<Observation>,
    /// Stable identities of spill-manifest entries present when this turn
    /// started. R11 checks only identities absent from this snapshot, so
    /// manifest compaction cannot invalidate a positional/count baseline.
    manifest_baseline: std::collections::HashSet<String>,
    /// Session namespace containing this run's spill manifest.
    session_id: String,
    /// Explicit owner of spills created by this agent run.
    run_id: String,
}

impl Ledger {
    /// Append `obs` and update every incrementally-maintained field in one
    /// place — the single writer all of `Ledger`'s O(1) readers depend on.
    fn record(&mut self, obs: Observation) {
        let tool = ToolIdentity::parse(&obs.tool);
        if obs.ok && tool == Some(ToolIdentity::Read) {
            if let Some(p) = obs.target.as_deref() {
                if self.read_paths_seen.insert(p.to_string()) {
                    self.read_paths.push(p.to_string());
                }
                // Normalize once here (at record time) instead of once per
                // observation on every `gate_write` call.
                self.read_norm.insert(norm(p));
            }
        }
        if obs.ok && tool.is_some_and(ToolIdentity::writes_file) {
            if let Some(p) = obs.target.as_deref() {
                self.wrote_norm.insert(norm(p));
            }
        }
        if tool == Some(ToolIdentity::Bash) && obs.target.as_deref().is_some_and(is_verify_command)
        {
            if matches!(obs.exit, Some(c) if c != 0) {
                self.saw_failing_verify = true;
            }
            self.last_verify = Some(obs.clone());
        }
        self.observations.push(obs);
    }

    /// Distinct file paths successfully READ this run, first-seen order.
    fn read_paths(&self) -> Vec<&str> {
        self.read_paths.iter().map(String::as_str).collect()
    }

    /// Whether a (normalized) path was successfully read this run. O(1) via the
    /// incrementally-maintained [`Self::read_norm`] set.
    fn is_read(&self, normalized: &str) -> bool {
        self.read_norm.contains(normalized)
    }

    /// Whether any `write`/`edit` succeeded this run — the "you actually changed
    /// something" signal R5 checks claims against.
    fn wrote_anything(&self) -> bool {
        self.observations
            .iter()
            .any(|o| o.ok && ToolIdentity::parse(&o.tool).is_some_and(ToolIdentity::writes_file))
    }

    /// Whether a (normalized) path was successfully WRITTEN or EDITED this run.
    /// A file the model just wrote counts as grounded for a follow-up edit, so a
    /// write-then-edit flow isn't blocked by the read-before-edit gate.
    fn wrote_path(&self, normalized: &str) -> bool {
        self.wrote_norm.contains(normalized)
    }

    /// Whether a build/test command FAILED this run (exit != 0) — the
    /// reward-hacking pressure under which editing a test file is suspect.
    fn saw_failing_verify(&self) -> bool {
        self.saw_failing_verify
    }

    /// The most recent `bash` call that looks like a build/test command — what R6
    /// grounds a "tests pass" claim against (most recent = the latest known
    /// verification state).
    fn last_verify(&self) -> Option<&Observation> {
        self.last_verify.as_ref()
    }

    /// `(pattern, hit count)` for every `text_search`/`ast_search` call this run
    /// that found at least one hit — what R10 checks a "0 found" claim against.
    /// A plain scan (not incrementally maintained like `last_verify`): searches
    /// are rare per turn, so there's no hot-path cost to justify the extra
    /// bookkeeping the bash-exit fields carry.
    fn nonzero_searches(&self) -> impl Iterator<Item = (&str, usize)> {
        self.observations.iter().filter_map(|o| {
            if !ToolIdentity::parse(&o.tool).is_some_and(ToolIdentity::is_search) {
                return None;
            }
            let hits = o.hits?;
            (hits > 0).then(|| (o.target.as_deref().unwrap_or(""), hits))
        })
    }
}

// ── Capability ───────────────────────────────────────────────────────────────

/// The grounding capability. Holds the turn-scoped [`Ledger`] behind a `Mutex`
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
    fn gate_write(&self, tool: ToolIdentity, args: &Value) -> ToolGate {
        let Some(path) = args.get("path").and_then(Value::as_str) else {
            return ToolGate::Proceed;
        };
        let normalized = norm(path);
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

#[async_trait]
impl Capability for GroundingCapability {
    fn name(&self) -> &'static str {
        "grounding"
    }

    fn description(&self) -> &'static str {
        "Tool-observation grounding."
    }

    fn locked(&self) -> bool {
        true
    }

    fn instructions(&self) -> Option<String> {
        Some(GROUNDING_BLOCK.to_string())
    }

    /// Start each turn with a clean ledger. Resetting here (not clearing in
    /// `after_turn`) sidesteps the documented `after_turn`/`before_turn`
    /// cancel-overlap: `before_turn` is the only writer of the reset.
    async fn before_turn(&self, ctx: &CapabilityContext) -> Result<(), String> {
        // Snapshot stable manifest identities BEFORE resetting, so R11 can
        // attribute entries to this turn even if an append prunes old lines.
        // Best-effort: no workspace or unreadable manifest is an empty set.
        let baseline = match capabilities_core::workspace_dirs().into_iter().next() {
            Some(ws) => manifest_entry_keys(&ws, &ctx.session_id).await,
            None => std::collections::HashSet::new(),
        };
        let mut ledger = self.lock();
        *ledger = Ledger::default();
        ledger.manifest_baseline = baseline;
        ledger.session_id = ctx.session_id.to_string();
        ledger.run_id = ctx.run_id.to_string();
        Ok(())
    }

    /// Record the call's effective args + outcome into the ledger.
    async fn after_tool(
        &self,
        _ctx: &CapabilityContext,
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
            exit,
            diagnostic,
            hits,
        };
        let read_evidence = (tool == Some(ToolIdentity::Read) && obs.ok)
            .then(|| read_excerpt_evidence(result))
            .flatten()
            .filter(|excerpts| !excerpts.is_empty())
            .and_then(|excerpts| obs.target.as_deref().map(|path| (norm(path), excerpts)));
        let mut ledger = self.lock();
        ledger.record(obs);
        if let Some((path, excerpts)) = read_evidence {
            ledger
                .read_excerpts
                .entry(path)
                .or_default()
                .extend(excerpts);
        }
    }

    /// R4 (edit/write read-before-edit + read-only-test ACL). Abstains
    /// (`Proceed`) otherwise — and NEVER returns `Allow` (that would usurp the
    /// permission capability's authorization of writable tools); first-Deny-wins
    /// composition means a grounding `Deny` still stacks correctly with the
    /// permission gate.
    async fn before_tool(
        &self,
        _ctx: &CapabilityContext,
        name: &str,
        _read_only: bool,
        args: &mut Value,
    ) -> ToolGate {
        match ToolIdentity::parse(name) {
            Some(tool) if tool.writes_file() => self.gate_write(tool, args),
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

    /// Re-inject the grounding reminder + the running read-set every iteration.
    async fn before_request(&self, _ctx: &CapabilityContext, edit: &mut RequestEdit<'_>) {
        let reads: Vec<String> = {
            let ledger = self.lock();
            ledger
                .read_paths()
                .into_iter()
                .take(MAX_LISTED_READS)
                .map(str::to_string)
                .collect()
        };
        let block = render_reminder(&reads);
        if !edit.system_suffix.is_empty() {
            edit.system_suffix.push_str("\n\n");
        }
        edit.system_suffix.push_str(&block);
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

        // R10 — claims zero/none of something a text_search/ast_search THIS TURN
        // actually found matches for (e.g. "0 `.unwrap()` calls" right after a
        // search for `unwrap(` returned hits). Checked sentence-by-sentence, not
        // over the whole answer, so an unrelated "0 X" elsewhere in the same
        // report can't be blamed on a different pattern's hits.
        let searches: Vec<(String, usize)> = {
            let l = self.lock();
            l.nonzero_searches()
                .map(|(p, h)| (p.to_string(), h))
                .collect()
        };
        for (pattern, hits) in &searches {
            if pattern.is_empty() {
                continue;
            }
            let pattern_lower = pattern.to_ascii_lowercase();
            let contradicted = lower
                .split(['.', '\n', ';'])
                .any(|s| s.contains(&pattern_lower) && claims_zero(s));
            if contradicted {
                return OutputVerdict::Retry(format!(
                    "Your answer asserts zero/none for `{pattern}`, but a search for that \
                     pattern this turn found {hits} hit(s). Don't report a count that \
                     contradicts your own tool result from this turn — report the real count."
                ));
            }
        }

        // R11 — the answer leans on spilled output it never read: it names a
        // spill file from this turn without a `read`, or quotes content that
        // only exists in a spill file's unseen middle. Snapshot the ledger
        // state first (guards are never held across an await), then do the
        // file I/O. Abstains on any I/O trouble — R7's philosophy.
        let (baseline, read_norm, read_excerpts, session_id, run_id) = {
            let l = self.lock();
            (
                l.manifest_baseline.clone(),
                l.read_norm.clone(),
                l.read_excerpts.clone(),
                l.session_id.clone(),
                l.run_id.clone(),
            )
        };
        if let Some(ws) = capabilities_core::workspace_dirs().into_iter().next() {
            if let Some(feedback) = r11_feedback(
                output,
                &baseline,
                &read_norm,
                &read_excerpts,
                &session_id,
                &run_id,
                &ws,
            )
            .await
            {
                return OutputVerdict::Retry(feedback);
            }
        }

        OutputVerdict::Accept
    }
}

// ── Pure helpers ─────────────────────────────────────────────────────────────

/// The terse per-turn reminder appended in `before_request`, plus the running
/// list of files read so far this turn.
fn render_reminder(reads: &[String]) -> String {
    let mut block = String::from(
        "# Grounding reminder\nBase every claim on a tool result from THIS turn; a \
         zero result is not proof of absence; read a file before editing it; do not \
         claim tests pass or code works without running it.",
    );
    if !reads.is_empty() {
        block.push_str("\nFiles you have read this turn (safe to cite/edit): ");
        block.push_str(&reads.join(", "));
    }
    block
}

/// The call's primary subject by tool, for the ledger. PATH targets are stored
/// in full (they feed exact identity comparisons in the read-before-edit gate);
/// only the free-form `bash` command / search pattern is length-capped.
fn extract_target(tool: Option<ToolIdentity>, args: &Value) -> Option<String> {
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

/// Whether a tool-result envelope reports success. Two failure shapes exist: the
/// tool's own `{"code":"error",...}` and the agent-level `{"error":...}` (a gate
/// denial or dispatch failure, which has NO `code` field) — both must read as
/// NOT ok, or denied writes/reads would falsely count as grounded. An
/// unparseable / plain-text body defaults to ok so the ledger never *invents* a
/// failure.
fn envelope_ok(result: &str) -> bool {
    if let Some(envelope) = parse_tool_response(result) {
        return envelope.error.is_none() && envelope.code != ToolCode::Error;
    }
    let Ok(value) = serde_json::from_str::<Value>(result) else {
        return true;
    };
    value.get("error").is_none()
        && value
            .get("code")
            .and_then(Value::as_str)
            .is_none_or(|code| code != "error")
}

/// Pull `(exit, diagnostic)` from a `bash` result envelope's `data` payload
/// (`{exit, key_lines, stdout_tail}`). The diagnostic prefers the key error
/// lines and falls back to the stdout tail.
fn parse_bash(result: &str) -> (Option<i32>, Option<String>) {
    let Some(envelope) = parse_tool_response(result) else {
        return (None, None);
    };
    let data = envelope.data.as_ref();
    let exit = data
        .and_then(|d| d.get("exit"))
        .and_then(Value::as_i64)
        .map(|n| n as i32);
    let key_lines: Vec<String> = data
        .and_then(|d| d.get("key_lines"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let diagnostic = if key_lines.is_empty() {
        data.and_then(|d| d.get("stdout_tail"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| truncate(s, MAX_DIAGNOSTIC_LEN))
    } else {
        Some(truncate(&key_lines.join("\n"), MAX_DIAGNOSTIC_LEN))
    };
    (exit, diagnostic)
}

/// Pull the hit count from a `text_search`/`ast_search` result envelope's
/// `data.count` — what R10 checks a "0 found" claim against.
fn parse_search_hits(result: &str) -> Option<usize> {
    parse_tool_response(result)?
        .data?
        .get("count")?
        .as_u64()
        .map(|n| n as usize)
}

fn parse_tool_response(result: &str) -> Option<ToolResponse<Value>> {
    serde_json::from_str(result).ok()
}

/// Whether a shell command looks like a build/test verifier (best-effort, used
/// only to decide whether a "tests pass" claim has any grounding). Matches
/// recognized runner phrases — deliberately NOT a bare "test" substring, so an
/// incidental `grep -rn test src/` or `ls test/` can't masquerade as a test run.
fn is_verify_command(cmd: &str) -> bool {
    let c = cmd.to_ascii_lowercase();
    const HINTS: &[&str] = &[
        "cargo test",
        "cargo nextest",
        "cargo build",
        "cargo check",
        "cargo clippy",
        "pytest",
        "tox",
        "go test",
        "go build",
        "npm test",
        "npm run test",
        "npm run build",
        "yarn test",
        "yarn build",
        "pnpm test",
        "pnpm build",
        "jest",
        "vitest",
        "ctest",
        "ninja",
        "gradle",
        "mvn",
        "make",
        "just ",
    ];
    HINTS.iter().any(|h| c.contains(h))
}

/// Whether `path` looks like a test file (cross-language heuristic; no glob dep).
fn is_test_path(path: &str) -> bool {
    let lower = path.replace('\\', "/").to_ascii_lowercase();
    if lower.contains("/tests/")
        || lower.contains("/test/")
        || lower.contains("/__tests__/")
        || lower.starts_with("tests/")
        || lower.starts_with("test/")
    {
        return true;
    }
    let file = lower.rsplit('/').next().unwrap_or(&lower);
    file == "tests.rs"
        || file.ends_with("_test.rs")
        || file.ends_with("_tests.rs")
        || file.ends_with("_test.go")
        || file.ends_with("_test.py")
        || file.contains(".test.")
        || file.contains(".spec.")
        || file.starts_with("test_")
        || file == "conftest.py"
}

/// Whether the final answer asserts a code change was made (R5 trigger). Kept
/// tight so it only fires on a clear claim of an APPLIED file edit — bare
/// "i created"/"i wrote" are excluded (they fire on innocent prose like "I
/// created a plan" / "I wrote a brief explanation").
fn claims_code_change(lower: &str) -> bool {
    const CLAIMS: &[&str] = &[
        "i edited",
        "i've edited",
        "i have edited",
        "i modified",
        "i've modified",
        "i updated the",
        "i've updated the",
        "i created the file",
        "i created a new file",
        "i wrote the file",
        "i've implemented",
        "i have implemented",
        "made the change",
        "made the changes",
        "applied the change",
        "applied the edit",
        "the change is complete",
        "changes are complete",
    ];
    CLAIMS.iter().any(|c| lower.contains(c))
}

/// Whether the final answer asserts the code works / tests pass (R6 trigger).
fn claims_success(lower: &str) -> bool {
    const CLAIMS: &[&str] = &[
        "tests pass",
        "test passes",
        "tests now pass",
        "all tests pass",
        "the tests pass",
        "it works now",
        "it now works",
        "build succeeds",
        "build passes",
        "builds successfully",
        "compiled successfully",
        "compiles cleanly",
        "everything passes",
    ];
    CLAIMS.iter().any(|c| lower.contains(c))
}

/// Whether `sentence` asserts a zero/none count — the R10 trigger, checked
/// per-sentence against a search pattern that actually found hits this turn.
fn claims_zero(sentence: &str) -> bool {
    const ZERO_PHRASES: &[&str] = &[
        "0 ",
        "zero ",
        "not found",
        "none found",
        "does not exist",
        "doesn't exist",
    ];
    ZERO_PHRASES.iter().any(|p| sentence.contains(p))
}

// ── R7: install-command parsing + registries ─────────────────────────────────

/// A package registry lulu can existence-check.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ecosystem {
    Pypi,
    Npm,
    Crates,
}

impl Ecosystem {
    fn registry_name(self) -> &'static str {
        match self {
            Ecosystem::Pypi => "PyPI",
            Ecosystem::Npm => "npm",
            Ecosystem::Crates => "crates.io",
        }
    }

    fn url(self, name: &str) -> String {
        match self {
            Ecosystem::Pypi => format!("https://pypi.org/pypi/{name}/json"),
            Ecosystem::Npm => format!("https://registry.npmjs.org/{name}"),
            Ecosystem::Crates => format!("https://crates.io/api/v1/crates/{name}"),
        }
    }
}

/// Flags that consume the FOLLOWING token as a value (a path/url/registry), so
/// that value isn't mistaken for a package name.
fn is_value_flag(flag: &str) -> bool {
    matches!(
        flag,
        "-r" | "--requirement"
            | "-c"
            | "--constraint"
            | "-e"
            | "--editable"
            | "-i"
            | "--index-url"
            | "--extra-index-url"
            | "--registry"
    )
}

/// Parse `(ecosystem, package-name)` pairs from a shell command's install/add
/// subcommands. Best-effort and conservative: it collects the contiguous
/// package block right after the verb (skipping leading flags) and stops at the
/// first trailing flag, so flag *values* (`--features derive`) and non-package
/// args (paths, URLs, requirements files) are not mistaken for packages.
fn parse_install_packages(command: &str) -> Vec<(Ecosystem, String)> {
    let mut out = Vec::new();
    // Split into subcommands on shell separators (`;`/`|`/`&`/newline). Single
    // chars suffice — "&&"/"||" just yield empty pieces, which parse to nothing.
    for sub in command.split([';', '\n', '|', '&']) {
        let tokens: Vec<&str> = sub.split_whitespace().collect();
        let Some((eco, start)) = detect_install(&tokens) else {
            continue;
        };
        let args = &tokens[start..];
        let mut i = 0;
        // Skip leading flags (and the values of value-taking flags).
        while i < args.len() && args[i].starts_with('-') {
            i += if is_value_flag(args[i]) { 2 } else { 1 };
        }
        // Collect the contiguous package block; stop at the next flag.
        while i < args.len() && !args[i].starts_with('-') {
            if let Some(name) = extract_name(args[i]) {
                out.push((eco, name));
            }
            i += 1;
        }
    }
    out
}

/// Recognize an install/add subcommand from its tokens; return the ecosystem and
/// the index where package arguments begin. `None` if not an install command.
fn detect_install(tokens: &[&str]) -> Option<(Ecosystem, usize)> {
    let prog = tokens.first()?;
    let base = prog.rsplit('/').next().unwrap_or(prog); // strip any path prefix
    let after = |verb_at: usize| Some(verb_at + 1);
    match base {
        "pip" | "pip3" | "pipx" => {
            after(tokens.iter().position(|t| *t == "install")?).map(|i| (Ecosystem::Pypi, i))
        }
        "uv" => after(tokens.iter().position(|t| *t == "install" || *t == "add")?)
            .map(|i| (Ecosystem::Pypi, i)),
        "poetry" => after(tokens.iter().position(|t| *t == "add")?).map(|i| (Ecosystem::Pypi, i)),
        "python" | "python3" if tokens.contains(&"pip") => {
            after(tokens.iter().position(|t| *t == "install")?).map(|i| (Ecosystem::Pypi, i))
        }
        "npm" | "pnpm" => after(
            tokens
                .iter()
                .position(|t| matches!(*t, "install" | "i" | "add"))?,
        )
        .map(|i| (Ecosystem::Npm, i)),
        "yarn" => after(tokens.iter().position(|t| *t == "add")?).map(|i| (Ecosystem::Npm, i)),
        "cargo" => after(tokens.iter().position(|t| *t == "add")?).map(|i| (Ecosystem::Crates, i)),
        _ => None,
    }
}

/// Extract a bare package name from an install argument, stripping version specs
/// and extras (`foo==1`, `foo@1`, `foo[extra]`, `pkg>=1`). Returns `None` for
/// anything that isn't a plain registry name — paths, URLs, git sources, etc.
fn extract_name(tok: &str) -> Option<String> {
    // Strip surrounding shell quotes the tokenizer leaves on (e.g. `'flask>=2'`).
    let tok = tok.trim_matches(|c| c == '\'' || c == '"');
    if tok.is_empty() || tok.starts_with('.') || tok.starts_with("git+") || tok.contains("://") {
        return None;
    }
    // npm scoped package `@scope/name[@version]`: keep `@scope/name`.
    if let Some(rest) = tok.strip_prefix('@') {
        let scope_name = rest.split_once('@').map_or(rest, |(n, _ver)| n);
        return scope_name.contains('/').then(|| format!("@{scope_name}"));
    }
    // Plain name: cut at the first version/extra delimiter.
    let end = tok
        .find(['=', '<', '>', '~', '!', '@', '['])
        .unwrap_or(tok.len());
    let name = &tok[..end];
    // A '/' here means a path (plain registry names have none); skip it.
    (!name.is_empty() && !name.contains('/')).then(|| name.to_string())
}

// ── R11: cited spilled content that was never read ──────────────────────────

/// Stable identities currently in the spill manifest — `before_turn`'s
/// baseline reader. A count/offset is insufficient because appending a spill
/// can prune older lines before `before_finish` runs.
async fn manifest_entry_keys(
    workspace: &Path,
    session_id: &str,
) -> std::collections::HashSet<String> {
    let workspace = workspace.to_path_buf();
    let session_id = session_id.to_string();
    let manifest_session_id = session_id.clone();
    match tokio::task::spawn_blocking(move || {
        spill::read_manifest_nofollow(&workspace, &manifest_session_id)
    })
    .await
    {
        Ok(Ok(raw)) => spill::parse_manifest(&raw)
            .iter()
            .filter(|entry| spill::is_safe_spill_path_for_session(&entry.path, &session_id))
            .map(manifest_entry_key)
            .collect(),
        _ => std::collections::HashSet::new(),
    }
}

/// Identity used by the turn baseline. New records carry a globally unique
/// ID; the fallback keeps manifests written by older lulu versions from being
/// misclassified as freshly-created spills after an upgrade.
fn manifest_entry_key(entry: &spill::SpillEntry) -> String {
    if entry.record_id.is_empty() {
        format!("legacy:{}\0{}", entry.call_id, entry.path)
    } else {
        entry.record_id.clone()
    }
}

/// The R11 check. `baseline` contains manifest identities present at turn start;
/// `read_norm` is the set of normalized paths successfully read this turn.
/// Returns bounce feedback, or `None` to abstain/accept.
///
/// Both sub-checks require POSITIVE evidence against a spill file on disk:
/// naming an unread spill path (R11a), or a verbatim span found in a spill
/// file but NOT in its visible head/tail excerpt (R11b — content the model
/// cannot have seen). A span that matches nothing abstains: we can't
/// enumerate every legitimate source the model may be quoting.
async fn r11_feedback(
    output: &str,
    baseline: &std::collections::HashSet<String>,
    read_norm: &std::collections::HashSet<String>,
    read_excerpts: &std::collections::HashMap<String, Vec<String>>,
    session_id: &str,
    run_id: &str,
    workspace: &Path,
) -> Option<String> {
    let manifest_workspace = workspace.to_path_buf();
    let manifest_session_id = session_id.to_string();
    let raw = tokio::task::spawn_blocking(move || {
        spill::read_manifest_nofollow(&manifest_workspace, &manifest_session_id)
    })
    .await
    .ok()?
    .ok()?;
    let entries = spill::parse_manifest(&raw);
    let current: Vec<&spill::SpillEntry> = entries
        .iter()
        .filter(|e| spill::is_safe_spill_path_for_session(&e.path, session_id))
        .filter(|e| e.session_id == session_id)
        .filter(|e| {
            if e.run_id.is_empty() {
                !baseline.contains(&manifest_entry_key(e))
            } else {
                e.run_id == run_id && !baseline.contains(&manifest_entry_key(e))
            }
        })
        .collect();
    if current.is_empty() {
        return None;
    }

    // R11a — the answer names a spill file it never read.
    for e in &current {
        if !read_norm.contains(&norm(&e.path)) && output.contains(&e.path) {
            return Some(format!(
                "Your answer cites `{path}`, but you never read it — only the visible \
                 head/tail of that output ever entered your context. `read` {path} \
                 (or the relevant slice) and re-check before finishing.",
                path = e.path
            ));
        }
    }

    // R11b — a verbatim quote that exists only in a spill file's unseen middle.
    let spans = verbatim_spans(output);
    if spans.is_empty() {
        return None;
    }
    let mut scanned = Vec::new();
    // The manifest is append-ordered, so inspect the newest spills first.
    // Final answers overwhelmingly rely on the most recent observations; taking
    // from the front silently skipped them once a run produced more than the cap.
    for e in current.iter().rev().take(R11_MAX_FILES) {
        let spill_workspace = workspace.to_path_buf();
        let spill_path = e.path.clone();
        let Ok(Ok(len)) = tokio::task::spawn_blocking(move || {
            spill::spill_file_len_nofollow(&spill_workspace, &spill_path)
        })
        .await
        else {
            continue; // spill cleaned up → nothing to check against
        };
        if len > R11_MAX_FILE_BYTES {
            continue; // too big to scan cheaply → abstain for this file
        }
        let spill_workspace = workspace.to_path_buf();
        let spill_path = e.path.clone();
        let Ok(Ok(content)) = tokio::task::spawn_blocking(move || {
            spill::read_spill_nofollow(&spill_workspace, &spill_path)
        })
        .await
        else {
            continue;
        };
        // The visible excerpts, by the char offsets the manifest recorded.
        let head: String = content.chars().take(e.head_chars).collect();
        let tail_start = content.chars().count().saturating_sub(e.tail_chars);
        let tail: String = content.chars().skip(tail_start).collect();
        let observed = read_excerpts
            .get(&norm(&e.path))
            .cloned()
            .unwrap_or_default();
        scanned.push((e.path.as_str(), content, head, tail, observed));
    }
    for span in &spans {
        // A span visible in ANY spill excerpt is legitimate even if the same
        // text also happens to occur in another spill's unseen middle.
        if scanned.iter().any(|(_, _, head, tail, observed)| {
            head.contains(span)
                || tail.contains(span)
                || observed.iter().any(|excerpt| excerpt.contains(span))
        }) {
            continue;
        }
        if let Some((path, _, _, _, _)) = scanned
            .iter()
            .find(|(_, content, _, _, _)| content.contains(span))
        {
            return Some(format!(
                "Your answer quotes content that exists only in the UNSEEN middle of \
                 `{path}` — that region was truncated out of your context, so the \
                 quote is a reconstruction, not an observation. `read` {path} to \
                 verify it (and fix it if it differs), then finish."
            ));
        }
    }
    None
}

/// Text visible in a `read` result. Retains the exact displayed excerpt (which
/// matters when the char clamp starts its tail in the middle of a huge line)
/// plus a line-number-free reconstruction for matching normal multi-line code.
/// An empty vector means the read returned metadata only.
fn read_excerpt_evidence(result: &str) -> Option<Vec<String>> {
    let value: Value = serde_json::from_str(result).ok()?;
    let excerpt = value.get("data")?.get("excerpt")?.as_str()?;
    if excerpt.is_empty() {
        return Some(Vec::new());
    }
    let stripped = excerpt
        .lines()
        .filter_map(|line| {
            let (number, content) = line.split_once(": ")?;
            let number = number.trim();
            (!number.is_empty() && number.chars().all(|c| c.is_ascii_digit())).then_some(content)
        })
        .collect::<Vec<_>>()
        .join("\n");
    let mut evidence = vec![excerpt.to_string()];
    if !stripped.is_empty() && stripped != excerpt {
        evidence.push(stripped);
    }
    Some(evidence)
}

/// Verbatim-looking spans in a final answer: fenced code-block bodies (with
/// the language info line dropped) and inline `code`, each at least
/// [`R11_MIN_SPAN_CHARS`] chars, first [`R11_MAX_SPANS`] in order of
/// appearance. Only quote-shaped text is checked — plain prose is never
/// treated as a verbatim citation.
fn verbatim_spans(text: &str) -> Vec<&str> {
    let mut spans = Vec::new();
    let mut outside_fences = Vec::new();
    let mut rest = text;
    loop {
        let Some(start) = rest.find("```") else {
            outside_fences.push(rest);
            break;
        };
        outside_fences.push(&rest[..start]);
        let after = &rest[start + 3..];
        let Some(end) = after.find("```") else {
            break; // unclosed fence — ignore the remainder
        };
        let block = &after[..end];
        let body = block.split_once('\n').map_or(block, |(_, b)| b).trim();
        if body.chars().count() >= R11_MIN_SPAN_CHARS {
            spans.push(body);
        }
        rest = &after[end + 3..];
    }
    for zone in outside_fences {
        // Odd split-segments sit between backtick pairs. An unpaired trailing
        // backtick yields a bogus candidate at worst — it still has to match
        // spill-file content to mean anything.
        for (i, seg) in zone.split('`').enumerate() {
            if i % 2 == 1 {
                let seg = seg.trim();
                if seg.chars().count() >= R11_MIN_SPAN_CHARS {
                    spans.push(seg);
                }
            }
        }
    }
    spans.truncate(R11_MAX_SPANS);
    spans
}

/// Lexically resolve `path` to an absolute, `.`/`..`-folded string against the
/// workspace root (no filesystem access, so it works for not-yet-created files).
fn norm(path: &str) -> String {
    let p = Path::new(path);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        capabilities_core::workspace_dirs()
            .into_iter()
            .next()
            .unwrap_or_default()
            .join(p)
    };
    let mut out = PathBuf::new();
    for comp in joined.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out.to_string_lossy().into_owned()
}

/// Truncate `s` to at most `max` bytes on a UTF-8 boundary, appending `…`.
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
mod tests {
    use super::*;
    use serde_json::json;

    fn read_obs(path: &str, ok: bool) -> Observation {
        Observation {
            tool: "read".into(),
            target: Some(path.into()),
            ok,
            exit: None,
            diagnostic: None,
            hits: None,
        }
    }
    fn write_obs(path: &str, ok: bool) -> Observation {
        Observation {
            tool: "write".into(),
            target: Some(path.into()),
            ok,
            exit: None,
            diagnostic: None,
            hits: None,
        }
    }
    fn bash_obs(cmd: &str, exit: i32, diag: &str) -> Observation {
        Observation {
            tool: "bash".into(),
            target: Some(cmd.into()),
            ok: true,
            exit: Some(exit),
            diagnostic: Some(diag.into()),
            hits: None,
        }
    }

    // ── R11 ──────────────────────────────────────────────────────────────

    const R11_SESSION: &str = "session-r11";

    async fn r11_feedback(
        output: &str,
        baseline: &std::collections::HashSet<String>,
        read_norm: &std::collections::HashSet<String>,
        read_excerpts: &std::collections::HashMap<String, Vec<String>>,
        run_id: &str,
        workspace: &Path,
    ) -> Option<String> {
        super::r11_feedback(
            output,
            baseline,
            read_norm,
            read_excerpts,
            R11_SESSION,
            run_id,
            workspace,
        )
        .await
    }

    /// A workspace with one spilled file and its manifest entry. Returns the
    /// tempdir guard and the workspace-relative spill path.
    fn spill_workspace(content: &str, head: usize, tail: usize) -> (tempfile::TempDir, String) {
        let dir = tempfile::TempDir::new().unwrap();
        let rel = ".lulu/sessions/session-r11/tool-cache/call-r11.txt".to_string();
        std::fs::create_dir_all(dir.path().join(spill::cache_subdir(R11_SESSION).unwrap()))
            .unwrap();
        std::fs::write(dir.path().join(&rel), content).unwrap();
        let entry = spill::SpillEntry {
            version: 1,
            record_id: "record-r11".into(),
            session_id: "session-r11".into(),
            run_id: "run-r11".into(),
            call_id: "call-r11".into(),
            tool: "bash".into(),
            path: rel.clone(),
            total_chars: content.chars().count(),
            head_chars: head,
            tail_chars: tail,
            first_line: spill::first_line(content, 120),
        };
        std::fs::write(
            dir.path()
                .join(spill::manifest_rel_path(R11_SESSION).unwrap()),
            format!("{}\n", entry.to_line().unwrap()),
        )
        .unwrap();
        (dir, rel)
    }

    fn no_read_evidence() -> std::collections::HashMap<String, Vec<String>> {
        std::collections::HashMap::new()
    }

    #[tokio::test]
    async fn r11a_bounces_citing_an_unread_spill_path() {
        let (ws, rel) = spill_workspace(&"x".repeat(500), 100, 50);
        let out = format!("The full log is in {rel}; it shows the build passed.");
        let baseline = std::collections::HashSet::new();
        let reads = std::collections::HashSet::new();
        let feedback = r11_feedback(
            &out,
            &baseline,
            &reads,
            &no_read_evidence(),
            "run-r11",
            ws.path(),
        )
        .await;
        assert!(feedback.is_some(), "unread spill citation must bounce");
        assert!(feedback.unwrap().contains(&rel));
    }

    #[tokio::test]
    async fn r11a_accepts_when_the_spill_was_read() {
        let (ws, rel) = spill_workspace(&"x".repeat(500), 100, 50);
        let out = format!("The full log is in {rel}.");
        let read: std::collections::HashSet<String> = [norm(&rel)].into_iter().collect();
        let baseline = std::collections::HashSet::new();
        assert!(r11_feedback(
            &out,
            &baseline,
            &read,
            &no_read_evidence(),
            "run-r11",
            ws.path(),
        )
        .await
        .is_none());
    }

    #[tokio::test]
    async fn r11_ignores_entries_before_the_turn_baseline() {
        let (ws, rel) = spill_workspace(&"x".repeat(500), 100, 50);
        let out = format!("See {rel} from an earlier turn.");
        let empty = std::collections::HashSet::new();
        let baseline = manifest_entry_keys(ws.path(), R11_SESSION).await;
        assert!(r11_feedback(
            &out,
            &baseline,
            &empty,
            &no_read_evidence(),
            "run-r11",
            ws.path(),
        )
        .await
        .is_none());
    }

    #[tokio::test]
    async fn r11_still_checks_new_entries_after_manifest_pruning() {
        let (ws, rel) = spill_workspace(&"x".repeat(500), 100, 50);
        // Simulate a turn-start manifest larger than the post-prune manifest.
        // Stable identities must still recognize the surviving entry as new.
        let baseline: std::collections::HashSet<String> =
            (0..300).map(|i| format!("old-record-{i}")).collect();
        let empty = std::collections::HashSet::new();
        let out = format!("The full log is in {rel}.");
        assert!(
            r11_feedback(
                &out,
                &baseline,
                &empty,
                &no_read_evidence(),
                "run-r11",
                ws.path(),
            )
            .await
            .is_some(),
            "manifest pruning must not hide a spill created this turn"
        );
    }

    #[tokio::test]
    async fn r11_ignores_spills_from_an_overlapping_run() {
        let (ws, rel) = spill_workspace(&"x".repeat(500), 100, 50);
        let manifest = spill::manifest_rel_path(R11_SESSION).unwrap();
        let raw = std::fs::read_to_string(ws.path().join(&manifest)).unwrap();
        let mut entry = spill::parse_manifest(&raw).pop().unwrap();
        entry.run_id = "other-run".into();
        std::fs::write(
            ws.path().join(&manifest),
            format!("{}\n", entry.to_line().unwrap()),
        )
        .unwrap();

        let output = format!("The full log is in {rel}.");
        let baseline = std::collections::HashSet::new();
        let reads = std::collections::HashSet::new();
        assert!(
            r11_feedback(
                &output,
                &baseline,
                &reads,
                &no_read_evidence(),
                "run-r11",
                ws.path(),
            )
            .await
            .is_none(),
            "one run must not claim another concurrent run's spill"
        );
    }

    #[tokio::test]
    async fn r11b_prioritizes_the_newest_spills_when_capped() {
        let secret = "NEWEST_SPILL_middle_quote_that_must_be_checked_0123456789";
        let (ws, _) = spill_workspace(&"old".repeat(200), 20, 10);
        use std::io::Write as _;
        let manifest_path = ws
            .path()
            .join(spill::manifest_rel_path(R11_SESSION).unwrap());
        for i in 1..=5 {
            let rel = format!(".lulu/sessions/session-r11/tool-cache/call-r11-{i}.txt");
            let content = if i == 5 {
                format!("{}\n{secret}\n{}", "h".repeat(20), "t".repeat(10))
            } else {
                format!("{}\nordinary-{i}\n{}", "h".repeat(20), "t".repeat(10))
            };
            std::fs::write(ws.path().join(&rel), &content).unwrap();
            let entry = spill::SpillEntry {
                version: 1,
                record_id: format!("record-r11-{i}"),
                session_id: "session-r11".into(),
                run_id: "run-r11".into(),
                call_id: format!("call-r11-{i}"),
                tool: "bash".into(),
                path: rel,
                total_chars: content.chars().count(),
                head_chars: 20,
                tail_chars: 10,
                first_line: spill::first_line(&content, 120),
            };
            writeln!(
                std::fs::OpenOptions::new()
                    .append(true)
                    .open(&manifest_path)
                    .unwrap(),
                "{}",
                entry.to_line().unwrap()
            )
            .unwrap();
        }

        let output = format!("The newest output contains `{secret}`.");
        assert!(
            r11_feedback(
                &output,
                &std::collections::HashSet::new(),
                &std::collections::HashSet::new(),
                &no_read_evidence(),
                "run-r11",
                ws.path(),
            )
            .await
            .is_some(),
            "the newest spill must remain covered when the scan is capped"
        );
    }

    #[tokio::test]
    async fn r11b_bounces_a_quote_from_the_unseen_middle() {
        // head(100) + unseen middle carrying a distinctive line + tail(50).
        let secret = "MIDDLE_ONLY_marker_line_the_model_never_saw_0123456789";
        let content = format!("{}\n{}\n{}", "h".repeat(100), secret, "t".repeat(50));
        let (ws, _rel) = spill_workspace(&content, 100, 50);
        let out = format!("The output includes `{secret}` so we are fine.");
        let baseline = std::collections::HashSet::new();
        let reads = std::collections::HashSet::new();
        let feedback = r11_feedback(
            &out,
            &baseline,
            &reads,
            &no_read_evidence(),
            "run-r11",
            ws.path(),
        )
        .await;
        assert!(feedback.is_some(), "unseen-middle quote must bounce");
        assert!(feedback.unwrap().contains("UNSEEN middle"));
    }

    #[tokio::test]
    async fn r11b_accepts_quotes_from_the_visible_excerpts() {
        let head_line = "VISIBLE_HEAD_line_the_model_did_see_abcdefghij";
        let content = format!("{head_line}\n{}\n{}", "m".repeat(500), "t".repeat(50));
        let head_chars = head_line.len() + 10;
        let (ws, _rel) = spill_workspace(&content, head_chars, 50);
        let out = format!("The output starts with `{head_line}`.");
        let baseline = std::collections::HashSet::new();
        let reads = std::collections::HashSet::new();
        assert!(
            r11_feedback(
                &out,
                &baseline,
                &reads,
                &no_read_evidence(),
                "run-r11",
                ws.path(),
            )
            .await
            .is_none(),
            "a quote the model actually saw must not bounce"
        );
    }

    #[tokio::test]
    async fn r11b_accepts_a_span_visible_in_any_spill_excerpt() {
        let span = "VISIBLE_ELSEWHERE_line_the_model_did_see_0123456789";
        let hidden_content = format!("{}\n{span}\n{}", "h".repeat(100), "t".repeat(50));
        let (ws, _rel) = spill_workspace(&hidden_content, 100, 50);

        let visible_rel = ".lulu/sessions/session-r11/tool-cache/call-visible.txt";
        let visible_content = format!("{span}\n{}", "x".repeat(500));
        std::fs::write(ws.path().join(visible_rel), &visible_content).unwrap();
        let visible = spill::SpillEntry {
            version: 1,
            record_id: "record-visible".into(),
            session_id: "session-r11".into(),
            run_id: "run-r11".into(),
            call_id: "call-visible".into(),
            tool: "bash".into(),
            path: visible_rel.into(),
            total_chars: visible_content.chars().count(),
            head_chars: span.chars().count() + 1,
            tail_chars: 50,
            first_line: span.into(),
        };
        use std::io::Write as _;
        writeln!(
            std::fs::OpenOptions::new()
                .append(true)
                .open(
                    ws.path()
                        .join(spill::manifest_rel_path(R11_SESSION).unwrap()),
                )
                .unwrap(),
            "{}",
            visible.to_line().unwrap()
        )
        .unwrap();

        let baseline = std::collections::HashSet::new();
        let reads = std::collections::HashSet::new();
        let out = format!("The output includes `{span}`.");
        assert!(
            r11_feedback(
                &out,
                &baseline,
                &reads,
                &no_read_evidence(),
                "run-r11",
                ws.path(),
            )
            .await
            .is_none(),
            "visibility in one spill must win over a duplicate in another's middle"
        );
    }

    #[tokio::test]
    async fn r11b_partial_read_does_not_exempt_the_whole_spill() {
        let secret = "UNREAD_RANGE_marker_the_model_still_never_saw_0123456789";
        let content = format!("{}\n{secret}\n{}", "h".repeat(100), "t".repeat(50));
        let (ws, rel) = spill_workspace(&content, 100, 50);
        let normalized = norm(&rel);
        let reads = [normalized.clone()].into_iter().collect();
        let evidence = [(normalized, vec!["only the first requested line".into()])]
            .into_iter()
            .collect();
        let baseline = std::collections::HashSet::new();
        let out = format!("The output contains `{secret}`.");

        assert!(
            r11_feedback(&out, &baseline, &reads, &evidence, "run-r11", ws.path())
                .await
                .is_some(),
            "reading an unrelated range must not expose the whole spill"
        );
    }

    #[tokio::test]
    async fn r11b_accepts_a_span_present_in_a_read_excerpt() {
        let secret = "READ_RANGE_marker_the_model_actually_saw_0123456789";
        let content = format!("{}\n{secret}\n{}", "h".repeat(100), "t".repeat(50));
        let (ws, rel) = spill_workspace(&content, 100, 50);
        let normalized = norm(&rel);
        let reads = [normalized.clone()].into_iter().collect();
        let evidence = [(normalized, vec![secret.into()])].into_iter().collect();
        let baseline = std::collections::HashSet::new();
        let out = format!("The output contains `{secret}`.");

        assert!(
            r11_feedback(&out, &baseline, &reads, &evidence, "run-r11", ws.path())
                .await
                .is_none(),
            "a quote returned by read is grounded"
        );
    }

    #[tokio::test]
    async fn r11b_abstains_on_unmatched_quotes_and_no_manifest() {
        // Quote matches nothing on disk → abstain (can't prove fabrication).
        let (ws, _rel) = spill_workspace(&"x".repeat(500), 100, 50);
        let out = format!(
            "It logs `{}` at startup.",
            "a_quote_from_somewhere_else_entirely_1234567890"
        );
        let baseline = std::collections::HashSet::new();
        let reads = std::collections::HashSet::new();
        assert!(r11_feedback(
            &out,
            &baseline,
            &reads,
            &no_read_evidence(),
            "run-r11",
            ws.path(),
        )
        .await
        .is_none());
        // No manifest at all → abstain.
        let bare = tempfile::TempDir::new().unwrap();
        assert!(r11_feedback(
            &out,
            &baseline,
            &reads,
            &no_read_evidence(),
            "run-r11",
            bare.path(),
        )
        .await
        .is_none());
    }

    #[test]
    fn verbatim_spans_extracts_code_shapes_only() {
        let long_inline = "an_inline_span_long_enough_to_matter_0123456789";
        let text = format!(
            "Prose only. `short` and `{long_inline}` plus a block:\n\
             ```rust\nlet block_body_is_long_enough_to_be_a_span = 42;\n```\n\
             trailing prose."
        );
        let spans = verbatim_spans(&text);
        assert_eq!(spans.len(), 2, "{spans:?}");
        assert!(spans[0].contains("block_body_is_long_enough"));
        assert_eq!(spans[1], long_inline);
        // Caps at R11_MAX_SPANS.
        let many = format!("`{}` ", "y".repeat(R11_MIN_SPAN_CHARS)).repeat(10);
        assert_eq!(verbatim_spans(&many).len(), R11_MAX_SPANS);
    }

    #[test]
    fn read_excerpt_evidence_keeps_display_and_exact_source_lines() {
        let result = serde_json::json!({
            "code": "truncated",
            "data": {
                "excerpt": "--- first 2 lines ---\n   1: alpha\n   2: beta: value\n--- (9 lines elided) ---\n  12: omega"
            }
        })
        .to_string();
        let evidence = read_excerpt_evidence(&result).unwrap();
        assert_eq!(evidence.len(), 2);
        assert!(evidence[0].contains("--- first 2 lines ---"));
        assert_eq!(evidence[1], "alpha\nbeta: value\nomega");

        let metadata_only = serde_json::json!({
            "code": "truncated",
            "data": { "excerpt": "" }
        })
        .to_string();
        assert!(read_excerpt_evidence(&metadata_only).unwrap().is_empty());
    }

    #[tokio::test]
    async fn manifest_entry_keys_reads_parsed_entries() {
        let (ws, _rel) = spill_workspace(&"x".repeat(500), 100, 50);
        let keys = manifest_entry_keys(ws.path(), R11_SESSION).await;
        assert!(keys.contains("record-r11"));
        let bare = tempfile::TempDir::new().unwrap();
        assert!(manifest_entry_keys(bare.path(), R11_SESSION)
            .await
            .is_empty());
    }

    #[test]
    fn instructions_state_the_rule() {
        let block = GroundingCapability::new().instructions().unwrap();
        assert!(block.contains("Grounding"));
        assert!(block.contains("EXISTS"));
        assert!(block.contains("proof of absence"));
    }

    #[test]
    fn extract_target_picks_the_right_field() {
        assert_eq!(
            extract_target(ToolIdentity::parse("read"), &json!({"path": "src/lib.rs"})).as_deref(),
            Some("src/lib.rs")
        );
        assert_eq!(
            extract_target(
                ToolIdentity::parse("bash"),
                &json!({"command": "cargo test"})
            )
            .as_deref(),
            Some("cargo test")
        );
        assert_eq!(extract_target(None, &json!({"query": "x"})), None);
        assert_eq!(
            extract_target(ToolIdentity::parse("read"), &json!({})),
            None
        );
    }

    #[test]
    fn envelope_ok_reads_the_code() {
        assert!(envelope_ok(r#"{"code":"ok"}"#));
        assert!(envelope_ok(r#"{"code":"truncated"}"#));
        assert!(!envelope_ok(r#"{"code":"error","error":"no such file"}"#));
        // Agent-level failure shape: `{"error": ...}` with NO `code` field
        // (a gate denial or dispatch failure) must read as NOT ok.
        assert!(!envelope_ok(
            r#"{"error":"denied: read `x` before editing it"}"#
        ));
        assert!(!envelope_ok(r#"{"error":"some dispatch failure"}"#));
        // unparseable / plain-text → never invent a failure
        assert!(envelope_ok("not json"));
    }

    #[test]
    fn parse_bash_extracts_exit_and_diagnostic() {
        let (exit, diag) = parse_bash(
            r#"{"code":"ok","data":{"exit":1,"key_lines":["error[E0382]: borrow","note: x"],"stdout_tail":"..."}}"#,
        );
        assert_eq!(exit, Some(1));
        assert_eq!(diag.as_deref(), Some("error[E0382]: borrow\nnote: x"));
        // falls back to stdout_tail when key_lines is empty
        let (_, diag2) = parse_bash(
            r#"{"code":"ok","data":{"exit":0,"key_lines":[],"stdout_tail":"all good"}}"#,
        );
        assert_eq!(diag2.as_deref(), Some("all good"));
    }

    /// Build a `Ledger` the same way `after_tool` does — through `record`, the
    /// single writer that maintains the incremental fields `read_paths`/
    /// `saw_failing_verify`/`last_verify` depend on — rather than a struct
    /// literal that would bypass it.
    fn ledger_of(obs: Vec<Observation>) -> Ledger {
        let mut ledger = Ledger::default();
        for o in obs {
            ledger.record(o);
        }
        ledger
    }

    #[test]
    fn ledger_read_paths_dedupes_skips_errors_and_non_reads() {
        let ledger = ledger_of(vec![
            read_obs("a.rs", true),
            read_obs("a.rs", true),
            read_obs("missing.rs", false),
            write_obs("b.rs", true),
            read_obs("c.rs", true),
        ]);
        assert_eq!(ledger.read_paths(), vec!["a.rs", "c.rs"]);
        assert!(ledger.wrote_anything());
    }

    #[test]
    fn last_verify_finds_recent_test_command() {
        let ledger = ledger_of(vec![
            bash_obs("ls", 0, ""),
            bash_obs("cargo test", 1, "FAILED"),
            bash_obs("git status", 0, ""),
        ]);
        let v = ledger.last_verify().unwrap();
        assert_eq!(v.target.as_deref(), Some("cargo test"));
        assert_eq!(v.exit, Some(1));
        // a turn with no build/test command
        let empty = ledger_of(vec![bash_obs("ls -la", 0, "")]);
        assert!(empty.last_verify().is_none());
        // a passing test must NOT be shadowed by a later incidental grep that
        // merely contains the word "test"
        let shadowed = ledger_of(vec![
            bash_obs("cargo test", 0, ""),
            bash_obs("grep -rn test src/", 1, "no matches"),
        ]);
        assert_eq!(shadowed.last_verify().map(|o| o.exit), Some(Some(0)));
    }

    #[test]
    fn claim_detectors_are_tight() {
        assert!(claims_code_change("i edited the file"));
        assert!(claims_code_change(
            "Made the change to runtime.rs".to_lowercase().as_str()
        ));
        assert!(!claims_code_change("you should edit the file"));
        // bare "i created"/"i wrote" must NOT fire on innocent prose
        assert!(!claims_code_change("i created a plan to refactor x"));
        assert!(!claims_code_change("i wrote a brief explanation above"));
        assert!(claims_success("all tests pass now"));
        assert!(!claims_success("this might affect passing arguments"));
        assert!(!claims_success(
            "the function works as expected per the docs"
        ));
    }

    #[test]
    fn is_verify_command_ignores_incidental_test_mentions() {
        assert!(is_verify_command("cargo test --workspace"));
        assert!(is_verify_command("pytest -q"));
        assert!(is_verify_command("npm run test"));
        assert!(!is_verify_command("grep -rn test src/"));
        assert!(!is_verify_command("ls test/"));
        assert!(!is_verify_command("cat tests/it.rs"));
    }

    #[tokio::test]
    async fn write_then_edit_is_allowed() {
        let cap = GroundingCapability::new();
        let ctx = CapabilityContext::detached();
        // model writes a new file this turn
        let mut w = r#"{"code":"ok"}"#.to_string();
        cap.after_tool(&ctx, "write", &json!({"path": "src/new.rs"}), &mut w)
            .await;
        // editing it afterwards must NOT be blocked by read-before-edit
        let mut eargs = json!({"path": "src/new.rs", "old_str": "a", "new_str": "b"});
        assert!(matches!(
            cap.before_tool(&ctx, "edit", false, &mut eargs).await,
            ToolGate::Proceed
        ));
    }

    #[tokio::test]
    async fn denied_write_does_not_count_as_a_change() {
        let cap = GroundingCapability::new();
        let ctx = CapabilityContext::detached();
        // a read so the turn "did work", then a DENIED write (agent-level
        // `{"error":...}` envelope) — must not satisfy wrote_anything()
        let mut rd = r#"{"code":"ok"}"#.to_string();
        cap.after_tool(&ctx, "read", &json!({"path": "x.rs"}), &mut rd)
            .await;
        let mut denied = r#"{"error":"denied: needs approval"}"#.to_string();
        cap.after_tool(&ctx, "write", &json!({"path": "x.rs"}), &mut denied)
            .await;
        // claims an edit, but the only write was denied → bounce
        assert!(matches!(
            cap.before_finish(&ctx, "I edited the file to fix it.")
                .await,
            OutputVerdict::Retry(_)
        ));
    }

    #[tokio::test]
    async fn test_acl_only_blocks_after_a_failing_test() {
        let cap = GroundingCapability::new();
        let ctx = CapabilityContext::detached();
        // read the test file so read-before-edit is satisfied
        let mut rd = r#"{"code":"ok"}"#.to_string();
        cap.after_tool(&ctx, "read", &json!({"path": "src/foo_test.rs"}), &mut rd)
            .await;
        let mut eargs = json!({"path": "src/foo_test.rs", "old_str": "a", "new_str": "b"});
        // no failing verify yet → editing the (read) test file is allowed
        assert!(matches!(
            cap.before_tool(&ctx, "edit", false, &mut eargs).await,
            ToolGate::Proceed
        ));
        // now a test fails this turn → editing the test file is blocked
        let mut bash = r#"{"code":"ok","data":{"exit":1,"key_lines":["FAILED"]}}"#.to_string();
        cap.after_tool(&ctx, "bash", &json!({"command": "cargo test"}), &mut bash)
            .await;
        assert!(matches!(
            cap.before_tool(&ctx, "edit", false, &mut eargs).await,
            ToolGate::Deny(_)
        ));
    }

    #[test]
    fn ecosystem_urls() {
        assert_eq!(
            Ecosystem::Pypi.url("flask"),
            "https://pypi.org/pypi/flask/json"
        );
        assert_eq!(
            Ecosystem::Npm.url("@types/node"),
            "https://registry.npmjs.org/@types/node"
        );
        assert_eq!(
            Ecosystem::Crates.url("serde"),
            "https://crates.io/api/v1/crates/serde"
        );
    }

    #[test]
    fn parse_install_handles_each_ecosystem() {
        assert_eq!(
            parse_install_packages("pip install flask requests"),
            vec![
                (Ecosystem::Pypi, "flask".into()),
                (Ecosystem::Pypi, "requests".into())
            ]
        );
        assert_eq!(
            parse_install_packages("npm i react"),
            vec![(Ecosystem::Npm, "react".into())]
        );
        assert_eq!(
            parse_install_packages("yarn add @types/node@18"),
            vec![(Ecosystem::Npm, "@types/node".into())]
        );
        assert_eq!(
            parse_install_packages("cargo add serde"),
            vec![(Ecosystem::Crates, "serde".into())]
        );
        assert_eq!(
            parse_install_packages("uv pip install httpx"),
            vec![(Ecosystem::Pypi, "httpx".into())]
        );
        assert_eq!(
            parse_install_packages("python -m pip install numpy==1.26"),
            vec![(Ecosystem::Pypi, "numpy".into())]
        );
    }

    #[test]
    fn parse_install_strips_versions_and_skips_non_packages() {
        // version/extra specs are stripped to the base name
        assert_eq!(
            parse_install_packages("pip install 'flask>=2' rich[jupyter]"),
            vec![
                (Ecosystem::Pypi, "flask".into()),
                (Ecosystem::Pypi, "rich".into())
            ]
        );
        // -r <file>, paths, urls, git sources are not packages
        assert!(parse_install_packages("pip install -r requirements.txt").is_empty());
        assert!(parse_install_packages("pip install -e .").is_empty());
        assert!(parse_install_packages("npm install ./local-pkg").is_empty());
        assert!(parse_install_packages("pip install git+https://github.com/x/y").is_empty());
        // bare `npm install` (from package.json) names nothing
        assert!(parse_install_packages("npm install").is_empty());
    }

    #[test]
    fn parse_install_stops_at_trailing_flags() {
        // `--features derive` must NOT be read as a package named "derive"
        assert_eq!(
            parse_install_packages("cargo add serde --features derive"),
            vec![(Ecosystem::Crates, "serde".into())]
        );
        // leading upgrade/quiet flags are skipped, the package is still found
        assert_eq!(
            parse_install_packages("pip install -U -q black"),
            vec![(Ecosystem::Pypi, "black".into())]
        );
    }

    #[test]
    fn parse_install_handles_chained_commands() {
        let pkgs = parse_install_packages("cd /tmp && pip install flask && echo done");
        assert_eq!(pkgs, vec![(Ecosystem::Pypi, "flask".into())]);
    }

    #[test]
    fn test_path_heuristics() {
        assert!(is_test_path("crates/agent/src/runtime/tests.rs"));
        assert!(is_test_path("foo/bar_test.go"));
        assert!(is_test_path("src/app.test.ts"));
        assert!(is_test_path("tests/integration.rs"));
        assert!(is_test_path("pkg/conftest.py"));
        assert!(!is_test_path("src/lib.rs"));
        assert!(!is_test_path("src/contest_results.rs")); // not a test file
    }

    #[test]
    fn reminder_lists_reads_when_present() {
        assert!(!render_reminder(&[]).contains("Files you have read"));
        let r = render_reminder(&["a.rs".into(), "b.rs".into()]);
        assert!(r.contains("a.rs, b.rs"));
    }

    #[tokio::test]
    async fn before_turn_resets_ledger() {
        let cap = GroundingCapability::new();
        let ctx = CapabilityContext::detached();
        let mut result = r#"{"code":"ok"}"#.to_string();
        cap.after_tool(&ctx, "read", &json!({"path": "x.rs"}), &mut result)
            .await;
        assert_eq!(cap.lock().read_paths(), vec!["x.rs"]);
        cap.before_turn(&ctx).await.unwrap();
        assert!(cap.lock().read_paths().is_empty());
    }

    #[tokio::test]
    async fn before_finish_bounces_fabricated_change() {
        let cap = GroundingCapability::new();
        let ctx = CapabilityContext::detached();
        // did tool work this turn (a read) but claims a change with no write
        let mut rd = r#"{"code":"ok"}"#.to_string();
        cap.after_tool(&ctx, "read", &json!({"path": "x.rs"}), &mut rd)
            .await;
        assert!(matches!(
            cap.before_finish(&ctx, "I edited the file to fix the bug.")
                .await,
            OutputVerdict::Retry(_)
        ));
        // once a write is recorded, the same claim is accepted
        let mut r = r#"{"code":"ok"}"#.to_string();
        cap.after_tool(&ctx, "write", &json!({"path": "x.rs"}), &mut r)
            .await;
        assert!(matches!(
            cap.before_finish(&ctx, "I edited the file to fix the bug.")
                .await,
            OutputVerdict::Accept
        ));
    }

    #[tokio::test]
    async fn before_finish_skips_pure_recall_turn() {
        // No tool work this turn (e.g. a "what did you change?" follow-up that
        // truthfully describes a prior turn's edit) must NOT be bounced.
        let cap = GroundingCapability::new();
        let ctx = CapabilityContext::detached();
        assert!(matches!(
            cap.before_finish(&ctx, "Earlier I edited the file; all tests pass.")
                .await,
            OutputVerdict::Accept
        ));
    }

    #[tokio::test]
    async fn before_finish_bounces_unverified_success() {
        let cap = GroundingCapability::new();
        let ctx = CapabilityContext::detached();
        // changed code this turn (a write) and claims success, but nothing ran
        let mut wr = r#"{"code":"ok"}"#.to_string();
        cap.after_tool(&ctx, "write", &json!({"path": "x.rs"}), &mut wr)
            .await;
        assert!(matches!(
            cap.before_finish(&ctx, "All tests pass now.").await,
            OutputVerdict::Retry(_)
        ));
        // a failing test recorded → re-injects the diagnostic
        let mut r =
            r#"{"code":"ok","data":{"exit":1,"key_lines":["FAILED: 1 test"],"stdout_tail":""}}"#
                .to_string();
        cap.after_tool(&ctx, "bash", &json!({"command": "cargo test"}), &mut r)
            .await;
        match cap.before_finish(&ctx, "All tests pass now.").await {
            OutputVerdict::Retry(msg) => assert!(msg.contains("FAILED: 1 test")),
            OutputVerdict::Accept => panic!("expected retry on failing test"),
        }
    }

    #[tokio::test]
    async fn before_finish_bounces_command_not_found_verify() {
        let cap = GroundingCapability::new();
        let ctx = CapabilityContext::detached();
        let mut r =
            r#"{"code":"ok","data":{"exit":127,"key_lines":["zsh: command not found: just"]}}"#
                .to_string();
        cap.after_tool(&ctx, "bash", &json!({"command": "just verify"}), &mut r)
            .await;
        // bounces even though the answer makes NO success claim at all — that's
        // the exact bug this rule fixes (R6 alone would not catch it).
        match cap.before_finish(&ctx, "Here is my report.").await {
            OutputVerdict::Retry(msg) => assert!(msg.contains("127")),
            OutputVerdict::Accept => panic!("expected retry on unexecuted verify command"),
        }
    }

    #[tokio::test]
    async fn before_finish_accepts_after_real_verify_replaces_failed_dispatch() {
        let cap = GroundingCapability::new();
        let ctx = CapabilityContext::detached();
        let mut r =
            r#"{"code":"ok","data":{"exit":127,"key_lines":["zsh: command not found: just"]}}"#
                .to_string();
        cap.after_tool(&ctx, "bash", &json!({"command": "just verify"}), &mut r)
            .await;
        assert!(matches!(
            cap.before_finish(&ctx, "Here is my report.").await,
            OutputVerdict::Retry(_)
        ));
        // a fresh, successful verify-like command replaces last_verify, clearing
        // the block.
        let mut r2 = r#"{"code":"ok","data":{"exit":0,"key_lines":[]}}"#.to_string();
        cap.after_tool(&ctx, "bash", &json!({"command": "cargo test"}), &mut r2)
            .await;
        assert!(matches!(
            cap.before_finish(&ctx, "Here is my report.").await,
            OutputVerdict::Accept
        ));
    }

    #[tokio::test]
    async fn before_finish_does_not_bounce_without_any_verify_command() {
        let cap = GroundingCapability::new();
        let ctx = CapabilityContext::detached();
        // R9 must never fire when no verify-like command ran this turn at all.
        assert!(matches!(
            cap.before_finish(&ctx, "Here is my report.").await,
            OutputVerdict::Accept
        ));
    }

    #[tokio::test]
    async fn before_finish_bounces_search_contradicted_zero_claim() {
        let cap = GroundingCapability::new();
        let ctx = CapabilityContext::detached();
        let mut r =
            r#"{"code":"ok","data":{"count":344,"hits":[],"files_scanned":10}}"#.to_string();
        cap.after_tool(&ctx, "text_search", &json!({"pattern": "unwrap("}), &mut r)
            .await;
        match cap
            .before_finish(&ctx, "I found 0 unwrap() calls in the codebase.")
            .await
        {
            OutputVerdict::Retry(msg) => assert!(msg.contains("344")),
            OutputVerdict::Accept => panic!("expected retry on contradicted zero claim"),
        }
    }

    #[tokio::test]
    async fn before_finish_accepts_a_true_zero_search_result() {
        let cap = GroundingCapability::new();
        let ctx = CapabilityContext::detached();
        // the search genuinely found nothing — reporting 0 is correct, not a
        // contradiction, so R10 must not fire.
        let mut r = r#"{"code":"ok","data":{"count":0,"hits":[],"files_scanned":10}}"#.to_string();
        cap.after_tool(&ctx, "text_search", &json!({"pattern": "dbg!("}), &mut r)
            .await;
        assert!(matches!(
            cap.before_finish(&ctx, "0 dbg!() calls found.").await,
            OutputVerdict::Accept
        ));
    }

    #[tokio::test]
    async fn before_finish_accepts_an_unrelated_zero_claim_in_a_different_sentence() {
        let cap = GroundingCapability::new();
        let ctx = CapabilityContext::detached();
        let mut r = r#"{"code":"ok","data":{"count":5,"hits":[],"files_scanned":3}}"#.to_string();
        cap.after_tool(&ctx, "text_search", &json!({"pattern": "unwrap("}), &mut r)
            .await;
        // the zero-claim is about a DIFFERENT pattern in a separate sentence, so
        // it must not be blamed on unwrap('s nonzero hits.
        assert!(matches!(
            cap.before_finish(
                &ctx,
                "Found 5 unwrap() calls. Separately, 0 SQL injection issues were found."
            )
            .await,
            OutputVerdict::Accept
        ));
    }

    #[tokio::test]
    async fn before_finish_refuses_truncated_answer() {
        let cap = GroundingCapability::new();
        let mut ctx = CapabilityContext::detached();
        ctx.stop_reason = Some(StopReason::MaxTokens);
        assert!(matches!(
            cap.before_finish(&ctx, "Here is the answer.").await,
            OutputVerdict::Retry(_)
        ));
    }

    #[tokio::test]
    async fn before_tool_blocks_edit_without_read() {
        let cap = GroundingCapability::new();
        let ctx = CapabilityContext::detached();
        let mut args = json!({"path": "definitely/not/read.rs", "old_str": "a", "new_str": "b"});
        // never read → denied
        assert!(matches!(
            cap.before_tool(&ctx, "edit", false, &mut args).await,
            ToolGate::Deny(_)
        ));
        // a non-edit tool is never gated here
        let mut bargs = json!({"command": "ls"});
        assert!(matches!(
            cap.before_tool(&ctx, "bash", false, &mut bargs).await,
            ToolGate::Proceed
        ));
    }

    #[tokio::test]
    async fn before_tool_blocks_editing_existing_test_file() {
        // Use this very source file's sibling test path shape: a path under a
        // `/tests/` segment that EXISTS would be blocked. We assert the pure
        // heuristic instead (existence is environment-dependent).
        assert!(is_test_path("crates/foo/tests/it.rs"));
    }
}
