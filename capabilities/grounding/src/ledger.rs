//! The ledger: what the turn's tool calls observed, in four parts it holds
//! by value (what was read, written, run and claimed), each with its
//! methods in its own file.

use std::path::Path;

use capabilities_core::history::ReadCoverage;
use capabilities_core::ToolIdentity;
use serde_json::Value;

use crate::claims::is_in_capitals;
use crate::limits::{truncate, MAX_TARGET_LEN};
use crate::rules::unread_spill::norm_at;

pub(crate) mod claimed;
pub(crate) mod reads;
pub(crate) mod runs;
pub(crate) mod writes;

use claimed::Claims;
use reads::{Miss, ReadSpan, Reads, Touch};
use runs::Runs;
use writes::Writes;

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
    /// what the unverified-change rule re-injects verbatim.
    pub(super) diagnostic: Option<String>,
    /// Hit count, for `text_search`/`ast_search` only — what the
    /// contradicted-count rule checks a count claim against.
    pub(super) hits: Option<SearchHits>,
    /// What a `bash` search line (`grep -rn x . | head -30`) counted, one entry
    /// for each pattern, as written, it can be told apart by (see
    /// [`super::shell_search`]):
    /// the contradicted-count rule holds a claim to these as it does to a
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

/// What a `bash` call that completed is to the unrun-change check, which asks
/// whether anything was run after the last change.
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

/// Per-run accumulation of observed facts. Written in `after_tool` (via
/// [`Ledger::record`]), read in `before_request`/`before_finish`, reset in
/// `before_turn`. Run-scoped == turn-scoped in lulu (one agent turn == one
/// agent run).
#[derive(Default, Debug)]
pub(super) struct Ledger {
    /// Primary workspace for this run, injected from `CapabilityContext`.
    pub(super) workspace: std::path::PathBuf,
    /// Every workspace root of this run.
    pub(super) roots: Vec<std::path::PathBuf>,
    pub(super) observations: Vec<Observation>,
    /// What the turn read.
    pub(super) reads: Reads,
    /// What the turn wrote.
    pub(super) writes: Writes,
    /// What the turn ran.
    pub(super) runs: Runs,
    /// What the turn's answers claimed and were put back for.
    pub(super) claims: Claims,
    /// Stable identities of spill-manifest entries present when this turn
    /// started. The unread-spill rule checks only identities absent from this
    /// snapshot, so manifest compaction cannot invalidate a positional/count
    /// baseline.
    pub(super) manifest_baseline: std::collections::HashSet<String>,
    /// Where this run's session keeps its spill manifest; `None` without a
    /// session or a memory resource, which disables the unread-spill rule.
    pub(super) session_layout: Option<capabilities_core::SessionLayout>,
    /// Explicit owner of spills created by this agent run.
    pub(super) run_id: String,
}

impl Ledger {
    /// Append `observation` and update every incrementally-maintained field
    /// in one place — the single writer all of `Ledger`'s O(1) readers depend
    /// on.
    pub(super) fn record(&mut self, observation: Observation) {
        let tool = ToolIdentity::parse(&observation.tool);
        if observation.ok && tool == Some(ToolIdentity::Read) {
            if let Some(path) = observation.target.as_deref() {
                // Normalize once here (at record time) instead of once per
                // observation on every `gate_write` call.
                let normalized = norm_at(path, &self.workspace);
                self.reads.note_read(path, normalized);
            }
        }
        if observation.ok && tool == Some(ToolIdentity::RepoMap) {
            // A map without a path is the map of the workspace.
            let mapped = norm_at(observation.target.as_deref().unwrap_or(""), &self.workspace);
            self.reads.touch_misses(&mapped, Touch::Map);
        }
        let landed =
            observation.ok && !observation.unchanged && tool.is_some_and(ToolIdentity::writes_file);
        if landed {
            if let Some(path) = observation.target.as_deref() {
                let normalized = norm_at(path, &self.workspace);
                self.reads.note_changed(&normalized);
                self.writes.note_landed(tool, normalized);
            }
        }
        self.runs.record(&observation, landed);
        self.observations.push(observation);
    }

