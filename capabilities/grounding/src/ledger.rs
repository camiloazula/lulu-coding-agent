use super::claims::is_verify_command;
use super::r11::norm_at;
use capabilities_core::ToolIdentity;

/// One observed tool call this run — the ledger's atom.
#[derive(Clone, Debug)]
pub(super) struct Observation {
    /// Tool name (`read`, `write`, `edit`, `bash`, `text_search`, …).
    pub(super) tool: String,
    /// Primary subject: a path (`read`/`write`/`edit`/`repo_map`), a command
    /// (`bash`), or a pattern (`text_search`/`ast_search`). `None` otherwise.
    pub(super) target: Option<String>,
    /// Whether the call succeeded (envelope `code` != `"error"`).
    pub(super) ok: bool,
    /// Process exit code, for `bash` only.
    pub(super) exit: Option<i32>,
    /// Captured diagnostic (key error lines / stdout tail), for `bash` only —
    /// what R6 re-injects verbatim.
    pub(super) diagnostic: Option<String>,
    /// Hit count, for `text_search`/`ast_search` only — what R10 checks a
    /// count claim against.
    pub(super) hits: Option<SearchHits>,
}

/// What one search found: its hit count, and whether that count is the total.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SearchHits {
    pub(super) count: usize,
    /// `false` when the search stopped at its hit limit, or its result does
    /// not say: `count` is then only a floor, so a larger claim may be true.
    pub(super) complete: bool,
}

/// Per-run accumulation of observed facts. Written in `after_tool` (via
/// [`Ledger::record`]), read in `before_request`/`before_finish`, reset in
/// `before_turn`. Run-scoped == turn-scoped in lulu (one agent turn == one
/// agent run).
/// One `bash` call's command and the output it showed, as R11 evidence.
#[derive(Debug, Clone)]
pub(super) struct ShellView {
    /// The full command, not the length-capped ledger target: the spill path
    /// it names may sit past the cap.
    pub(super) command: String,
    /// See [`super::spill_evidence::shell_output_evidence`].
    pub(super) evidence: Vec<String>,
}

#[derive(Default, Debug)]
pub(super) struct Ledger {
    /// Primary workspace for this run, injected from `CapabilityContext`.
    pub(super) workspace: std::path::PathBuf,
    pub(super) observations: Vec<Observation>,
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
    pub(super) read_norm: std::collections::HashSet<String>,
    /// Exact source text actually returned by successful `read` calls, keyed
    /// by normalized path. Unlike `read_norm`, this is range/preview-aware:
    /// R11 uses it to prove a quoted span was visible rather than treating any
    /// read of the path as access to the whole file.
    pub(super) read_excerpts: std::collections::HashMap<String, Vec<String>>,
    /// What `bash` calls put in front of the model whole this run. Seeing a
    /// file through the shell never counts as reading it (the edit gate still
    /// wants a `read`), but it does count as having seen the text: R11 credits
    /// a view against the spill its command names.
    pub(super) shell_views: Vec<ShellView>,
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
    pub(super) manifest_baseline: std::collections::HashSet<String>,
    /// Where this run's session keeps its spill manifest; `None` without a
    /// session or a memory resource, which disables R11.
    pub(super) session_layout: Option<capabilities_core::SessionLayout>,
    /// Explicit owner of spills created by this agent run.
    pub(super) run_id: String,
}

impl Ledger {
    /// Append `obs` and update every incrementally-maintained field in one
    /// place — the single writer all of `Ledger`'s O(1) readers depend on.
    pub(super) fn record(&mut self, obs: Observation) {
        let tool = ToolIdentity::parse(&obs.tool);
        if obs.ok && tool == Some(ToolIdentity::Read) {
            if let Some(p) = obs.target.as_deref() {
                if self.read_paths_seen.insert(p.to_string()) {
                    self.read_paths.push(p.to_string());
                }
                // Normalize once here (at record time) instead of once per
                // observation on every `gate_write` call.
                self.read_norm.insert(norm_at(p, &self.workspace));
            }
        }
        if obs.ok && tool.is_some_and(ToolIdentity::writes_file) {
            if let Some(p) = obs.target.as_deref() {
                self.wrote_norm.insert(norm_at(p, &self.workspace));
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
    pub(super) fn read_paths(&self) -> Vec<&str> {
        self.read_paths.iter().map(String::as_str).collect()
    }

    /// Whether a (normalized) path was successfully read this run. O(1) via the
    /// incrementally-maintained [`Self::read_norm`] set.
    pub(super) fn is_read(&self, normalized: &str) -> bool {
        self.read_norm.contains(normalized)
    }

    /// Whether any `write`/`edit` succeeded this run — the "you actually changed
    /// something" signal R5 checks claims against.
    pub(super) fn wrote_anything(&self) -> bool {
        self.observations
            .iter()
            .any(|o| o.ok && ToolIdentity::parse(&o.tool).is_some_and(ToolIdentity::writes_file))
    }

    /// Whether a (normalized) path was successfully WRITTEN or EDITED this run.
    /// A file the model just wrote counts as grounded for a follow-up edit, so a
    /// write-then-edit flow isn't blocked by the read-before-edit gate.
    pub(super) fn wrote_path(&self, normalized: &str) -> bool {
        self.wrote_norm.contains(normalized)
    }

    /// Whether a build/test command FAILED this run (exit != 0) — the
    /// reward-hacking pressure under which editing a test file is suspect.
    pub(super) fn saw_failing_verify(&self) -> bool {
        self.saw_failing_verify
    }

    /// The most recent `bash` call that looks like a build/test command — what R6
    /// grounds a "tests pass" claim against (most recent = the latest known
    /// verification state).
    pub(super) fn last_verify(&self) -> Option<&Observation> {
        self.last_verify.as_ref()
    }

    /// `(pattern, hits)` for every `text_search`/`ast_search` call this run
    /// that reported a count — what R10 checks a count claim against.
    /// A plain scan (not incrementally maintained like `last_verify`): searches
    /// are rare per turn, so there's no hot-path cost to justify the extra
    /// bookkeeping the bash-exit fields carry.
    pub(super) fn searches(&self) -> impl Iterator<Item = (&str, SearchHits)> {
        self.observations.iter().filter_map(|o| {
            if !ToolIdentity::parse(&o.tool).is_some_and(ToolIdentity::is_search) {
                return None;
            }
            Some((o.target.as_deref().unwrap_or(""), o.hits?))
        })
    }
}
