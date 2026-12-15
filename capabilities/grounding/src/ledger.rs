use super::claims_pass::ProseFile;
use super::prose::Before;
use super::rules::missing_file::Listed;
use super::rules::unread_spill::norm_at;
use capabilities_core::history::ReadCoverage;
use capabilities_core::RecoverPoisonedLock;
use capabilities_core::{workspace_fs, SessionState, ToolIdentity};
use serde_json::Value;

use crate::limits::{truncate, MAX_TARGET_LEN};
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
    /// The lines this turn's reads of it returned, when they were not all of
    /// it: what the list names beside the path.
    pub(super) partial: Option<ReadCoverage>,
}

impl ReadCandidate {
    /// Whether the file is still what it was when read: it can be examined
    /// and its fingerprint is the one taken then.
    fn is_unchanged(&self) -> bool {
        self.fingerprint
            .is_some_and(|read| Fingerprint::of(Path::new(&self.normalized)) == Some(read))
    }

    /// The path as the model spelled it, and, for a file its reads returned
    /// only part of, which lines: `a.rs (lines 1-100, 1162-1211 of 1211)`. A
    /// list of bare names said a head and a tail were the file.
    pub(super) fn listed(&self) -> String {
        match &self.partial {
            Some(coverage) => {
                let ranges = coverage.ranges_text(4);
                let total = coverage.total;
                if ranges.is_empty() {
                    format!("{} (no complete line of {total})", self.shown)
                } else if coverage.is_one_line() {
                    format!("{} (line {ranges} of {total})", self.shown)
                } else {
                    format!("{} (lines {ranges} of {total})", self.shown)
                }
            }
            None => self.shown.clone(),
        }
    }

    /// The `candidates` whose file is still what it was when read, as
    /// [`Self::listed`] names them. The files are examined together on one
    /// blocking thread; a lost thread lists nothing.
    pub(super) async fn unchanged_shown(candidates: Vec<Self>) -> Vec<String> {
        tokio::task::spawn_blocking(move || {
            candidates
                .into_iter()
                .filter(Self::is_unchanged)
                .map(|candidate| candidate.listed())
                .collect()
        })
        .await
        .unwrap_or_default()
    }
}

/// One observed tool call this run — the ledger's atom.
#[derive(Clone, Debug, Default)]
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
    /// What a `bash` call that completed was to a claim that the work was
    /// checked ([`ShellEffect`]); [`ShellEffect::Nothing`] for any other call.
    pub(super) effect: ShellEffect,
    /// The runner phrases a `bash` call's command holds
    /// ([`super::claims::verify_hints`]; none for a line that only reads):
    /// what makes it a build/test check, and of what kind. Empty for any other
    /// call.
    pub(super) hints: Vec<&'static str>,
    /// Process exit code, for `bash` only.
    pub(super) exit: Option<i32>,
    /// Captured diagnostic (the end of the output), for `bash` only —
    /// what R6 re-injects verbatim.
    pub(super) diagnostic: Option<String>,
    /// Hit count, for `text_search`/`ast_search` only — what R10 checks a
    /// count claim against.
    pub(super) hits: Option<SearchHits>,
    /// What a `bash` search line (`grep -rn x . | head -30`) counted, one
    /// entry for each pattern it can be told apart by (see
    /// [`super::shell_search`]): R10 holds a claim to these as it does to a
    /// `text_search`. Empty for any other call.
    pub(super) shell_hits: Vec<(String, SearchHits)>,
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
            .map(|target| truncate(target, MAX_TARGET_LEN)),
        ToolIdentity::TextSearch | ToolIdentity::AstSearch => args
            .get("pattern")
            .and_then(Value::as_str)
            .map(|target| truncate(target, MAX_TARGET_LEN)),
        _ => None,
    }
}

/// What a `bash` call that completed is to R6a, which asks whether anything
/// was run after the last change.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub(super) enum ShellEffect {
    /// Not a `bash` call, or one that ran nothing: it gathered (`cat f`, `ls`),
    /// never completed (denied, no exit code) or never started (exit 126 or
    /// 127: not executable, not found).
    #[default]
    Nothing,
    /// A command ran: a program or a script, whatever its exit code.
    Ran,
    /// A line that only writes files (`cat > f << 'EOF'`, `echo x > f`): a
    /// change of the workspace, not a run of anything.
    Wrote,
}