    /// Note that a `read` of `shown` returned the lines of `coverage`: added to
    /// what this turn's earlier reads of the file returned.
    pub(super) fn note_read_span(&mut self, shown: &str, coverage: ReadCoverage) {
        let normalized = self.normalize(shown);
        match self
            .reads
            .read_spans
            .iter_mut()
            .find(|span| span.normalized == normalized)
        {
            Some(span) => span.coverage.add(&coverage),
            None => self.reads.read_spans.push(ReadSpan {
                shown: shown.to_string(),
                normalized,
                coverage,
            }),
        }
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
        self.reads
            .misses
            .retain(|earlier| earlier.normalized != normalized);
        self.reads.misses.push(miss);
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

    /// Note a successful search: with `path` as its folder (`None` for the
    /// workspace) and listing `hit_files`. It looked into every miss whose
    /// folder holds the searched folder or one of the files it hit.
    pub(super) fn note_search(&mut self, path: Option<&str>, hit_files: &[String]) {
        let searched = path.map(|path| self.normalize(path));
        let hit: Vec<String> = hit_files.iter().map(|file| self.normalize(file)).collect();
        for miss in &mut self.reads.misses {
            let under = |path: &str| {
                miss.folders
                    .iter()
                    .any(|folder| Path::new(path).starts_with(folder))
            };
            if searched.as_deref().is_some_and(under) || hit.iter().any(|file| under(file)) {
                miss.looked = true;
            }
        }
    }

    /// `path` as the model spelled it, the way the ledger keys it.
    pub(super) fn normalize(&self, path: &str) -> String {
        norm_at(path, &self.workspace)
    }

    /// Whether any `write`/`edit` succeeded this run — the "you actually changed
    /// something" signal the fabricated-change rule checks claims against.
    pub(super) fn wrote_anything(&self) -> bool {
        self.observations.iter().any(|observation| {
            observation.ok
                && !observation.unchanged
                && ToolIdentity::parse(&observation.tool).is_some_and(ToolIdentity::writes_file)
        })
    }

    /// Every `text_search`/`ast_search` call and `bash` search line this run
    /// that reported a count, with what searched: what the contradicted-count
    /// rule checks a count claim against. The pattern of a `bash` search is a
    /// string the model typed into a command, not the subject of a tool built
    /// to search: the contradicted-count rule holds a sentence to one only when
    /// the sentence names it ([`super::shell_search::names_pattern`]) and speaks
    /// of a search ([`super::claims::speaks_of_search`]). A search with no
    /// pattern is left out. A plain scan (not incrementally maintained like
    /// `last_verify`): searches are rare per turn, so there's no hot-path cost
    /// to justify the extra bookkeeping the bash-exit fields carry.
    pub(super) fn searches(&self) -> impl Iterator<Item = CountedSearch> + '_ {
        let structured = self.observations.iter().filter_map(|observation| {
            let tool = ToolIdentity::parse(&observation.tool).filter(|tool| tool.is_search())?;
            let written = observation.target.as_deref()?;
            Some(CountedSearch {
                pattern: written.to_ascii_lowercase(),
                in_capitals: is_in_capitals(written),
                hits: observation.hits?,
                by: SearchedBy::Tool(tool),
            })
        });
        let shell = self.observations.iter().flat_map(|observation| {
            observation
                .shell_hits
                .iter()
                .map(|(written, hits)| CountedSearch {
                    pattern: written.to_ascii_lowercase(),
                    in_capitals: is_in_capitals(written),
                    hits: *hits,
                    by: SearchedBy::Shell(observation.target.clone().unwrap_or_default()),
                })
        });
        structured
            .chain(shell)
            .filter(|search| !search.pattern.is_empty())
    }
}

/// One search that reported a count ([`Ledger::searches`]).
#[derive(Clone, Debug)]
pub(super) struct CountedSearch {
    /// What it searched for, in ASCII lowercase.
    pub(super) pattern: String,
    /// Whether it was written in capitals ([`is_in_capitals`]): `TODO` is
    /// searched for as code, where `todo` may be a word of prose.
    pub(super) in_capitals: bool,
    pub(super) hits: SearchHits,
    pub(super) by: SearchedBy,
}

/// What ran a search.
#[derive(Clone, Debug)]
pub(super) enum SearchedBy {
    /// A structured search tool.
    Tool(ToolIdentity),
    /// A `bash` search line: its command.
    Shell(String),
}
