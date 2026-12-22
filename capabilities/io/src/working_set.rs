//! The io capability's answers about the session's record
//! ([`capabilities_core::WorkingSet`]) and its `/status` row.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::workspace_fs::slash_spelled;
use capabilities_core::{
    CapabilityContext, ChangeEvent, ChangeKind, ChangedFile, FileSides, Outside, RevertPlan,
    StatusRow, WorkingSet, WorkingSetError,
};
use tokio::sync::mpsc;

use crate::changes::{kind_of, line_counts, ChangeRecord, Content, Seen, Tracked};
use crate::format::sha256_hex;
use crate::state::{Inner, SandboxError};

pub(crate) struct IoWorkingSet {
    pub(crate) inner: Arc<Inner>,
}

/// A tracked file, with its base and what is on disk now, read.
struct Compared {
    tracked: Tracked,
    base: Content,
    current: Content,
}

impl IoWorkingSet {
    async fn record(&self, ctx: &CapabilityContext) -> Arc<ChangeRecord> {
        ChangeRecord::of(ctx, &self.inner.workspace).await
    }

    /// The tracked file `path` names, with its base and current content.
    async fn compare(
        &self,
        record: &Arc<ChangeRecord>,
        path: &str,
    ) -> Result<Compared, WorkingSetError> {
        let tracked = record
            .get(&self.inner.resolve(Path::new(path)))
            .ok_or_else(|| WorkingSetError::NotTracked(path.to_string()))?;
        let (record, roots) = (record.clone(), self.inner.workspace.clone());
        tokio::task::spawn_blocking(move || compared(&record, &roots, tracked))
            .await
            .map_err(|error| WorkingSetError::Io(error.to_string()))
    }

    /// [`Self::compare`] for a file that differs from its base.
    async fn changed(
        &self,
        record: &Arc<ChangeRecord>,
        path: &str,
    ) -> Result<Compared, WorkingSetError> {
        let compared = self.compare(record, path).await?;
        match kind_of(&compared.base, &compared.current) {
            Some(_) => Ok(compared),
            None => Err(WorkingSetError::Unchanged(path.to_string())),
        }
    }
}

/// How `compared` differs from its base, as a row of the Changes tab.
fn changed_file(roots: &[PathBuf], compared: &Compared) -> Option<ChangedFile> {
    let kind = kind_of(&compared.base, &compared.current)?;
    let (added, removed) = line_counts(&compared.base, &compared.current);
    Some(ChangedFile {
        path: display_path(roots, &compared.tracked.path),
        kind,
        added,
        removed,
        writes: compared.tracked.writes,
    })
}

/// The change event for `path`: how it differs from its base now (`tracked`
/// and `base` as the record holds them, `None` when the path left the
/// record). Reads the file.
pub(crate) fn change_event(
    roots: &[PathBuf],
    path: &Path,
    tracked: Option<Tracked>,
    base: Option<Content>,
) -> ChangeEvent {
    let file = tracked.zip(base).and_then(|(tracked, base)| {
        let current = Content::read_now(roots, &tracked.path);
        changed_file(
            roots,
            &Compared {
                tracked,
                base,
                current,
            },
        )
    });
    ChangeEvent {
        path: display_path(roots, path),
        file,
    }
}

/// What a revert of `compared` would discard that the session did not write.
fn outside(compared: &Compared) -> Outside {
    let since_last_write = match (&compared.tracked.seen, &compared.current) {
        (Seen::Absent, Content::Absent) => false,
        (Seen::Absent, _) => true,
        (Seen::Sha(left), Content::Bytes(now)) => *left != sha256_hex(now),
        (Seen::Sha(_), Content::Absent) => true,
        // Unknown, or a file too large to compare: not claimed.
        (Seen::Unknown, _) | (Seen::Sha(_), Content::Unavailable) => false,
    };
    Outside {
        since_last_write,
        before_first_write: compared.tracked.drifted,
    }
}

fn compared(record: &ChangeRecord, roots: &[PathBuf], tracked: Tracked) -> Compared {
    Compared {
        base: record.base_content(&tracked.base),
        current: Content::read_now(roots, &tracked.path),
        tracked,
    }
}

/// `key` relative to the primary workspace root when it is under it, else
/// absolute, spelled with `/`.
fn display_path(workspace: &[PathBuf], key: &Path) -> String {
    slash_spelled(
        workspace
            .first()
            .and_then(|root| key.strip_prefix(root).ok())
            .unwrap_or(key),
    )
}

