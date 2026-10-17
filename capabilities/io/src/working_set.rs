//! The io capability's answers about the session's record
//! ([`capabilities_core::WorkingSet`]) and its `/status` row.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use capabilities_core::{
    CapabilityContext, ChangeKind, ChangedFile, FileSides, RevertPlan, StatusRow, WorkingSet,
    WorkingSetError,
};

use crate::changes::{kind_of, line_counts, ChangeRecord, Content, Tracked};
use crate::state::Inner;

pub(crate) struct IoWorkingSet {
    pub(crate) inner: Arc<Inner>,
}

impl IoWorkingSet {
    /// The key a caller's path names, and the tracked entry under it.
    fn tracked(&self, record: &ChangeRecord, path: &str) -> Result<Tracked, WorkingSetError> {
        record
            .get(&self.inner.resolve(Path::new(path)))
            .ok_or_else(|| WorkingSetError::NotTracked(path.to_string()))
    }

    /// The path a frontend is shown and passes back.
    fn display(&self, key: &Path) -> String {
        display_path(&self.inner.workspace, key)
    }

    /// The tracked entry for `path` with what is on disk now, when the file
    /// differs from its base.
    fn changed(
        &self,
        record: &ChangeRecord,
        path: &str,
    ) -> Result<(Tracked, Content, ChangeKind), WorkingSetError> {
        let tracked = self.tracked(record, path)?;
        let current = Content::read_now(&tracked.path);
        let kind = kind_of(&tracked.base, &current)
            .ok_or_else(|| WorkingSetError::Unchanged(path.to_string()))?;
        Ok((tracked, current, kind))
    }
}

/// `key` relative to the primary workspace root when it is under it, else
/// absolute.
fn display_path(workspace: &[PathBuf], key: &Path) -> String {
    workspace
        .first()
        .and_then(|root| key.strip_prefix(root).ok())
        .unwrap_or(key)
        .to_string_lossy()
        .into_owned()
}

/// The tracked files that differ from their base, with line counts when
/// `counts` asks for them.
fn changed_files(workspace: &[PathBuf], record: &ChangeRecord, counts: bool) -> Vec<ChangedFile> {
    record
        .tracked()
        .into_iter()
        .filter_map(|tracked| {
            let current = Content::read_now(&tracked.path);
            let kind = kind_of(&tracked.base, &current)?;
            let (added, removed) = if counts {
                line_counts(&tracked.base, &current)
            } else {
                (0, 0)
            };
            Some(ChangedFile {
                path: display_path(workspace, &tracked.path),
                kind,
                added,
                removed,
                writes: tracked.writes,
            })
        })
        .collect()
}

#[async_trait]
impl WorkingSet for IoWorkingSet {
    async fn changes(&self, ctx: &CapabilityContext) -> Vec<ChangedFile> {
        let record = ChangeRecord::of(ctx);
        let workspace = self.inner.workspace.clone();
        tokio::task::spawn_blocking(move || changed_files(&workspace, &record, true))
            .await
            .unwrap_or_default()
    }

    async fn sides(
        &self,
        ctx: &CapabilityContext,
        path: &str,
    ) -> Result<FileSides, WorkingSetError> {
        let record = ChangeRecord::of(ctx);
        let tracked = self.tracked(&record, path)?;
        let base = match &tracked.base {
            Content::Absent => None,
            Content::Bytes(bytes) => Some(bytes.as_ref().clone()),
            Content::Unavailable => {
                return Err(WorkingSetError::BaseUnavailable(path.to_string()));
            }
        };
        let key = tracked.path.clone();
        let current = tokio::task::spawn_blocking(move || Content::read_now(&key))
            .await
            .map_err(|error| WorkingSetError::Io(error.to_string()))?;
        let current = match current {
            Content::Absent => None,
            Content::Bytes(bytes) => Some(bytes.as_ref().clone()),
            Content::Unavailable => {
                return Err(WorkingSetError::Io(format!("{path} could not be read")));
            }
        };
        Ok(FileSides {
            path: self.display(&tracked.path),
            base,
            current,
        })
    }

    async fn revert_plan(
        &self,
        ctx: &CapabilityContext,
        path: &str,
    ) -> Result<RevertPlan, WorkingSetError> {
        let record = ChangeRecord::of(ctx);
        let (tracked, _, _) = self.changed(&record, path)?;
        let content = match &tracked.base {
            Content::Absent => String::new(),
            Content::Bytes(bytes) => String::from_utf8_lossy(bytes).into_owned(),
            Content::Unavailable => {
                return Err(WorkingSetError::BaseUnavailable(path.to_string()));
            }
        };
        Ok(RevertPlan {
            path: self.display(&tracked.path),
            content,
        })
    }

    async fn revert(&self, ctx: &CapabilityContext, path: &str) -> Result<(), WorkingSetError> {
        let record = ChangeRecord::of(ctx);
        let (tracked, current, _) = self.changed(&record, path)?;
        let io_error = |error: crate::state::SandboxError| WorkingSetError::Io(error.to_string());
        match &tracked.base {
            Content::Bytes(bytes) => self
                .inner
                .write(&tracked.path, bytes)
                .await
                .map_err(io_error)?,
            // The session created the file: putting it back is removing it.
            Content::Absent => self.inner.remove(&tracked.path).await.map_err(io_error)?,
            Content::Unavailable => {
                return Err(WorkingSetError::BaseUnavailable(path.to_string()));
            }
        }
        record.wrote(tracked.path, current).await;
        Ok(())
    }
}

/// The `changed files` row of `/status`: how many files the session's tools
/// changed, by kind. Reads each tracked file's size and content once; the
/// record holds a handful of files, not a tree.
pub(crate) fn status_row(workspace: &[PathBuf], ctx: &CapabilityContext) -> StatusRow {
    let changed = changed_files(workspace, &ChangeRecord::of(ctx), false);
    StatusRow::new("changed files", status_words(&changed))
}

fn status_words(changed: &[ChangedFile]) -> String {
    if changed.is_empty() {
        return "none".to_string();
    }
    let by_kind: Vec<String> = [ChangeKind::Modified, ChangeKind::Added, ChangeKind::Deleted]
        .into_iter()
        .filter_map(|kind| {
            let count = changed.iter().filter(|file| file.kind == kind).count();
            (count > 0).then(|| format!("{count} {}", kind.word()))
        })
        .collect();
    format!("{} ({})", changed.len(), by_kind.join(", "))
}

#[cfg(test)]
mod tests;
