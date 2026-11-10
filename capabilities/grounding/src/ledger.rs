use super::claims::is_verify_command;
use super::r11::norm_at;
use capabilities_core::{workspace_fs, ToolIdentity};
use std::path::Path;
use std::time::SystemTime;

/// Length and modification time of a file or folder: a cheap fingerprint that
/// changes when the file is rewritten by anything (a `bash` redirect, `sed
/// -i`, a formatter, `git checkout`), though not for a rewrite that keeps the
/// length and lands inside the file system's time resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Fingerprint {
    len: u64,
    modified: Option<SystemTime>,
}

impl Fingerprint {
    /// The fingerprint of `path` now; `None` when it cannot be examined (gone,
    /// unreadable, or a symlink, which is never followed).
    pub(super) fn of(path: &Path) -> Option<Self> {
        let metadata = workspace_fs::metadata_nofollow(path, "read file").ok()?;
        Some(Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }

    /// [`Self::of`] on a blocking thread, so the async worker never waits on
    /// the file system.
    pub(super) async fn of_blocking(path: String) -> Option<Self> {
        tokio::task::spawn_blocking(move || Self::of(Path::new(&path)))
            .await
            .ok()
            .flatten()
    }
}

/// A path read this turn and not changed by a `write` or `edit` since, with
/// the fingerprint of the file when it was read.
#[derive(Clone, Debug)]
pub(super) struct ReadCandidate {
    /// The path as the model spelled it.
    pub(super) shown: String,
    /// The path as the ledger keys it: absolute and normalized.
    pub(super) normalized: String,
    pub(super) fingerprint: Option<Fingerprint>,
}

impl ReadCandidate {
    /// Whether the file is still what it was when read: it can be examined
    /// and its fingerprint is the one taken then.
    fn is_unchanged(&self) -> bool {
        self.fingerprint
            .is_some_and(|read| Fingerprint::of(Path::new(&self.normalized)) == Some(read))
    }

    /// The paths, as the model spelled them, of the `candidates` whose file is
    /// still what it was when read. The files are examined together on one
    /// blocking thread; a lost thread lists nothing.
    pub(super) async fn unchanged_shown(candidates: Vec<Self>) -> Vec<String> {
        tokio::task::spawn_blocking(move || {
            candidates
                .into_iter()
                .filter(Self::is_unchanged)
                .map(|candidate| candidate.shown)
                .collect()
        })
        .await
        .unwrap_or_default()
    }
}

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
    /// A `write` that found the file holding exactly its content and wrote
    /// nothing. It is a call that succeeded and no change: not a write this
    /// turn, and not a reason to call a read of the file out of date.
    pub(super) unchanged: bool,
    /// Process exit code, for `bash` only.
    pub(super) exit: Option<i32>,
    /// Captured diagnostic (the end of the output), for `bash` only —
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
    /// long tool-heavy turn. See [`Ledger::unchanged_reads`]. Each entry is the
    /// path as the model spelled it and its normalized form.
    read_paths: Vec<(String, String)>,
    /// O(1) membership test backing the dedup above.
    read_paths_seen: std::collections::HashSet<String>,
    /// Normalized paths a `write` or `edit` changed (successfully) after the
    /// path's last successful `read` this run. A `read` takes a path out
    /// again: the model has the file as it is.
    changed_since_read: std::collections::HashSet<String>,
    /// What each read path looked like on disk when it was last read, by
    /// normalized path. A path whose file could not be examined then has none.
    /// The write/edit bookkeeping above cannot see a change made any other way
    /// (`sed -i`, a heredoc, a formatter, `git checkout`); a comparison with
    /// the file as it is now can.
    fingerprints: std::collections::HashMap<String, Fingerprint>,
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
                // Normalize once here (at record time) instead of once per
                // observation on every `gate_write` call.
                let normalized = norm_at(p, &self.workspace);
                if self.read_paths_seen.insert(p.to_string()) {
                    self.read_paths.push((p.to_string(), normalized.clone()));
                }
                self.changed_since_read.remove(&normalized);
                self.fingerprints.remove(&normalized);
                self.read_norm.insert(normalized);
            }
        }
        if obs.ok && !obs.unchanged && tool.is_some_and(ToolIdentity::writes_file) {
            if let Some(p) = obs.target.as_deref() {
                let normalized = norm_at(p, &self.workspace);
                self.changed_since_read.insert(normalized.clone());
                self.wrote_norm.insert(normalized);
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

    /// Distinct file paths successfully READ this run, first-seen order, less
    /// those a successful `write` or `edit` changed after their last read: the
    /// model's copy of such a file is out of date (the run loop supersedes its
    /// `read` result), so it is not one it has "read" any more. A path read
    /// again after the change is listed again. What `bash` or anything else
    /// did to the files is not known here: `before_request` compares each with
    /// the file on disk ([`ReadCandidate::is_unchanged`]).
    #[cfg(test)]
    pub(super) fn unchanged_reads(&self) -> Vec<String> {
        self.read_candidates(usize::MAX)
            .into_iter()
            .map(|candidate| candidate.shown)
            .collect()
    }

    /// `path` as the model spelled it, the way the ledger keys it.
    pub(super) fn normalize(&self, path: &str) -> String {
        norm_at(path, &self.workspace)
    }

    /// Remember what the file at `normalized` looked like when it was read.
    /// Called after [`Ledger::record`] of the successful `read`, which forgets
    /// the earlier one. A file that could not be examined has no fingerprint,
    /// and is never listed.
    pub(super) fn set_fingerprint(&mut self, normalized: String, fingerprint: Option<Fingerprint>) {
        if let Some(fingerprint) = fingerprint {
            self.fingerprints.insert(normalized, fingerprint);
        }
    }

    /// The first `limit` of [`Self::unchanged_reads`], each with its
    /// normalized path and the fingerprint taken when it was read: what
    /// `before_request` examines on disk, one file at a time, before it lists
    /// any of them.
    pub(super) fn read_candidates(&self, limit: usize) -> Vec<ReadCandidate> {
        self.read_paths
            .iter()
            .filter(|(_, normalized)| !self.changed_since_read.contains(normalized))
            .take(limit)
            .map(|(shown, normalized)| ReadCandidate {
                shown: shown.clone(),
                normalized: normalized.clone(),
                fingerprint: self.fingerprints.get(normalized).copied(),
            })
            .collect()
    }

    /// Whether a (normalized) path was successfully read this run. O(1) via the
    /// incrementally-maintained [`Self::read_norm`] set.
    pub(super) fn is_read(&self, normalized: &str) -> bool {
        self.read_norm.contains(normalized)
    }

    /// Whether any `write`/`edit` succeeded this run — the "you actually changed
    /// something" signal R5 checks claims against.
    pub(super) fn wrote_anything(&self) -> bool {
        self.observations.iter().any(|o| {
            o.ok && !o.unchanged
                && ToolIdentity::parse(&o.tool).is_some_and(ToolIdentity::writes_file)
        })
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
