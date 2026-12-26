//! The record of a plugin's last `lulu plugin check`, kept for the sheet.
//!
//! `check` probes each hook and writes this record; the plugins sheet reads
//! it. It lives in lulu's own storage, one file per plugin in
//! [`StorageDirs::plugin_checks_dir`](config::StorageDirs::plugin_checks_dir)
//! (`<home>/plugin-checks`), never in the plugin's folder or its
//! `${PLUGIN_DATA}`: a plugin's hooks may write those, and a plugin must not
//! be able to say it passed. The file is named by a hash of the plugin's
//! folder key ([`crate::switch_key`]) and holds that key, so a record read
//! for another plugin is no record (`record_file`). A hook with no entry, or a
//! plugin with no file, reads as "not checked": nothing is assumed to have
//! passed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::record_file;

pub mod probe;

/// The most a record may hold, in bytes; a larger file reads as no record.
const MAX_RECORD_BYTES: u64 = 64 * 1024;

/// What `check` found for one hook.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum HookCheck {
    /// The hook answered its fixture input as the contract says.
    Passed {
        /// How long the probe took.
        millis: u64,
    },
    /// A step of the probe failed.
    Failed {
        /// The step that failed (`Protocol(IdMismatch)`, `describe`).
        step: String,
        /// What it said.
        message: String,
    },
}

/// The last `check` of one plugin.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckRecord {
    /// The plugin's folder key ([`crate::switch_key`]): the record is this
    /// plugin's and no other's.
    pub plugin: String,
    /// When the check ran, in seconds since the Unix epoch.
    pub checked_at: u64,
    /// The result for each hook point probed, by its name (`before_tool`).
    pub hooks: BTreeMap<String, HookCheck>,
    /// The hash of the plugin's folder when it was checked
    /// ([`crate::content_hash`]). A plugin whose folder hashes to something
    /// else (or cannot be hashed) was changed after the check, and reads as
    /// `not checked`. The field is required: a file without it is no record,
    /// and a folder that cannot be hashed gets no record at all.
    pub content_hash: String,
}

/// What the sheet says of a hook's last check.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckState {
    /// No record, or none for this hook.
    NotChecked,
    Passed {
        millis: u64,
    },
    Failed {
        step: String,
        message: String,
    },
}

impl CheckState {
    /// The words a row shows: `not checked`, `passed`, or the failed step and
    /// its message.
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Self::NotChecked => "not checked".to_owned(),
            Self::Passed { millis } => format!("passed in {millis} ms"),
            Self::Failed { step, message } if message.is_empty() => format!("failed: {step}"),
            Self::Failed { step, message } => format!("failed: {step} · {message}"),
        }
    }

    /// Whether the last check failed: the sheets draw the line as an error.
    #[must_use]
    pub const fn failed(&self) -> bool {
        matches!(self, Self::Failed { .. })
    }
}

impl CheckRecord {
    /// The record's file name for the plugin whose folder key is `plugin`:
    /// a hash of the key, so any key makes one plain file name.
    #[must_use]
    pub fn file_name(plugin: &str) -> String {
        record_file::file_name(plugin)
    }

    /// The record's file in `checks_root` for `plugin`.
    #[must_use]
    pub fn path(checks_root: &Path, plugin: &str) -> PathBuf {
        checks_root.join(Self::file_name(plugin))
    }

    /// The record of `plugin` (its folder key) in `checks_root`, or `None`
    /// when there is none, it is too large, a link, not a record, or
    /// another plugin's: the sheet then says "not checked".
    #[must_use]
    pub fn read(checks_root: &Path, plugin: &str) -> Option<Self> {
        let record: Self = record_file::read(checks_root, plugin, MAX_RECORD_BYTES)?;
        (record.plugin == plugin).then_some(record)
    }

    /// Whether the record is of the folder `dir` as it is now: the hash it
    /// holds is the folder's. A folder that cannot be hashed matches no
    /// record (fail closed). `known` is the folder's hash when the caller
    /// already has it; otherwise it is taken here.
    #[must_use]
    pub fn holds_for(&self, dir: &Path, known: Option<&str>) -> bool {
        if self.content_hash.is_empty() {
            return false;
        }
        match known {
            Some(now) => now == self.content_hash,
            None => crate::trust::content_hash(dir).as_deref() == Some(self.content_hash.as_str()),
        }
    }

    /// What the record says of the hook `point`.
    #[must_use]
    pub fn state_of(&self, point: &str) -> CheckState {
        match self.hooks.get(point) {
            None => CheckState::NotChecked,
            Some(HookCheck::Passed { millis }) => CheckState::Passed { millis: *millis },
            Some(HookCheck::Failed { step, message }) => CheckState::Failed {
                step: step.clone(),
                message: message.clone(),
            },
        }
    }

    /// Keep the record in `checks_root` (created private when it is
    /// missing), under its plugin's key.
    ///
    /// # Errors
    ///
    /// The folder or the file cannot be written.
    pub fn write(&self, checks_root: &Path) -> std::io::Result<()> {
        record_file::write(checks_root, &self.plugin, self)
    }

    /// Drop the record of `plugin` from `checks_root`, as its folder goes.
    /// A record that is not there is fine.
    pub fn forget(checks_root: &Path, plugin: &str) {
        record_file::forget(checks_root, plugin);
    }
}
