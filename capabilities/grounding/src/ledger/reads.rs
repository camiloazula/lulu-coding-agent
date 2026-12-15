//! What the turn read: the paths, the lines and the excerpts each `read`
//! returned, the reads that found no file, and what `bash` showed whole.

use std::path::Path;
use std::time::SystemTime;

use capabilities_core::history::ReadCoverage;
use capabilities_core::{workspace_fs, RecoverPoisonedLock, SessionState};

use crate::rules::missing_file::Listed;

/// Length and modification time of a file or folder: a cheap fingerprint that
/// changes when the file is rewritten by anything (a `bash` redirect, `sed
/// -i`, a formatter, `git checkout`), though not for a rewrite that keeps the
/// length and lands inside the file system's time resolution.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Fingerprint {
    len: u64,
    modified: Option<SystemTime>,
}

impl Fingerprint {
    /// The fingerprint of `path` now; `None` when it cannot be examined (gone,
    /// unreadable, or a symlink, which is never followed).
    pub(crate) fn of(path: &Path) -> Option<Self> {
        let metadata = workspace_fs::metadata_nofollow(path, "read file").ok()?;
        Some(Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }

    /// [`Self::of`] on a blocking thread, so the async worker never waits on
    /// the file system.
    pub(crate) async fn of_blocking(path: String) -> Option<Self> {
        tokio::task::spawn_blocking(move || Self::of(Path::new(&path)))
            .await
            .ok()
            .flatten()
    }
}

/// A path read this turn and not changed by a `write` or `edit` since, with
/// the fingerprint of the file when it was read.
#[derive(Clone, Debug)]
pub(crate) struct ReadCandidate {
    /// The path as the model spelled it.
    pub(crate) shown: String,
    /// The path as the ledger keys it: absolute and normalized.
    pub(crate) normalized: String,
    pub(crate) fingerprint: Option<Fingerprint>,
    /// The lines this turn's reads of it returned, when they were not all of
    /// it: what the list names beside the path.
    pub(crate) partial: Option<ReadCoverage>,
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
    pub(crate) fn listed(&self) -> String {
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
    pub(crate) async fn unchanged_shown(candidates: Vec<Self>) -> Vec<String> {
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

const STATE_OWNER: &str = crate::ID;
const CARRIED_KEY: &str = "carried-read-spans";

type CarriedStore = std::sync::Arc<std::sync::Mutex<Vec<ReadSpan>>>;

fn carried_store(session: &SessionState) -> CarriedStore {
    session.get_or_insert_with(STATE_OWNER, CARRIED_KEY, Default::default)
}

/// What the last turn of `session` that read anything returned of each file:
/// the ledger resets each turn, and a question about the last turn's work
/// ("did you look file by file?") is a turn with no reads of its own.
pub(crate) fn carried_spans(session: &SessionState) -> Vec<ReadSpan> {
    carried_store(session).lock().recover_poisoned().clone()
}

/// Which lines of one file the reads returned: what the partial-read rule holds
/// a claim of having read it to.
#[derive(Clone, Debug)]
pub(crate) struct ReadSpan {
    /// The path as the model spelled it.
    pub(crate) shown: String,
    /// The path as the ledger keys it.
    pub(crate) normalized: String,
    pub(crate) coverage: ReadCoverage,
}

/// A `read` this turn that failed as not found, and what the turn did about
/// it since: what the missing-file rule holds the answer to.
#[derive(Clone, Debug)]
pub(crate) struct Miss {
    /// The path as the model asked it.
    pub(crate) asked: String,
    /// The asked path as the ledger keys it.
    pub(crate) normalized: String,
    /// The paths the error suggested, as the ledger keys them.
    pub(super) suggested: Vec<String>,
    /// The folders a look at which counts: the asked path's folder, and the
    /// one the error listed. As the ledger keys them.
    pub(super) folders: Vec<String>,
    /// What to read instead, as the error spelled it: its first suggestion,
    /// else the folder.
    pub(crate) look_at: String,
    /// Whether the turn looked into it since: a successful `read` of the asked
    /// path, a suggestion, or any file under a folder of the miss; a
    /// `repo_map` covering a folder; a search of such a folder or one that hit
    /// in it; a `bash` listing of it (`ls`, `find`, `tree`, `fd`).
    pub(crate) looked: bool,
    /// Whether the asked path has since been read or written.
    pub(crate) found: bool,
    /// Whether the asked path is under a workspace root. A folder outside
    /// every root is not one the missing-file rule sends the model to read.
    pub(crate) inside: bool,
    /// Whether the missing-file rule's first part has bounced an answer for
    /// this miss already.
    pub(crate) bounced: bool,
    /// Whether the missing-file rule's second part has bounced an answer for
    /// this miss already.
    pub(crate) cited_bounced: bool,
}

/// The part of the missing-file rule that bounced an answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MissPart {
    /// (a): nothing looked into the miss.
    Unlooked,
    /// (b): the answer cites the missing file as there.
    Cited,
}

/// What a tool call did about the misses: how it touched a path.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Touch {
    /// A successful `read`: of the path itself, or of any file under a folder
    /// of the miss.
    Read,
    /// A successful `write` or `edit`: of the path itself only.
    Write,
    /// A `repo_map`, which covers the folders below the path it maps.
    Map,
}

/// One `bash` call's command and the output it showed, as evidence for the
/// unread-spill rule.
#[derive(Debug, Clone)]
pub(crate) struct ShellView {
    /// The full command, not the length-capped ledger target: the spill path
    /// it names may sit past the cap.
    pub(crate) command: String,
    /// See [`crate::spill_evidence::shell_output_evidence`].
    pub(crate) evidence: Vec<String>,
}

/// What the turn read, a part of the [`super::Ledger`].
#[derive(Default, Debug)]
pub(crate) struct Reads {
    /// Distinct successfully-read paths, first-seen order — maintained
    /// incrementally by `record` instead of rescanned (with an O(n)
    /// `Vec::contains` per insert) on every `before_request` iteration of a
    /// long tool-heavy turn. See [`Self::unchanged_reads`]. Each entry is the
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
    /// [`Self::is_read`]. `gate_write` runs on every `edit`/`write`; without
    /// this it re-`norm()`ed (`RwLock` read + `Vec` clone) and linear-scanned
    /// every observation on each call.
    pub(crate) read_norm: std::collections::HashSet<String>,
    /// Exact source text actually returned by successful `read` calls, keyed by
    /// normalized path. Unlike `read_norm`, this is range/preview-aware: the
    /// unread-spill rule uses it to prove a quoted span was visible rather than
    /// treating any read of the path as access to the whole file.
    pub(crate) read_excerpts: std::collections::HashMap<String, Vec<String>>,
    /// What `bash` calls put in front of the model whole this run. Seeing a
    /// file through the shell never counts as reading it (the edit gate still
    /// wants a `read`), but it does count as having seen the text: the
    /// unread-spill rule credits a view against the spill its command names.
    pub(crate) shell_views: Vec<ShellView>,
    /// The `read`s this turn that failed as not found ([`Miss`]), oldest first.
    pub(super) misses: Vec<Miss>,
    /// Which lines of each file the reads of this turn returned.
    pub(super) read_spans: Vec<ReadSpan>,
    /// The session this turn runs in: where the turn's reads are kept for the
    /// next turn of that session when this one ends ([`Self::carry_over`]).
    /// `None` before the first turn.
    carry_to: Option<CarriedStore>,
}

impl Reads {
    /// Note a successful `read` of `shown`, keyed `normalized`.
    pub(super) fn note_read(&mut self, shown: &str, normalized: String) {
        if self.read_paths_seen.insert(shown.to_string()) {
            self.read_paths
                .push((shown.to_string(), normalized.clone()));
        }
        self.changed_since_read.remove(&normalized);
        self.fingerprints.remove(&normalized);
        self.touch_misses(&normalized, Touch::Read);
        self.read_norm.insert(normalized);
    }