fn bytes_of(content: &Content) -> Option<Vec<u8>> {
    match content {
        Content::Bytes(bytes) => Some(bytes.as_ref().clone()),
        Content::Absent | Content::Unavailable => None,
    }
}

#[async_trait]
impl WorkingSet for IoWorkingSet {
    async fn changes(&self, ctx: &CapabilityContext) -> Vec<ChangedFile> {
        let record = self.record(ctx).await;
        let roots = self.inner.workspace.clone();
        tokio::task::spawn_blocking(move || {
            record
                .tracked()
                .into_iter()
                .filter_map(|tracked| changed_file(&roots, &compared(&record, &roots, tracked)))
                .collect()
        })
        .await
        .unwrap_or_default()
    }

    async fn sides(
        &self,
        ctx: &CapabilityContext,
        path: &str,
    ) -> Result<FileSides, WorkingSetError> {
        let record = self.record(ctx).await;
        let compared = self.compare(&record, path).await?;
        if compared.base == Content::Unavailable {
            return Err(WorkingSetError::BaseUnavailable(path.to_string()));
        }
        if compared.current == Content::Unavailable {
            return Err(WorkingSetError::Io(format!("{path} could not be read")));
        }
        Ok(FileSides {
            path: display_path(&self.inner.workspace, &compared.tracked.path),
            base: bytes_of(&compared.base),
            current: bytes_of(&compared.current),
            outside: outside(&compared),
        })
    }

    async fn revert_plan(
        &self,
        ctx: &CapabilityContext,
        path: &str,
    ) -> Result<RevertPlan, WorkingSetError> {
        let record = self.record(ctx).await;
        let compared = self.changed(&record, path).await?;
        let (remove, content) = match &compared.base {
            Content::Absent => (true, String::new()),
            Content::Bytes(bytes) => (false, String::from_utf8_lossy(bytes).into_owned()),
            Content::Unavailable => {
                return Err(WorkingSetError::BaseUnavailable(path.to_string()));
            }
        };
        Ok(RevertPlan {
            path: display_path(&self.inner.workspace, &compared.tracked.path),
            remove,
            content,
        })
    }

    async fn subscribe(&self, ctx: &CapabilityContext) -> mpsc::UnboundedReceiver<ChangeEvent> {
        self.record(ctx).await.subscribe()
    }

    async fn revert(&self, ctx: &CapabilityContext, path: &str) -> Result<(), WorkingSetError> {
        let record = self.record(ctx).await;
        let Compared {
            tracked,
            base,
            current,
        } = self.changed(&record, path).await?;
        let io_error = |error: SandboxError| WorkingSetError::Io(error.to_string());
        // Recorded as a write of the session's before the file is touched.
        let began = record.begin(&tracked.path, current).await;
        let done = match &base {
            Content::Bytes(bytes) => self.inner.write(&tracked.path, bytes).await,
            // The session created the file: putting it back is removing it.
            Content::Absent => self.inner.remove(&tracked.path).await,
            Content::Unavailable => {
                record.undo(&tracked.path, began).await;
                return Err(WorkingSetError::BaseUnavailable(path.to_string()));
            }
        };
        match done {
            Ok(()) => {
                record
                    .settle_reverted(&tracked.path, Seen::of_base(&tracked.base))
                    .await;
                Ok(())
            }
            Err(error) => {
                record.undo(&tracked.path, began).await;
                Err(io_error(error))
            }
        }
    }
}

/// The `changed files` row of `/status`: how many files the session's tools
/// left different from their base, by kind. Counted from the record alone,
/// so no file is read while a turn runs; a file changed outside the session's
/// tools after its last write is not seen here (the working set's own query
/// reads the disk).
pub(crate) fn status_row(workspace: &[PathBuf], ctx: &CapabilityContext) -> StatusRow {
    let kinds = ChangeRecord::of_sync(ctx, workspace).recorded_kinds();
    StatusRow::new("changed files", status_words(&kinds))
}

fn status_words(kinds: &[ChangeKind]) -> String {
    if kinds.is_empty() {
        return "none".to_string();
    }
    let by_kind: Vec<String> = [ChangeKind::Modified, ChangeKind::Added, ChangeKind::Deleted]
        .into_iter()
        .filter_map(|kind| {
            let count = kinds.iter().filter(|&&found| found == kind).count();
            (count > 0).then(|| format!("{count} {}", kind.word()))
        })
        .collect();
    format!("{} ({})", kinds.len(), by_kind.join(", "))
}

#[cfg(test)]
mod tests;