/// Whether the build/test call `obs` ran and failed: an exit other than 0, 126
/// and 127 (the last two never started it).
pub(super) fn ran_and_failed(obs: &Observation) -> bool {
    matches!(obs.exit, Some(code) if code != 0 && code != 126 && code != 127)
}

/// A failed build/test command that no check of its kind has passed since.
#[derive(Clone, Debug)]
pub(super) struct OutstandingFailure {
    /// The failed call: its command, exit code and diagnostic.
    pub(super) observation: Observation,
    /// The runner phrases of its command ([`verify_hints`]) that no passing
    /// command has answered yet; the failure is cleared when none is left.
    hints: Vec<&'static str>,
    /// Whether the code changed after it (a `write` or `edit` that landed, a
    /// shell line that only writes or edits files).
    pub(super) changed_since: bool,
}

/// What one search found: its hit count, and whether that count is the total.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct SearchHits {
    pub(super) count: usize,
    /// `false` when the search stopped at its hit limit, or its result does
    /// not say: `count` is then only a floor, so a larger claim may be true.
    pub(super) complete: bool,
    /// The line itself left matches out of the output it printed (`| head
    /// -30`, a clamp): what it shows of a pattern says nothing of what it
    /// does not show, a zero included. Never set for a structured search,
    /// which says its own limit.
    pub(super) cut_output: bool,
}

const STATE_OWNER: &str = crate::ID;
const CARRIED_KEY: &str = "carried-read-spans";

type CarriedStore = std::sync::Arc<std::sync::Mutex<Vec<ReadSpan>>>;

fn carried_store(session: &SessionState) -> CarriedStore {
    session.get_or_insert_with(STATE_OWNER, CARRIED_KEY, Default::default)
}

/// What the last turn of `session` that read anything returned of each file:
/// the ledger resets each turn, and a question about the last turn's work
/// ("did you look file by file?") is a turn with no reads of its own.
pub(super) fn carried_spans(session: &SessionState) -> Vec<ReadSpan> {
    carried_store(session).lock().recover_poisoned().clone()
}

/// Which lines of one file the reads returned: what R13 holds a claim of
/// having read it to.
#[derive(Clone, Debug)]
pub(super) struct ReadSpan {
    /// The path as the model spelled it.
    pub(super) shown: String,
    /// The path as the ledger keys it.
    pub(super) normalized: String,
    pub(super) coverage: ReadCoverage,
}

/// A `read` this turn that failed as not found, and what the turn did about
/// it since: what R12 holds the answer to.
#[derive(Clone, Debug)]
pub(super) struct Miss {
    /// The path as the model asked it.
    pub(super) asked: String,
    /// The asked path as the ledger keys it.
    pub(super) normalized: String,
    /// The paths the error suggested, as the ledger keys them.
    suggested: Vec<String>,
    /// The folders a look at which counts: the asked path's folder, and the
    /// one the error listed. As the ledger keys them.
    folders: Vec<String>,
    /// What to read instead, as the error spelled it: its first suggestion,
    /// else the folder.
    pub(super) look_at: String,
    /// Whether the turn looked into it since: a successful `read` of the asked
    /// path, a suggestion, or any file under a folder of the miss; a
    /// `repo_map` covering a folder; a search of such a folder or one that hit
    /// in it; a `bash` listing of it (`ls`, `find`, `tree`, `fd`).
    pub(super) looked: bool,
    /// Whether the asked path has since been read or written.
    pub(super) found: bool,
    /// Whether the asked path is under a workspace root. A folder outside
    /// every root is not one R12 sends the model to read.
    pub(super) inside: bool,
    /// Whether R12 (a) has bounced an answer for this miss already.
    pub(super) bounced: bool,
    /// Whether R12 (b) has bounced an answer for this miss already.
    pub(super) cited_bounced: bool,
}

/// The part of R12 that bounced an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MissPart {
    /// (a): nothing looked into the miss.
    Unlooked,
    /// (b): the answer cites the missing file as there.
    Cited,
}