    /// Note that a `write` or `edit` changed the file at `normalized`: the
    /// model's copy of it is out of date.
    pub(super) fn note_changed(&mut self, normalized: &str) {
        self.changed_since_read.insert(normalized.to_string());
        self.touch_misses(normalized, Touch::Write);
    }

    /// Distinct file paths successfully READ this run, first-seen order, less
    /// those a successful `write` or `edit` changed after their last read: the
    /// model's copy of such a file is out of date (the run loop supersedes its
    /// `read` result), so it is not one it has "read" any more. A path read
    /// again after the change is listed again. What `bash` or anything else
    /// did to the files is not known here: `before_request` compares each with
    /// the file on disk ([`ReadCandidate::is_unchanged`]).
    #[cfg(test)]
    pub(crate) fn unchanged_reads(&self) -> Vec<String> {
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
    pub(crate) fn carry_over(&mut self, previous: Self, session: &SessionState) {
        if let Some(owner) = previous
            .carry_to
            .filter(|_| !previous.read_spans.is_empty())
        {
            *owner.lock().recover_poisoned() = previous.read_spans;
        }
        self.carry_to = Some(carried_store(session));
    }

    /// What every `read` of this turn and of the last one that read anything
    /// returned of each file, oldest first: a file read in both turns is the
    /// lines of the two together.
    #[expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]
    pub(crate) fn read_spans(&self, session: &SessionState) -> Vec<ReadSpan> {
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

    /// Note that `normalized` was read, written or mapped: every miss it
    /// answers is looked into, and found if it is the asked path. A read of
    /// any file under a folder of the miss looks into it; a map of a folder
    /// covers the folders below it.
    pub(super) fn touch_misses(&mut self, normalized: &str, touch: Touch) {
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
    pub(crate) fn has_unlooked_misses(&self) -> bool {
        self.misses.iter().any(|miss| !miss.looked)
    }

    /// Note a successful shell listing of `listed` folders: it looked into
    /// every miss with a folder it lists, or one below a folder it lists
    /// recursively.
    pub(crate) fn note_listing(&mut self, listed: &[Listed]) {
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
    pub(crate) fn misses(&self) -> &[Miss] {
        &self.misses
    }

    /// Note that the missing-file rule bounced an answer for the miss at
    /// `normalized`, for `part`.
    pub(crate) fn mark_bounced(&mut self, normalized: &str, part: MissPart) {
        for miss in &mut self.misses {
            if miss.normalized == normalized {
                match part {
                    MissPart::Unlooked => miss.bounced = true,
                    MissPart::Cited => miss.cited_bounced = true,
                }
            }
        }
    }

    /// Remember what the file at `normalized` looked like when it was read.
    /// Called after [`super::Ledger::record`] of the successful `read`, which forgets
    /// the earlier one. A file that could not be examined has no fingerprint,
    /// and is never listed.
    pub(crate) fn set_fingerprint(&mut self, normalized: String, fingerprint: Option<Fingerprint>) {
        if let Some(fingerprint) = fingerprint {
            self.fingerprints.insert(normalized, fingerprint);
        }
    }

    /// The first `limit` of [`Self::unchanged_reads`], each with its
    /// normalized path and the fingerprint taken when it was read: what
    /// `before_request` examines on disk, one file at a time, before it lists
    /// any of them.
    pub(crate) fn read_candidates(&self, limit: usize) -> Vec<ReadCandidate> {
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

    /// Whether a (normalized) path was successfully read this run. O(1) via the
    /// incrementally-maintained [`Self::read_norm`] set.
    pub(crate) fn is_read(&self, normalized: &str) -> bool {
        self.read_norm.contains(normalized)
    }
}
