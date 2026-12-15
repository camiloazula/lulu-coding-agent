//! What the turn wrote: the paths a `write` or `edit` changed or created,
//! and the prose files it wrote with what they held before.

use capabilities_core::ToolIdentity;

use crate::claims_pass::ProseFile;
use crate::prose::Before;

/// What the turn wrote, a part of the [`super::Ledger`].
#[derive(Default, Debug)]
pub(crate) struct Writes {
    /// Normalized paths successfully WRITTEN/EDITED this run — the O(1) set
    /// backing [`Self::wrote_path`], same rationale as [`super::reads::Reads::read_norm`].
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
    /// What each prose file a `write`, an `edit` or a shell line was about to
    /// write held before this turn's first such call ([`ProseFile`]), first
    /// call first.
    prose_before: Vec<ProseFile>,
    /// The prose files (normalized) a call this turn wrote.
    prose_written: std::collections::HashSet<String>,
    /// The prose files (normalized) each `bash` line about to run writes to,
    /// by its command: a line that turns out to only write files wrote them.
    pending_shell_prose: Vec<(String, Vec<String>)>,
}

impl Writes {
    /// Note that a `write` or `edit` (`tool`) landed on `normalized`: a
    /// `write` whose gate saw no file there created it.
    pub(super) fn note_landed(&mut self, tool: Option<ToolIdentity>, normalized: String) {
        if tool == Some(ToolIdentity::Write) && self.pending_new.remove(&normalized) {
            self.created_norm.insert(normalized.clone());
        }
        self.wrote_norm.insert(normalized);
    }

    /// Whether the prose file at `normalized` has a snapshot this turn.
    pub(crate) fn has_prose_before(&self, normalized: &str) -> bool {
        self.prose_before
            .iter()
            .any(|file| file.normalized == normalized)
    }

    /// Keep what the prose file at `normalized` held before the turn wrote
    /// it, unless an earlier call this turn kept it.
    pub(crate) fn note_prose_before(&mut self, shown: &str, normalized: &str, before: Before) {
        if !self.has_prose_before(normalized) {
            self.prose_before.push(ProseFile {
                shown: shown.to_string(),
                normalized: normalized.to_string(),
                before,
            });
        }
    }

    /// Note that a call wrote the prose file at `normalized`.
    pub(crate) fn note_prose_written(&mut self, normalized: &str) {
        self.prose_written.insert(normalized.to_string());
    }

    /// Note the prose files the `bash` line `command` is about to write to.
    pub(crate) fn note_shell_prose(&mut self, command: &str, files: Vec<String>) {
        self.pending_shell_prose.push((command.to_string(), files));
    }

    /// The prose files the `bash` line `command` was about to write to, no
    /// longer pending.
    pub(crate) fn take_shell_prose(&mut self, command: &str) -> Vec<String> {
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
    pub(crate) fn prose_written(&self) -> Vec<ProseFile> {
        self.prose_before
            .iter()
            .filter(|file| self.prose_written.contains(&file.normalized))
            .cloned()
            .collect()
    }

    /// Whether a (normalized) path was successfully WRITTEN or EDITED this run.
    /// A file the model just wrote counts as grounded for a follow-up edit, so a
    /// write-then-edit flow isn't blocked by the read-before-edit gate.
    pub(crate) fn wrote_path(&self, normalized: &str) -> bool {
        self.wrote_norm.contains(normalized)
    }

    /// Note that a `write` of `normalized` is about to run, and whether the
    /// file is `exists` yet. A `write` that finds none and lands creates it.
    pub(crate) fn note_write_gate(&mut self, normalized: &str, exists: bool) {
        if exists {
            self.pending_new.remove(normalized);
        } else {
            self.pending_new.insert(normalized.to_string());
        }
    }

    /// Whether this turn created the (normalized) path.
    pub(crate) fn created_path(&self, normalized: &str) -> bool {
        self.created_norm.contains(normalized)
    }
}
