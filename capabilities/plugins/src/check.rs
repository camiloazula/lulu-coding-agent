//! The record of a plugin's last `lulu plugin check`, kept for the sheet.
//!
//! `check` probes each hook and writes this record; the plugins sheet reads
//! it. It lives in lulu's own storage, one file per plugin in
//! [`StorageDirs::plugin_checks_dir`](config::StorageDirs::plugin_checks_dir)
//! (`<home>/plugin-checks`), never in the plugin's folder or its
//! `${PLUGIN_DATA}`: a plugin's hooks may write those, and a plugin must not
//! be able to say it passed. The file is named by a hash of the plugin's
//! folder key ([`crate::switch_key`]) and holds that key, so a record read
//! for another plugin is no record. A hook with no entry, or a plugin with no
//! file, reads as "not checked": nothing is assumed to have passed.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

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
        let digest = Sha256::digest(plugin.as_bytes());
        let mut name = String::with_capacity(digest.len() * 2 + 5);
        for byte in digest {
            let _ = write!(name, "{byte:02x}");
        }
        name.push_str(".json");
        name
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
        let relative = PathBuf::from(Self::file_name(plugin));
        let file =
            capabilities_core::workspace_fs::open_file_nofollow(checks_root, &relative, "plugins")
                .ok()?;
        let mut text = String::new();
        file.take(MAX_RECORD_BYTES + 1)
            .read_to_string(&mut text)
            .ok()?;
        if text.len() as u64 > MAX_RECORD_BYTES {
            return None;
        }
        let record: Self = serde_json::from_str(&text).ok()?;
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
    /// missing), under its plugin's key. Written whole to a private sibling
    /// and renamed over the old one, so a link left in its place is replaced,
    /// never written through.
    ///
    /// # Errors
    ///
    /// The folder or the file cannot be written.
    pub fn write(&self, checks_root: &Path) -> std::io::Result<()> {
        secure_storage::ensure_private_dir(checks_root)?;
        let text = serde_json::to_string_pretty(self).map_err(std::io::Error::other)?;
        secure_storage::write_private_atomic(
            &Self::path(checks_root, &self.plugin),
            text.as_bytes(),
        )
    }

    /// Drop the record of `plugin` from `checks_root`, as its folder goes.
    /// A record that is not there is fine.
    pub fn forget(checks_root: &Path, plugin: &str) {
        let path = Self::path(checks_root, plugin);
        if let Err(error) = std::fs::remove_file(&path) {
            if error.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!(path = %path.display(), %error, "could not remove a plugin's check record");
            }
        }
    }
}