/// What a tool call did about the misses: how it touched a path.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Touch {
    /// A successful `read`: of the path itself, or of any file under a folder
    /// of the miss.
    Read,
    /// A successful `write` or `edit`: of the path itself only.
    Write,
    /// A `repo_map`, which covers the folders below the path it maps.
    Map,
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
    /// Every workspace root of this run.
    pub(super) roots: Vec<std::path::PathBuf>,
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
    /// Normalized paths a `write` is about to create: the gate saw no file
    /// there. A successful `write` of one makes it a path this turn created
    /// ([`Self::created_norm`]); a gate that refused, or a file that has
    /// appeared since, leaves nothing.
    pending_new: std::collections::HashSet<String>,
    /// Normalized paths this turn created: a successful `write` to a path that
    /// did not exist when its gate ran. A test file among them is the model's
    /// own, which it may fix whatever the last check said.
    created_norm: std::collections::HashSet<String>,
    /// The failed check that no check of its kind has passed since, if any.
    outstanding_failure: Option<OutstandingFailure>,
    /// Whether the turn changed the code: a `write` or `edit` that landed, or a
    /// shell line that only writes files ([`ShellEffect::Wrote`]).
    changed: bool,
    /// Whether a command ran after the last of those changes
    /// ([`ShellEffect::Ran`]). A change takes it back to `false`.
    ran_since_change: bool,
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
    /// The `read`s this turn that failed as not found ([`Miss`]), oldest first.
    misses: Vec<Miss>,
    /// Which lines of each file the reads of this turn returned.
    read_spans: Vec<ReadSpan>,
    /// The session this turn runs in: where the turn's reads are kept for the
    /// next turn of that session when this one ends ([`Self::carry_over`]).
    /// `None` before the first turn.
    carry_to: Option<CarriedStore>,
    /// Whether R13 has bounced an answer this turn.
    pub(super) coverage_bounced: bool,
    /// What each prose file a `write`, an `edit` or a shell line was about to
    /// write held before this turn's first such call ([`ProseFile`]), first
    /// call first.
    prose_before: Vec<ProseFile>,
    /// The prose files (normalized) a call this turn wrote.
    prose_written: std::collections::HashSet<String>,
    /// The prose files (normalized) each `bash` line about to run writes to,
    /// by its command: a line that turns out to only write files wrote them.
    pending_shell_prose: Vec<(String, Vec<String>)>,
    /// The names each search this turn cut with `| head` looked for
    /// ([`super::cut_claims::cut_search_names`]).
    pub(super) cut_searches: Vec<Vec<String>>,
    /// The keys of the claims-pass problems put to the model this turn: each
    /// goes back once ([`super::claims_pass::Issue::key`]).
    pub(super) claims_bounced: std::collections::HashSet<String>,
    /// The answer the claims pass last read and what it found, until the
    /// next tool call: the finish note reuses it rather than run the pass
    /// again on the same answer.
    pub(super) last_pass: Option<(String, Vec<super::claims_pass::Issue>)>,
}

impl Ledger {
    /// Append `obs` and update every incrementally-maintained field in one
    /// place — the single writer all of `Ledger`'s O(1) readers depend on.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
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
                self.touch_misses(&normalized, Touch::Read);
                self.read_norm.insert(normalized);
            }
        }
        if obs.ok && tool == Some(ToolIdentity::RepoMap) {
            // A map without a path is the map of the workspace.
            let mapped = norm_at(obs.target.as_deref().unwrap_or(""), &self.workspace);
            self.touch_misses(&mapped, Touch::Map);
        }
        if obs.ok && !obs.unchanged && tool.is_some_and(ToolIdentity::writes_file) {
            if let Some(p) = obs.target.as_deref() {
                let normalized = norm_at(p, &self.workspace);
                self.changed_since_read.insert(normalized.clone());
                self.touch_misses(&normalized, Touch::Write);
                if tool == Some(ToolIdentity::Write) && self.pending_new.remove(&normalized) {
                    self.created_norm.insert(normalized.clone());
                }
                self.wrote_norm.insert(normalized);
            }
        }
        let landed = obs.ok && !obs.unchanged && tool.is_some_and(ToolIdentity::writes_file);
        if landed || obs.effect == ShellEffect::Wrote {
            self.changed = true;
            self.ran_since_change = false;
            if let Some(failure) = &mut self.outstanding_failure {
                failure.changed_since = true;
            }
        } else if obs.effect == ShellEffect::Ran {
            self.ran_since_change = true;
        }
        let hints = obs.hints.clone();
        if !hints.is_empty() {
            if ran_and_failed(&obs) {
                // The newest failure is the one to answer, with its own kinds.
                self.outstanding_failure = Some(OutstandingFailure {
                    observation: obs.clone(),
                    hints,
                    changed_since: false,
                });
            } else if obs.exit == Some(0) {
                // A pass answers the kinds of check it is, and no other.
                if let Some(failure) = &mut self.outstanding_failure {
                    failure.hints.retain(|hint| !hints.contains(hint));
                    if failure.hints.is_empty() {
                        self.outstanding_failure = None;
                    }
                }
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

    /// Start a turn after `previous`: what its reads covered goes to the
    /// session that turn ran in, so that a later turn of it with no tool calls
    /// can be held to it (see [`carried_spans`]). The newest turn that read
    /// anything is the one kept. The ledger is one for the process, so what it
    /// kept for a session it is no longer on would be lost, and what it kept
    /// for another session would be read by this one: the reads live in the
    /// session's own state.
    pub(super) fn carry_over(&mut self, previous: Self, session: &SessionState) {
        if let Some(owner) = previous
            .carry_to
            .filter(|_| !previous.read_spans.is_empty())
        {
            *owner.lock().recover_poisoned() = previous.read_spans;
        }
        self.carry_to = Some(carried_store(session));
    }

    /// Note that a `read` of `shown` returned the lines of `coverage`: added to
    /// what this turn's earlier reads of the file returned.
    pub(super) fn note_read_span(&mut self, shown: &str, coverage: ReadCoverage) {
        let normalized = self.normalize(shown);
        match self
            .read_spans
            .iter_mut()
            .find(|span| span.normalized == normalized)
        {
            Some(span) => span.coverage.add(&coverage),
            None => self.read_spans.push(ReadSpan {
                shown: shown.to_string(),
                normalized,
                coverage,
            }),
        }
    }

    /// What every `read` of this turn and of the last one that read anything
    /// returned of each file, oldest first: a file read in both turns is the
    /// lines of the two together.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn read_spans(&self, session: &SessionState) -> Vec<ReadSpan> {
        let mut spans = carried_spans(session);
        for span in &self.read_spans {
            match spans.iter_mut().find(|s| s.normalized == span.normalized) {
                Some(earlier) => {
                    earlier.shown.clone_from(&span.shown);
                    earlier.coverage.add(&span.coverage);
                }
                None => spans.push(span.clone()),
            }
        }
        spans
    }

    /// Note a `read` of `asked` that failed as not found, with the paths its
    /// error suggested and the folder it listed, as it spelled them. A miss
    /// of the same path before is replaced: what was looked at since then
    /// was looked at before this one.
    pub(super) fn note_miss(&mut self, asked: &str, suggested: &[String], folder: Option<&str>) {
        let normalized = self.normalize(asked);
        let parent = Path::new(asked)
            .parent()
            .and_then(Path::to_str)
            .filter(|parent| !parent.is_empty())
            .unwrap_or(".");
        let look_at = suggested
            .first()
            .map(String::as_str)
            .or(folder)
            .unwrap_or(parent)
            .to_string();
        let mut folders = vec![self.normalize(parent)];
        folders.extend(folder.map(|folder| self.normalize(folder)));
        let miss = Miss {
            asked: asked.to_string(),
            suggested: suggested.iter().map(|name| self.normalize(name)).collect(),
            folders,
            look_at,
            looked: false,
            found: false,
            inside: self.in_workspace(&normalized),
            bounced: false,
            cited_bounced: false,
            normalized: normalized.clone(),
        };
        self.misses
            .retain(|earlier| earlier.normalized != normalized);
        self.misses.push(miss);
    }

    /// Whether the (normalized) `path` is under a workspace root; a run
    /// without roots has nothing to be outside of.
    fn in_workspace(&self, path: &str) -> bool {
        self.roots.is_empty()
            || self
                .roots
                .iter()
                .any(|root| Path::new(path).starts_with(self.normalize(&root.to_string_lossy())))
    }

    /// Note that `normalized` was read, written or mapped: every miss it
    /// answers is looked into, and found if it is the asked path. A read of
    /// any file under a folder of the miss looks into it; a map of a folder
    /// covers the folders below it.
    fn touch_misses(&mut self, normalized: &str, touch: Touch) {
        for miss in &mut self.misses {
            if miss.normalized == normalized {
                miss.found = true;
                miss.looked = true;
            } else if miss.suggested.iter().any(|name| name == normalized)
                || miss.folders.iter().any(|folder| match touch {
                    Touch::Write => folder == normalized,
                    Touch::Read => Path::new(normalized).starts_with(folder),
                    Touch::Map => Path::new(folder).starts_with(normalized),
                })
            {
                miss.looked = true;
            }
        }
    }

    /// Whether some miss has not been looked into yet: the only ones a search
    /// or a listing can still change.
    pub(super) fn has_unlooked_misses(&self) -> bool {
        self.misses.iter().any(|miss| !miss.looked)
    }

    /// Note a successful search: with `path` as its folder (`None` for the
    /// workspace) and listing `hit_files`. It looked into every miss whose
    /// folder holds the searched folder or one of the files it hit.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn note_search(&mut self, path: Option<&str>, hit_files: &[String]) {
        let searched = path.map(|path| self.normalize(path));
        let hit: Vec<String> = hit_files.iter().map(|file| self.normalize(file)).collect();
        for miss in &mut self.misses {
            let under = |path: &str| miss.folders.iter().any(|f| Path::new(path).starts_with(f));
            if searched.as_deref().is_some_and(under) || hit.iter().any(|file| under(file)) {
                miss.looked = true;
            }
        }
    }

    /// Note a successful shell listing of `listed` folders: it looked into
    /// every miss with a folder it lists, or one below a folder it lists
    /// recursively.
    pub(super) fn note_listing(&mut self, listed: &[Listed]) {
        for miss in &mut self.misses {
            let covered = listed.iter().any(|list| {
                miss.folders.iter().any(|folder| {
                    folder == &list.folder
                        || (list.recursive && Path::new(folder).starts_with(&list.folder))
                })
            });
            if covered {
                miss.looked = true;
            }
        }
    }

    /// The reads this turn that failed as not found.
    pub(super) fn misses(&self) -> &[Miss] {
        &self.misses
    }

    /// Note that R12 bounced an answer for the miss at `normalized`, for
    /// `part`.
    pub(super) fn mark_bounced(&mut self, normalized: &str, part: MissPart) {
        for miss in &mut self.misses {
            if miss.normalized == normalized {
                match part {
                    MissPart::Unlooked => miss.bounced = true,
                    MissPart::Cited => miss.cited_bounced = true,
                }
            }
        }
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
                partial: self
                    .read_spans
                    .iter()
                    .find(|span| &span.normalized == normalized)
                    .map(|span| span.coverage.clone())
                    .filter(|coverage| !coverage.is_whole()),
            })
            .collect()
    }

    /// Whether the prose file at `normalized` has a snapshot this turn.
    pub(super) fn has_prose_before(&self, normalized: &str) -> bool {
        self.prose_before
            .iter()
            .any(|file| file.normalized == normalized)
    }

    /// Keep what the prose file at `normalized` held before the turn wrote
    /// it, unless an earlier call this turn kept it.
    pub(super) fn note_prose_before(&mut self, shown: &str, normalized: &str, before: Before) {
        if !self.has_prose_before(normalized) {
            self.prose_before.push(ProseFile {
                shown: shown.to_string(),
                normalized: normalized.to_string(),
                before,
            });
        }
    }

    /// Note that a call wrote the prose file at `normalized`.
    pub(super) fn note_prose_written(&mut self, normalized: &str) {
        self.prose_written.insert(normalized.to_string());
    }

    /// Note the prose files the `bash` line `command` is about to write to.
    pub(super) fn note_shell_prose(&mut self, command: &str, files: Vec<String>) {
        self.pending_shell_prose.push((command.to_string(), files));
    }

    /// The prose files the `bash` line `command` was about to write to, no
    /// longer pending.
    pub(super) fn take_shell_prose(&mut self, command: &str) -> Vec<String> {
        match self
            .pending_shell_prose
            .iter()
            .position(|(pending, _)| pending == command)
        {
            Some(at) => self.pending_shell_prose.remove(at).1,
            None => Vec::new(),
        }
    }

    /// The prose files this turn wrote, with what they held before; a file
    /// with no snapshot is left out.
    pub(super) fn prose_written(&self) -> Vec<ProseFile> {
        self.prose_before
            .iter()
            .filter(|file| self.prose_written.contains(&file.normalized))
            .cloned()
            .collect()
    }

    /// Whether a (normalized) path was successfully read this run. O(1) via the
    /// incrementally-maintained [`Self::read_norm`] set.
    pub(super) fn is_read(&self, normalized: &str) -> bool {
        self.read_norm.contains(normalized)
    }

    /// Whether any `write`/`edit` succeeded this run — the "you actually changed
    /// something" signal R5 checks claims against.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn wrote_anything(&self) -> bool {
        self.observations.iter().any(|o| {
            o.ok && !o.unchanged
                && ToolIdentity::parse(&o.tool).is_some_and(ToolIdentity::writes_file)
        })
    }

    /// Whether the turn changed the code and nothing has run since the last
    /// change: what R6a bounces a claim that it works for. A `bash` call that
    /// completed and gathered nothing is a run, whatever its exit code; a
    /// change is a `write` or `edit` that landed (an `UNCHANGED` one is not)
    /// or a shell line that only writes files.
    pub(super) fn unchecked_change(&self) -> bool {
        self.changed && !self.ran_since_change
    }

    /// Whether a (normalized) path was successfully WRITTEN or EDITED this run.
    /// A file the model just wrote counts as grounded for a follow-up edit, so a
    /// write-then-edit flow isn't blocked by the read-before-edit gate.
    pub(super) fn wrote_path(&self, normalized: &str) -> bool {
        self.wrote_norm.contains(normalized)
    }

    /// The failed build/test command that no check of its kind has passed
    /// since: the reward-hacking pressure under which editing a test file is
    /// suspect, and what a claim that it works is checked against. A new
    /// failure replaces it; a passing command takes away the kinds of check
    /// it is (`cargo build` passing leaves a failed `cargo test` standing).
    pub(super) fn outstanding_failure(&self) -> Option<&OutstandingFailure> {
        self.outstanding_failure.as_ref()
    }

    /// Note that a `write` of `normalized` is about to run, and whether the
    /// file is `exists` yet. A `write` that finds none and lands creates it.
    pub(super) fn note_write_gate(&mut self, normalized: &str, exists: bool) {
        if exists {
            self.pending_new.remove(normalized);
        } else {
            self.pending_new.insert(normalized.to_string());
        }
    }

    /// Whether this turn created the (normalized) path.
    pub(super) fn created_path(&self, normalized: &str) -> bool {
        self.created_norm.contains(normalized)
    }

    /// The most recent `bash` call that looks like a build/test command — what R6
    /// grounds a "tests pass" claim against (most recent = the latest known
    /// verification state).
    pub(super) fn last_verify(&self) -> Option<&Observation> {
        self.last_verify.as_ref()
    }

    /// `(pattern, hits, from_shell)` for every `text_search`/`ast_search` call
    /// and `bash` search line this run that reported a count — what R10 checks
    /// a count claim against. `from_shell` marks the lines of a `bash` search,
    /// whose pattern is a string the model typed into a command, not the
    /// subject of a tool built to search: R10 holds a sentence to one only
    /// when the sentence names it ([`super::shell_search::names_pattern`]).
    /// A plain scan (not incrementally maintained like `last_verify`): searches
    /// are rare per turn, so there's no hot-path cost to justify the extra
    /// bookkeeping the bash-exit fields carry.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(super) fn searches(&self) -> impl Iterator<Item = (&str, SearchHits, bool)> {
        let structured = self.observations.iter().filter_map(|o| {
            if !ToolIdentity::parse(&o.tool).is_some_and(ToolIdentity::is_search) {
                return None;
            }
            Some((o.target.as_deref().unwrap_or(""), o.hits?, false))
        });
        let shell = self.observations.iter().flat_map(|o| {
            o.shell_hits
                .iter()
                .map(|(pattern, hits)| (pattern.as_str(), *hits, true))
        });
        structured.chain(shell)
    }
}
